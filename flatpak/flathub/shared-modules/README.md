# Vendored Flathub shared modules

The Flathub manifest (`../io.github.hivecommons.Forager.json`) builds the
tray-icon stack from source through these modules, vendored from
[flathub/shared-modules](https://github.com/flathub/shared-modules) at commit
`34add58f536223b780a3c9f077980cdaa51fc81f` (the same modules Flathub apps
normally include as a git submodule):

- `libayatana-appindicator/` — libdbusmenu, ayatana-ido, libayatana-indicator
  and libayatana-appindicator for the GTK3 tray icon. The GNOME runtime ships
  none of these, and Flathub does not accept the prebuilt Debian libraries
  that the GitHub-release bundle ships, so they are compiled from source.
- `intltool/` — build dependency of libdbusmenu.

To update the copy, take the same files from a newer shared-modules commit
and record the new commit here. `scripts/update-flathub-manifest.sh` copies
this directory next to the rendered manifest, so the two stay in sync.

## Local change

The three CMake modules (ayatana-ido, libayatana-indicator and
libayatana-appindicator) additionally pass `-DCMAKE_INSTALL_LIBDIR=lib`.
Without it a CMake that defaults to `lib64` installs into `/app/lib64`, where
the later modules' pkg-config lookups, the `/lib/pkgconfig` cleanup rules and
`scripts/check-flathub-manifest.sh` (which expect `/app/lib`) cannot find it.
Re-apply this when updating the copy.
