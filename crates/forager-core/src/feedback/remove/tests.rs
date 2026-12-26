//! Each shape and name of [`super::credentials`] on its own. `typed` applies
//! no other rule, so nothing else takes the value out when one is lost. A
//! report's log is also searched for long random strings, which hides such a
//! loss there; what a contributor types is not.
//!
//! The values are made up and are never printed; a failing assertion names
//! the kind.

use super::typed;

const GONE: &str = "[secret removed]";
/// No digits and no prefix of its own, so no other rule takes it for a secret.
const VALUE: &str = "abcdEFGHijkl";

#[test]
fn every_prefix_marks_a_secret() {
    for prefix in [
        "ghp_",
        "github_pat_",
        "sk-",
        "AIza",
        "ya29.",
        "1//",
        "GOCSPX-",
        "xoxb-",
        "xoxp-",
        "glpat-",
        "hf_",
        "npm_",
        "pypi-",
        "AKIA",
        "ASIA",
        "eyJ",
    ] {
        let shown = typed(&format!("before {prefix}{VALUE} after"));
        assert!(
            shown == format!("before {GONE} after"),
            "a value starting {prefix} stays"
        );
    }
}

#[test]
fn every_name_of_a_secret_hides_its_value() {
    for name in [
        "token",
        "secret",
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "credential",
        "cookie",
        "api_key",
        "api-key",
        "apikey",
        "access_key",
        "private_key",
        "session_id",
        "signature",
    ] {
        for between in ["=", ": "] {
            let shown = typed(&format!("MY_{name}{between}{VALUE} after"));
            assert!(
                shown == format!("MY_{name}{between}{GONE} after"),
                "the value of {name} stays"
            );
        }
    }
}

#[test]
fn every_option_of_a_secret_hides_its_argument() {
    for option in ["--token", "--secret", "--password", "--passphrase", "--key"] {
        let shown = typed(&format!("login {option} {VALUE} after"));
        assert!(
            shown == format!("login {option} {GONE} after"),
            "the argument of {option} stays"
        );
    }
}

#[test]
fn a_header_or_an_address_with_a_sign_in_goes_whole() {
    for (kind, text) in [
        ("authorization", format!("Authorization: Digest {VALUE}")),
        ("proxy", format!("Proxy-Authorization: Digest {VALUE}")),
        ("bearer", format!("Bearer {VALUE}")),
        ("basic", format!("Basic {VALUE}")),
        ("address", format!("ssh://someone:{VALUE}@host/x")),
        ("user-only address", format!("https://{VALUE}@host/x")),
    ] {
        assert!(typed(&text) == GONE, "the {kind} shape stays");
    }
}

#[test]
fn a_private_key_goes_to_its_end_line_or_to_the_end() {
    let begin = concat!("-----BEGIN ", "OPENSSH PRIVATE KEY-----");
    let end = concat!("-----END ", "OPENSSH PRIVATE KEY-----");
    let whole = typed(&format!("before\n{begin}\n{VALUE}\n{end}\nafter"));
    assert!(
        whole == format!("before\n{GONE}\nafter"),
        "a key with its end stays"
    );
    let cut = typed(&format!("before\n{begin}\n{VALUE}\n{VALUE}"));
    assert!(
        cut == format!("before\n{GONE}"),
        "a key without its end stays"
    );
}
