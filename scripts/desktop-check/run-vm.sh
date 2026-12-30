#!/usr/bin/env bash
# Start one reference desktop in a virtual machine, run
# scripts/desktop-check/guest.sh in its GNOME session, and collect the
# results and screenshots.
#
#   run-vm.sh <fedora|ubuntu|bluefin> <directory with the bundle> <output directory>
#
# Runs on a Linux host with KVM (a GitHub-hosted runner): the machines are
# real installations with their own kernel, not containers.
#   fedora   the current Fedora cloud image plus the Workstation package set
#   ubuntu   the current Ubuntu LTS cloud image plus ubuntu-desktop-minimal
#   bluefin  the published Bluefin image, made into a disk by bootc-image-builder
# A test user is logged in automatically; nothing else is changed, except on
# Ubuntu, where Flatpak is set up as flathub.org/setup/Ubuntu says (Ubuntu
# ships without it). What the desktop was like before that is written to
# /etc/forager-desktop-check/stock.txt and ends up in the results.
set -euo pipefail

distro=${1:?fedora, ubuntu or bluefin}
bundles=$(realpath "${2:?directory with the bundle}")
mkdir -p "${3:?output directory}"
out=$(realpath "$3")
here=$(cd -- "$(dirname -- "$0")" && pwd)
work=${DESKTOP_CHECK_WORK:-$(mktemp -d)}
port=8000
minutes=${DESKTOP_CHECK_MINUTES:-60}
memory_mb=${DESKTOP_CHECK_MEMORY_MB:-10240}
disk=$work/disk.qcow2
drives=()

fedora_releases=https://dl.fedoraproject.org/pub/fedora/linux/releases
ubuntu_lts=${UBUNTU_LTS:-26.04}
ubuntu_image=https://cloud-images.ubuntu.com/releases/$ubuntu_lts/release/ubuntu-$ubuntu_lts-server-cloudimg-amd64.img
# ghcr.io/ublue-os/bluefin:stable on 2026-12-30. Refresh the digest with the
# image builder's below.
bluefin_image=ghcr.io/ublue-os/bluefin@sha256:48edb7654b72b370d5d4d9e50e965903a0958539015083538076b196bb82fb99
# quay.io/centos-bootc/bootc-image-builder:latest on 2026-12-28.
image_builder=quay.io/centos-bootc/bootc-image-builder@sha256:705513cdf429c3c02828b213a40ae37990499dcd95870ba70a64c505b2a43e5d

mkdir -p "$work/files" "$work/seed"
cp "$bundles"/Forager-*.flatpak "$bundles"/Forager-*.flatpak.sha256 "$work/files/"
cp "$here/guest.sh" "$here/a11y.py" "$work/files/"

# What the session's autostart runs: fetch the check and start it, once.
cat > "$work/seed/forager-desktop-check" <<'SCRIPT'
#!/bin/bash
[[ -e $HOME/.forager-desktop-check-started ]] && exit 0
touch "$HOME/.forager-desktop-check-started"
for _ in $(seq 1 60); do
  curl -fsS -m 30 -o "$HOME/forager-desktop-check-guest.sh" http://10.0.2.2:8000/files/guest.sh && break
  sleep 5
done
exec bash "$HOME/forager-desktop-check-guest.sh"
SCRIPT
cat > "$work/seed/forager-desktop-check.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Forager desktop check
Exec=/usr/libexec/forager-desktop-check
X-GNOME-Autostart-enabled=true
ENTRY
cat > "$work/seed/custom.conf" <<'GDM'
[daemon]
AutomaticLoginEnable=True
AutomaticLogin=tester
GDM

# Download "$2" to "$1", then check it against the SHA-256 listed for the file
# name "$3" in the checksum file "$4" (a URL): "sha256sum" format as Ubuntu
# publishes, or the BSD-style "SHA256 (name) = hash" lines Fedora does.
fetch_verified() {
  local dest=$1 url=$2 name=$3 sums=$4 want
  curl -fsSL -o "$dest.sums" "$sums"
  want=$(sed -n -e "s/^SHA256 ($name) = \([0-9a-f]\{64\}\)\s*$/\1/p" \
    -e "s/^\([0-9a-f]\{64\}\) [ *]\?$name\s*$/\1/p" "$dest.sums" | head -n 1)
  [[ -n $want ]] || { echo "No SHA-256 for $name in $sums" >&2; exit 1; }
  curl -fsSL -o "$dest" "$url"
  echo "$want  $dest" | sha256sum --check --strict - ||
    { echo "$name does not match the checksum published at $sums" >&2; exit 1; }
}

indent() { sed "s/^/$1/" "$2"; }

# cloud-init for the Fedora and Ubuntu cloud images: "$1" is the commands
# that install the desktop, "$2" the directory of GDM's configuration.
cloud_init() {
  cat > "$work/seed/user-data" <<DATA
#cloud-config
users:
  - name: tester
    gecos: Tester
    groups: [wheel, sudo]
    sudo: 'ALL=(ALL) NOPASSWD:ALL'
    lock_passwd: false
    plain_text_passwd: tester
    shell: /bin/bash
write_files:
  - path: /usr/libexec/forager-desktop-check
    permissions: '0755'
    content: |
$(indent '      ' "$work/seed/forager-desktop-check")
  - path: /etc/xdg/autostart/forager-desktop-check.desktop
    content: |
$(indent '      ' "$work/seed/forager-desktop-check.desktop")
  - path: /opt/forager-desktop-check/custom.conf
    content: |
$(indent '      ' "$work/seed/custom.conf")
  - path: /opt/forager-desktop-check/provision.sh
    permissions: '0755'
    content: |
      #!/bin/bash
      set -x
      note() { curl -fsS -m 10 "http://10.0.2.2:$port/mark/provision-\$1" || true; }
      note started
$(indent '      ' "$1")
      note desktop-installed
      mkdir -p /etc/forager-desktop-check $2
      {
        if command -v flatpak > /dev/null; then
          echo "Flatpak is installed: \$(flatpak --version). Remotes: \$(flatpak remotes --columns=name,options | tr '\n' ';')"
        else
          echo 'Flatpak is not installed.'
        fi
        command -v gnome-software > /dev/null && echo 'GNOME Software is installed.' || echo 'GNOME Software is not installed.'
      } > /etc/forager-desktop-check/stock.txt
$(indent '      ' "$work/seed/after-stock")
      cp /opt/forager-desktop-check/custom.conf $2/custom.conf
      # The check logs in a prepared user: no first-login setup or tour.
      install -d -o tester -g tester /home/tester/.config
      echo yes > /home/tester/.config/gnome-initial-setup-done
      chown tester:tester /home/tester/.config/gnome-initial-setup-done
      systemctl set-default graphical.target
      note finished
runcmd:
  - /opt/forager-desktop-check/provision.sh
power_state:
  mode: reboot
  timeout: 30
DATA
  printf 'instance-id: forager-desktop-check\nlocal-hostname: %s\n' "$distro" > "$work/seed/meta-data"
  cloud-localds "$work/seed.iso" "$work/seed/user-data" "$work/seed/meta-data"
  drives+=(-drive "file=$work/seed.iso,format=raw,if=virtio,readonly=on")
}

case $distro in
  fedora)
    release=$(curl -fsSL "$fedora_releases/" | grep -o 'href="[0-9]\+/"' | grep -o '[0-9]\+' | sort -n | tail -n 1)
    images=$fedora_releases/$release/Cloud/x86_64/images
    image=$(curl -fsSL "$images/" | grep -o 'Fedora-Cloud-Base-Generic-[^"<]*\.qcow2' | head -n 1)
    echo "Fedora $release: $image"
    checksum=$(curl -fsSL "$images/" | grep -o "Fedora-Cloud-$release-[^\"<]*-CHECKSUM" | head -n 1)
    fetch_verified "$work/base.img" "$images/$image" "$image" "$images/$checksum"
    cat > "$work/seed/install" <<'INSTALL'
dnf -y install @workstation-product-environment ||
  dnf -y group install workstation-product-environment ||
  dnf -y environment install workstation-product-environment
dnf -y remove gnome-tour gnome-initial-setup
INSTALL
    : > "$work/seed/after-stock"
    cloud_init "$work/seed/install" /etc/gdm
    ;;
  ubuntu)
    echo "Ubuntu $ubuntu_lts"
    fetch_verified "$work/base.img" "$ubuntu_image" "${ubuntu_image##*/}" "${ubuntu_image%/*}/SHA256SUMS"
    # linux-generic is the kernel of a desktop installation; the cloud
    # image's kernel leaves out drivers the desktop needs.
    cat > "$work/seed/install" <<'INSTALL'
export DEBIAN_FRONTEND=noninteractive
apt-get -o DPkg::Lock::Timeout=900 update
apt-get -o DPkg::Lock::Timeout=900 install -y ubuntu-desktop-minimal linux-generic
apt-get -o DPkg::Lock::Timeout=900 remove -y gnome-initial-setup
INSTALL
    # https://flathub.org/setup/Ubuntu
    cat > "$work/seed/after-stock" <<'SETUP'
apt-get -o DPkg::Lock::Timeout=900 install -y flatpak gnome-software-plugin-flatpak
flatpak remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
SETUP
    cloud_init "$work/seed/install" /etc/gdm3
    ;;
  bluefin)
    # Bluefin is a bootable container image. Add the test user's automatic
    # login and the autostart entry in a layer on top, then make the disk.
    mkdir -p "$work/bluefin"
    cp "$work/seed/forager-desktop-check" "$work/seed/forager-desktop-check.desktop" \
      "$work/seed/custom.conf" "$work/bluefin/"
    cat > "$work/bluefin/forager-desktop-check-prepare.service" <<'UNIT'
[Unit]
Description=No first-login setup for the desktop check's user
Before=display-manager.service

[Service]
Type=oneshot
ExecStart=/usr/bin/install -d -o tester -g tester /var/home/tester /var/home/tester/.config
ExecStart=/usr/bin/install -o tester -g tester /dev/null /var/home/tester/.config/gnome-initial-setup-done

[Install]
WantedBy=multi-user.target
UNIT
    cat > "$work/bluefin/Containerfile" <<CONTAINERFILE
FROM $bluefin_image
COPY --chmod=0755 forager-desktop-check /usr/libexec/forager-desktop-check
COPY forager-desktop-check.desktop /etc/xdg/autostart/forager-desktop-check.desktop
COPY custom.conf /etc/gdm/custom.conf
COPY forager-desktop-check-prepare.service /usr/lib/systemd/system/forager-desktop-check-prepare.service
RUN systemctl enable forager-desktop-check-prepare.service
CONTAINERFILE
    cat > "$work/bluefin/config.toml" <<'CONFIG'
[[customizations.user]]
name = "tester"
password = "tester"
groups = ["wheel"]
CONFIG
    sudo podman build --tag localhost/bluefin-desktop-check:latest "$work/bluefin"
    sudo podman image inspect localhost/bluefin-desktop-check:latest \
      --format 'Bluefin {{index .Labels "org.opencontainers.image.version"}}'
    mkdir -p "$work/bluefin/output"
    sudo podman run --rm --privileged --security-opt label=type:unconfined_t \
      --volume "$work/bluefin/output:/output" \
      --volume "$work/bluefin/config.toml:/config.toml:ro" \
      --volume /var/lib/containers/storage:/var/lib/containers/storage \
      "$image_builder" --type qcow2 --rootfs btrfs --config /config.toml \
      localhost/bluefin-desktop-check:latest
    sudo mv "$work/bluefin/output/qcow2/disk.qcow2" "$disk"
    sudo chown "$(id -u):$(id -g)" "$disk"
    sudo podman rmi --force localhost/bluefin-desktop-check:latest "$bluefin_image" > /dev/null || true
    ;;
  *)
    echo "Unknown desktop: $distro" >&2
    exit 2
    ;;
esac

if [[ $distro != bluefin ]]; then
  qemu-img create -q -f qcow2 -b "$work/base.img" -F qcow2 "$disk" 40G
else
  qemu-img resize -q "$disk" 40G
fi

qemu-system-x86_64 -enable-kvm -cpu host -smp "$(nproc)" -m "$memory_mb" \
  -drive "file=$disk,if=virtio" "${drives[@]}" \
  -netdev user,id=net0 -device virtio-net-pci,netdev=net0 \
  -device virtio-vga,xres=1280,yres=800 -display none \
  -device qemu-xhci -device usb-tablet -device usb-kbd \
  -serial "file:$out/serial.log" \
  -qmp "unix:$work/qmp.sock,server=on,wait=off" \
  -pidfile "$work/qemu.pid" -daemonize
python3 "$here/serve.py" --files "$work/files" --out "$out" --qmp "$work/qmp.sock" --port "$port" &
server=$!
cleanup() {
  kill "$server" 2>/dev/null || true
  [[ -f $work/qemu.pid ]] && kill "$(cat "$work/qemu.pid")" 2>/dev/null || true
}
trap cleanup EXIT

# A screenshot every two minutes shows where a run that hangs stopped.
for (( minute = 0; minute < minutes; minute++ )); do
  [[ -e $out/done ]] && break
  kill -0 "$(cat "$work/qemu.pid")" 2>/dev/null || { echo 'The virtual machine stopped.' >&2; break; }
  (( minute % 2 == 1 )) && python3 "$here/serve.py" --files "$work/files" --out "$out" \
    --qmp "$work/qmp.sock" --shot "minute-$minute" || true
  sleep 60
done

if [[ ! -e $out/done ]]; then
  python3 "$here/serve.py" --files "$work/files" --out "$out" --qmp "$work/qmp.sock" --shot gave-up || true
  echo "The check did not finish within $minutes minutes. See the screenshots and serial.log." >&2
  exit 1
fi
if [[ ! -s $out/results.tsv ]]; then
  echo 'The check sent no results.' >&2
  exit 1
fi
column -t -s "$(printf '\t')" "$out/results.tsv" || cat "$out/results.tsv"
if grep -q '^FAIL' "$out/results.tsv"; then
  echo 'A check failed.' >&2
  exit 1
fi
if ! grep -q $'^INFO\tcompleted\t' "$out/results.tsv"; then
  echo 'The check stopped before its end.' >&2
  exit 1
fi
echo "Desktop check passed on $distro."
