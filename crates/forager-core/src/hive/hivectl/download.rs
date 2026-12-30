//! Download hivectl from hive's signed release assets, verify it and install
//! it on the host, for a contributor who has none.
//!
//! Each tagged hive release carries `hivectl-linux-<arch>` beside its SHA-256
//! checksum (`.sha256`) and its keyless cosign bundle (`.sigstore.json`); see
//! "Getting the binary" in hive's `src/docs/hivectl.md`. A release without all
//! three for this computer is not offered. The download stays in memory until
//! the checksum and the bundle both hold, and only those bytes are written.

use crate::service::update_check::get_json;
use reqwest::{Client, Url, redirect::Policy};
use serde_json::Value;
use sigstore_verify::{
    SubjectAltName, VerificationPolicy,
    crypto::sha256,
    trust_root::{SigstoreInstance, TrustedRoot},
    types::Bundle,
};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

const LATEST_HIVE_RELEASE_URL: &str =
    "https://api.github.com/repos/hivecommons/hive/releases/latest";
const ASSET_URL_PREFIX: &str = "https://github.com/hivecommons/hive/releases/download/";

/// Who must have signed the binary: hive's release workflow, at any ref, with
/// a certificate issued for a GitHub Actions run. The same pins as the
/// `cosign verify-blob` command in hive's docs.
const SIGNER_PREFIX: &str =
    "https://github.com/hivecommons/hive/.github/workflows/tagged-release.yml@";
const SIGNER_ISSUER: &str = "https://token.actions.githubusercontent.com";

/// The setup checks wait this long for GitHub before they go on without the
/// offer.
const OFFER_TIMEOUT: Duration = Duration::from_secs(5);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(60);

const MAX_BINARY_BYTES: usize = 256 * 1024 * 1024;
const MAX_PROOF_BYTES: usize = 1024 * 1024;

/// Writes standard input to `~/.local/bin/hivectl` on the host. The Flatpak
/// has no access to that folder, so a shell on the host does it, as `cat`
/// reads the stored sign-in there. `$1` is the SHA-256 of the verified bytes:
/// a copy cut short is never moved into place. A hivectl that is already
/// there is never replaced.
const INSTALL_SCRIPT: &str = r#"set -eu
dir="$HOME/.local/bin"
target="$dir/hivectl"
if command -v hivectl >/dev/null 2>&1 || [ -e "$target" ] || [ -L "$target" ]; then
  exit 3
fi
mkdir -p "$dir"
tmp=$(mktemp "$dir/.hivectl.XXXXXX")
trap 'rm -f "$tmp"' EXIT
cat > "$tmp"
if [ "$(sha256sum < "$tmp")" != "$1  -" ]; then
  echo "the copy is not complete." >&2
  exit 1
fi
chmod 755 "$tmp"
mv -f "$tmp" "$target"
"#;
const ALREADY_THERE: i32 = 3;

/// The three assets of one release for one architecture.
#[derive(Debug, PartialEq, Eq)]
struct HivectlAssets {
    /// The binary's file name, which the checksum file repeats.
    name: String,
    binary_url: String,
    checksum_url: String,
    bundle_url: String,
}

/// Whether hive's latest release has a signed hivectl for this computer.
/// `false` when GitHub does not say so in time.
pub async fn is_offered() -> bool {
    matches!(
        timeout(OFFER_TIMEOUT, latest_assets()).await,
        Ok(Ok(Some(_)))
    )
}

/// Download hivectl from hive's latest release, verify it and install it to
/// `~/.local/bin/hivectl` on the host. The error is a sentence for the
/// contributor.
pub async fn install() -> Result<(), String> {
    logged(download_and_install().await)
}

/// Write how an install ended to the log. The window shows the error once, and
/// a feedback report sends the log, not what was on the screen.
fn logged(result: Result<(), String>) -> Result<(), String> {
    match &result {
        Ok(()) => tracing::info!("hivectl was installed to ~/.local/bin"),
        Err(e) => tracing::warn!("hivectl was not installed: {e}"),
    }
    result
}

async fn download_and_install() -> Result<(), String> {
    let assets = latest_assets()
        .await?
        .ok_or("hive's latest release has no signed hivectl for this computer.")?;
    let client = download_client()?;
    let binary = fetch(&client, &assets.binary_url, MAX_BINARY_BYTES).await?;
    let checksum = fetch(&client, &assets.checksum_url, MAX_PROOF_BYTES).await?;
    let bundle = fetch(&client, &assets.bundle_url, MAX_PROOF_BYTES).await?;
    let digest = verify(&assets.name, &binary, &checksum, &bundle)?;
    install_with(crate::host::command("sh"), &digest, &binary).await
}

async fn latest_assets() -> Result<Option<HivectlAssets>, String> {
    let release = get_json(LATEST_HIVE_RELEASE_URL)
        .await
        .map_err(|e| format!("Could not read hive's latest release: {e}"))?;
    Ok(release.and_then(|release| assets_in(&release, std::env::consts::ARCH)))
}

/// The hivectl assets of `release`, a GitHub release, for the Rust
/// architecture name `arch`. `None` unless all three are there.
fn assets_in(release: &Value, arch: &str) -> Option<HivectlAssets> {
    let name = match arch {
        "x86_64" => "hivectl-linux-amd64",
        "aarch64" => "hivectl-linux-arm64",
        _ => return None,
    };
    let assets = release.get("assets")?.as_array()?;
    let url = |name: String| {
        assets
            .iter()
            .find(|asset| asset["name"] == name.as_str() && asset["state"] == "uploaded")
            .and_then(|asset| asset["browser_download_url"].as_str())
            .filter(|url| url.starts_with(ASSET_URL_PREFIX))
            .map(str::to_owned)
    };
    Some(HivectlAssets {
        name: name.to_owned(),
        binary_url: url(name.to_owned())?,
        checksum_url: url(format!("{name}.sha256"))?,
        bundle_url: url(format!("{name}.sigstore.json"))?,
    })
}

/// GitHub answers an asset's address with a redirect to its file storage, so
/// unlike the update check this client follows redirects, to GitHub only.
fn download_client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .redirect(Policy::custom(|attempt| {
            let follow = attempt.previous().len() <= 5 && is_github_host(attempt.url());
            if follow {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .timeout(DOWNLOAD_TIMEOUT)
        .user_agent("forager")
        .build()
        .map_err(|e| format!("Could not download hivectl: {e}"))
}

fn is_github_host(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| host == "github.com" || host.ends_with(".githubusercontent.com"))
}

/// The body at `url`, refused when it is longer than `limit`.
async fn fetch(client: &Client, url: &str, limit: usize) -> Result<Vec<u8>, String> {
    // The address of GitHub's file storage carries a signature: keep it out
    // of the message.
    let failed = |e: reqwest::Error| format!("Could not download hivectl: {}", e.without_url());
    let mut response = client.get(url).send().await.map_err(failed)?;
    if !response.status().is_success() {
        return Err(format!(
            "Could not download hivectl: HTTP {}",
            response.status()
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if body.len() + chunk.len() > limit {
            return Err("Could not download hivectl: the file is larger than expected.".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Check the download against its checksum file and its cosign bundle, and
/// give its SHA-256. Any doubt is an error: there is no unverified result.
fn verify(name: &str, binary: &[u8], checksum: &[u8], bundle: &[u8]) -> Result<String, String> {
    let digest = sha256(binary).to_hex();
    if checksum_for(checksum, name) != Some(digest.as_str()) {
        return Err(
            "The hivectl download does not match its checksum. Nothing was installed.".into(),
        );
    }
    let signer = signer_of(binary, bundle, SIGNER_ISSUER).map_err(|e| {
        format!("The signature of the hivectl download could not be verified ({e}). Nothing was installed.")
    })?;
    if !is_hive_release_workflow(&signer) {
        return Err(
            "The hivectl download was not signed by hive's release workflow. Nothing was installed."
                .into(),
        );
    }
    Ok(digest)
}

/// The checksum of the file `name` in `sha256sum` output.
fn checksum_for<'a>(checksum: &'a [u8], name: &str) -> Option<&'a str> {
    std::str::from_utf8(checksum)
        .ok()?
        .lines()
        .find_map(|line| {
            let (digest, file) = line.split_once(char::is_whitespace)?;
            (file.trim_start().trim_start_matches('*') == name).then_some(digest)
        })
}

/// The identity that signed `artifact`, once the bundle holds: the signature,
/// a certificate from Sigstore's public instance issued through `issuer`, and
/// the transparency log entry.
fn signer_of(artifact: &[u8], bundle: &[u8], issuer: &str) -> Result<SubjectAltName, String> {
    let bundle = std::str::from_utf8(bundle).map_err(|e| e.to_string())?;
    let bundle = Bundle::from_json(bundle).map_err(|e| e.to_string())?;
    let root =
        TrustedRoot::from_embedded(SigstoreInstance::PublicGood).map_err(|e| e.to_string())?;
    // The verifier matches whole identities only, and hive's names the
    // release's ref: the caller has to check the identity given here.
    let policy = VerificationPolicy::any_identity().require_issuer(issuer);
    let result =
        sigstore_verify::verify(artifact, &bundle, &policy, &root).map_err(|e| e.to_string())?;
    result
        .identity()
        .cloned()
        .ok_or_else(|| "the certificate names no signer".to_owned())
}

fn is_hive_release_workflow(signer: &SubjectAltName) -> bool {
    matches!(signer, SubjectAltName::Uri(uri) if uri.starts_with(SIGNER_PREFIX))
}

/// Run [`INSTALL_SCRIPT`] in `shell` with the verified `binary`.
async fn install_with(
    shell: std::process::Command,
    digest: &str,
    binary: &[u8],
) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Could not install hivectl: {e}");
    let mut child = Command::from(shell)
        .args(["-c", INSTALL_SCRIPT, "forager-install", digest])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(failed)?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let output = timeout(INSTALL_TIMEOUT, async {
        // A script that stopped early closes its input; its exit status says
        // why, and the digest catches a copy that was cut short.
        let _ = stdin.write_all(binary).await;
        drop(stdin);
        child.wait_with_output().await
    })
    .await
    .map_err(|_| "Installing hivectl took too long.")?
    .map_err(failed)?;
    match output.status.code() {
        Some(0) => Ok(()),
        Some(ALREADY_THERE) => Err("There is already a hivectl on this computer that Forager could not run, so it did not install another. It is on your PATH or in ~/.local/bin. Remove it, then choose Download and install hivectl again.".into()),
        _ => Err(format!(
            "Could not install hivectl: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    /// A bundle cosign v3 wrote with `sign-blob --bundle`, for [`SIGNED`],
    /// signed through GitHub's login by a person and not by hive. From the
    /// test data of the sigstore-verify crate (Apache-2.0).
    const BUNDLE: &[u8] =
        include_bytes!("../../../tests/hive_fixtures/cosign_v3_blob.sigstore.json");
    const SIGNED: &[u8] = b"test content for cosign\n";
    const BUNDLE_ISSUER: &str = "https://github.com/login/oauth";

    const NAME: &str = "hivectl-linux-amd64";

    /// A release with an uploaded asset for each of `names`.
    fn release(names: &[&str]) -> Value {
        let assets: Vec<Value> = names
            .iter()
            .map(|name| {
                json!({
                    "name": name,
                    "state": "uploaded",
                    "browser_download_url": format!("{ASSET_URL_PREFIX}v7.0.0/{name}"),
                })
            })
            .collect();
        json!({ "tag_name": "v7.0.0", "assets": assets })
    }

    const AMD64: [&str; 3] = [
        NAME,
        "hivectl-linux-amd64.sha256",
        "hivectl-linux-amd64.sigstore.json",
    ];

    #[test]
    fn how_an_install_ended_is_logged() {
        crate::captured_log::start();

        let refused = "The hivectl download does not match its checksum. Nothing was installed.";
        assert_eq!(logged(Err(refused.into())), Err(refused.to_string()));
        assert_eq!(logged(Ok(())), Ok(()));

        assert_eq!(
            crate::captured_log::take(&["hivectl"]),
            [
                format!("WARN hivectl was not installed: {refused}"),
                "INFO hivectl was installed to ~/.local/bin".to_string(),
            ]
        );
    }

    #[test]
    fn a_release_with_all_three_assets_for_this_computer_is_offered() {
        let assets = assets_in(&release(&AMD64), "x86_64").unwrap();
        assert_eq!(assets.name, NAME);
        assert_eq!(
            assets.binary_url,
            format!("{ASSET_URL_PREFIX}v7.0.0/{NAME}")
        );
        assert_eq!(
            assets.checksum_url,
            format!("{ASSET_URL_PREFIX}v7.0.0/{NAME}.sha256")
        );
        assert_eq!(
            assets.bundle_url,
            format!("{ASSET_URL_PREFIX}v7.0.0/{NAME}.sigstore.json")
        );

        assert_eq!(assets_in(&release(&AMD64), "aarch64"), None);
        assert_eq!(assets_in(&release(&AMD64), "riscv64"), None);
    }

    #[test]
    fn a_release_that_lacks_one_of_the_assets_is_not_offered() {
        for missing in AMD64 {
            let rest: Vec<&str> = AMD64.into_iter().filter(|name| *name != missing).collect();
            assert_eq!(assets_in(&release(&rest), "x86_64"), None, "{missing}");
        }
        // hive's releases before the signed binaries.
        assert_eq!(
            assets_in(&release(&["hive-v6.416.2-NOTICE"]), "x86_64"),
            None
        );
        assert_eq!(assets_in(&json!({}), "x86_64"), None);
    }

    #[test]
    fn an_asset_that_is_not_uploaded_or_not_hives_is_not_offered() {
        let mut uploading = release(&AMD64);
        uploading["assets"][2]["state"] = json!("starter");
        assert_eq!(assets_in(&uploading, "x86_64"), None);

        let mut elsewhere = release(&AMD64);
        elsewhere["assets"][0]["browser_download_url"] = json!("https://evil.example/hivectl");
        assert_eq!(assets_in(&elsewhere, "x86_64"), None);
    }

    #[test]
    fn the_download_follows_redirects_to_github_only() {
        for (url, allowed) in [
            ("https://github.com/hivecommons/hive", true),
            ("https://release-assets.githubusercontent.com/x", true),
            ("https://evil.example/x", false),
            ("https://githubusercontent.com.evil.example/x", false),
            ("https://evilgithubusercontent.com/x", false),
        ] {
            assert_eq!(is_github_host(&Url::parse(url).unwrap()), allowed, "{url}");
        }
    }

    #[tokio::test]
    async fn a_download_over_the_limit_is_refused() {
        for (limit, fits) in [(5, true), (4, false)] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/hivectl", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0u8; 4096]).await.unwrap();
                let reply =
                    b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello";
                let _ = stream.write_all(reply).await;
            });
            let body = fetch(&Client::new(), &url, limit).await;
            assert_eq!(body.is_ok(), fits, "{body:?}");
            server.await.unwrap();
        }
    }

    #[test]
    fn the_checksum_is_the_one_for_the_file() {
        let file = b"aa  other\nbb  hivectl-linux-amd64\n";
        assert_eq!(checksum_for(file, NAME), Some("bb"));
        assert_eq!(checksum_for(b"cc *hivectl-linux-amd64\n", NAME), Some("cc"));
        assert_eq!(checksum_for(b"aa  hivectl-linux-arm64\n", NAME), None);
        assert_eq!(checksum_for(b"aa\n", NAME), None);
        assert_eq!(checksum_for(b"", NAME), None);
    }

    #[test]
    fn a_cosign_bundle_gives_its_signer() {
        let signer = signer_of(SIGNED, BUNDLE, BUNDLE_ISSUER).unwrap();
        assert!(matches!(signer, SubjectAltName::Email(_)));
        assert!(!is_hive_release_workflow(&signer));
    }

    #[test]
    fn a_bundle_that_does_not_hold_is_refused() {
        assert!(signer_of(b"another file", BUNDLE, BUNDLE_ISSUER).is_err());
        assert!(signer_of(SIGNED, BUNDLE, SIGNER_ISSUER).is_err());
        assert!(signer_of(SIGNED, b"{}", BUNDLE_ISSUER).is_err());
        assert!(signer_of(SIGNED, b"", BUNDLE_ISSUER).is_err());
    }

    #[test]
    fn only_hives_release_workflow_is_the_signer() {
        let uri = |uri: &str| SubjectAltName::Uri(uri.to_owned());
        assert!(is_hive_release_workflow(&uri(
            "https://github.com/hivecommons/hive/.github/workflows/tagged-release.yml@refs/heads/v6"
        )));
        for other in [
            "https://github.com/hivecommons/hive/.github/workflows/docker.yml@refs/heads/v6",
            "https://github.com/hivecommons/hive-fork/.github/workflows/tagged-release.yml@refs/heads/v6",
            "https://github.com/evil/hive/.github/workflows/tagged-release.yml@refs/heads/v6",
            "https://github.com/hivecommons/hive/.github/workflows/tagged-release.yml",
        ] {
            assert!(!is_hive_release_workflow(&uri(other)), "{other}");
        }
        let email = SubjectAltName::Email(format!("{SIGNER_PREFIX}refs/heads/v6"));
        assert!(!is_hive_release_workflow(&email));
    }

    #[test]
    fn a_download_is_verified_only_with_both_proofs() {
        let checksum = format!("{}  {NAME}\n", sha256(SIGNED).to_hex());

        let wrong_checksum = verify(NAME, b"another file", checksum.as_bytes(), BUNDLE);
        assert!(wrong_checksum.unwrap_err().contains("checksum"));
        // The checksum holds, and the signature is somebody else's.
        let wrong_signer = verify(NAME, SIGNED, checksum.as_bytes(), BUNDLE);
        assert!(wrong_signer.unwrap_err().contains("signature"));
    }

    /// The host's shell with a home of the test's own.
    fn shell(home: &Path, path: &str) -> std::process::Command {
        let mut shell = std::process::Command::new("sh");
        shell.env("HOME", home).env("PATH", path);
        shell
    }

    const SYSTEM_PATH: &str = "/usr/bin:/bin";

    #[tokio::test]
    async fn a_verified_hivectl_is_installed_as_a_program() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".local/bin");
        let path = format!("{SYSTEM_PATH}:{}", bin.display());

        let digest = sha256(SIGNED).to_hex();
        install_with(shell(home.path(), &path), &digest, SIGNED)
            .await
            .unwrap();

        let installed = bin.join("hivectl");
        assert_eq!(std::fs::read(&installed).unwrap(), SIGNED);
        let mode = std::fs::metadata(&installed).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn an_install_off_the_sessions_path_is_an_install() {
        let home = tempfile::tempdir().unwrap();
        let digest = sha256(SIGNED).to_hex();
        let said = install_with(shell(home.path(), SYSTEM_PATH), &digest, SIGNED).await;
        assert_eq!(said, Ok(()));
        assert!(home.path().join(".local/bin/hivectl").exists());
    }

    #[tokio::test]
    async fn a_hivectl_that_is_there_is_not_replaced() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("hivectl"), "mine").unwrap();

        let digest = sha256(SIGNED).to_hex();
        let said = install_with(shell(home.path(), SYSTEM_PATH), &digest, SIGNED).await;
        let said = said.unwrap_err();
        assert!(said.contains("already a hivectl"), "{said}");
        assert!(!said.contains("log out"), "{said}");
        assert_eq!(std::fs::read(bin.join("hivectl")).unwrap(), b"mine");
    }

    #[tokio::test]
    async fn a_copy_that_is_not_the_verified_file_is_not_installed() {
        let home = tempfile::tempdir().unwrap();
        let digest = sha256(SIGNED).to_hex();
        let cut_short = &SIGNED[..5];
        let said = install_with(shell(home.path(), SYSTEM_PATH), &digest, cut_short).await;
        assert!(said.is_err());
        let left = std::fs::read_dir(home.path().join(".local/bin"))
            .unwrap()
            .count();
        assert_eq!(left, 0);
    }

    /// Whether `FORAGER_E2E_HIVECTL` asks for the network test. Only the exact
    /// value `1` does, as in `scripts/build-linux.sh` and `docs/building.md`;
    /// `0`, `false` and an empty value leave it off.
    fn e2e_enabled(value: Option<&std::ffi::OsStr>) -> bool {
        value == Some(std::ffi::OsStr::new("1"))
    }

    #[test]
    fn the_e2e_gate_is_on_only_for_one() {
        use std::ffi::OsStr;
        assert!(e2e_enabled(Some(OsStr::new("1"))));
        for off in [None, Some(""), Some("0"), Some("false"), Some("true"), Some("11")] {
            assert!(!e2e_enabled(off.map(OsStr::new)), "{off:?}");
        }
    }

    /// The end-to-end check against hive's real latest release (#469): the
    /// signed assets the offer would use, downloaded and put through the
    /// same verification [`install`] does. It reads GitHub, so it returns
    /// early unless `FORAGER_E2E_HIVECTL` is `1`, which only CI sets (see
    /// `scripts/build-linux.sh`); that keeps every other run network-free
    /// while still compiling the test with the workspace suite, whose one
    /// invocation then covers it with no extra build (#863). A latest
    /// release without the assets, or a GitHub that does not answer, is a
    /// skip and not a failure: the offer is absent then, exactly as on a
    /// contributor's computer. Assets that are there but do not verify
    /// fail, because that is the contract with hive's release workflow.
    #[tokio::test]
    async fn the_latest_hive_release_verifies() {
        if !e2e_enabled(std::env::var_os("FORAGER_E2E_HIVECTL").as_deref()) {
            eprintln!("skipped: FORAGER_E2E_HIVECTL is not 1.");
            return;
        }
        let assets = match latest_assets().await {
            Ok(assets) => assets,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let Some(assets) = assets else {
            eprintln!("skipped: hive's latest release carries no signed hivectl.");
            return;
        };
        let client = download_client().unwrap();
        let binary = fetch(&client, &assets.binary_url, MAX_BINARY_BYTES)
            .await
            .unwrap();
        let checksum = fetch(&client, &assets.checksum_url, MAX_PROOF_BYTES)
            .await
            .unwrap();
        let bundle = fetch(&client, &assets.bundle_url, MAX_PROOF_BYTES)
            .await
            .unwrap();
        let digest = verify(&assets.name, &binary, &checksum, &bundle).unwrap();
        eprintln!(
            "verified {} from hive's latest release: {} bytes, sha256 {digest}.",
            assets.name,
            binary.len()
        );
    }
}
