//! The link that opens Forager at a hive (#798, Part 2): a web page, such as
//! a hive's contributor page, names the hive in a link of Forager's own
//! scheme, and the desktop hands the link to the installed program.
//!
//! ```text
//! forager://hive/<the hive's address, percent-encoded>
//! ```
//!
//! The link only points at a hive. The tab it opens lands on the Hives page
//! with the hive asked and shown, as when a contributor types its address
//! there; it never joins, agrees, starts or changes a setting. A hive that
//! is not valid, or that does not answer, gets that page's message for it.

use forager_core::state::{CheckResult, ForagerState};

/// What every Forager link starts with. The desktop is told to give links
/// of this scheme to the program when it is installed (Part 3).
const SCHEME: &str = "forager://";

/// The hive a Forager link names, from the program's arguments: the first
/// one that is a Forager link, as the desktop passes the link the person
/// opened. `Ok(None)` when no argument is a Forager link. `Err` carries the
/// sentence to show when one is a Forager link that names no hive.
pub fn from_args(args: &[String]) -> Result<Option<String>, String> {
    for arg in args {
        let Some(rest) = after_scheme(arg) else {
            continue;
        };
        return match rest.strip_prefix("hive/") {
            Some(address) if !address.is_empty() => Ok(Some(decode(address))),
            _ => Err("This Forager link does not name a hive.".into()),
        };
    }
    Ok(None)
}

/// What follows the scheme in `arg`, when `arg` is a Forager link: a scheme
/// is read without regard to case, as a browser reads the one it hands to
/// the desktop.
fn after_scheme(arg: &str) -> Option<&str> {
    let scheme = arg.get(..SCHEME.len())?;
    scheme.eq_ignore_ascii_case(SCHEME).then_some(&arg[SCHEME.len()..])
}

/// The page a tab opens at: `/` when no hive is named, and otherwise the
/// Hives page asking after the named hive — through Welcome first when
/// consent has not been given, with the hive still named after it. Nothing
/// but the page and the hive's address is in it, and the address is encoded,
/// so it cannot end the parameter or name another page.
pub fn landing(hive: Option<&str>, state: &Result<ForagerState, String>) -> String {
    let Some(hive) = hive else {
        return "/".into();
    };
    let page = match state {
        Ok(state) if state.setup.consent != CheckResult::Ok => "first-run.html",
        _ => "choose-hive.html",
    };
    format!("/{page}?hive={}", encode_query(hive))
}

/// `value` as the value of a query parameter: each byte that is not a plain
/// letter, digit or `-._~` is written as the `%`-escape of its two
/// hexadecimal digits, so nothing in it can end the parameter or the
/// address.
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let plain = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if plain {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decode `text`, as a link writes a hive's address: each `%`
/// followed by two hexadecimal digits becomes the byte they name; anything
/// else stays as it is, so an address the link left plain still reads as
/// itself.
pub fn decode(text: &str) -> String {
    fn digit(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && bytes.len() >= at + 3 {
            if let (Some(high), Some(low)) = (digit(bytes[at + 1]), digit(bytes[at + 2])) {
                out.push(high * 16 + low);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
