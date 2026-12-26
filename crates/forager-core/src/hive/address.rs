//! A hive's own address, as a contributor types it or hivectl keeps it.

use crate::hive::HiveError;
use std::net::IpAddr;

/// The address of one hive. `ws://` and `http://` name the same hive, and so
/// do `wss://` and `https://`; an encrypted and an unencrypted address do not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiveAddress {
    url: reqwest::Url,
}

impl HiveAddress {
    /// Read `address`. An address without a scheme, one with a user name or a
    /// password in it, and one hivectl would not take are refused, with the
    /// sentence to show.
    pub fn parse(address: &str) -> Result<Self, HiveError> {
        let refused = |text: &str| HiveError::Address(text.to_string());
        let address = address.trim();
        let mut url = reqwest::Url::parse(address)
            .map_err(|_| refused("Type the hive's whole address, starting with https:// or http://."))?;
        let scheme = match url.scheme() {
            "https" | "wss" => "https",
            "http" | "ws" => "http",
            _ => return Err(refused("The address has to start with https:// or http://.")),
        };
        // Never repeated in a message: it may be a password.
        if !url.username().is_empty() || url.password().is_some() {
            return Err(refused("Type the address without a user name or a password in it."));
        }
        let changed = url.set_scheme(scheme).is_ok();
        if !changed || url.host_str().is_none_or(str::is_empty) {
            return Err(refused("The address has no host."));
        }
        url.set_query(None);
        url.set_fragment(None);
        let path = url.path().trim_end_matches('/');
        let path = path.strip_suffix("/contribute").unwrap_or(path).to_string();
        url.set_path(&path);
        // hivectl keeps its addresses in a file a shell reads (`validateEnvValue`).
        if url.as_str().contains([',', '$', '`', '\'', '"', '\\']) {
            return Err(refused("The address has a character in it that hivectl does not take."));
        }
        Ok(Self { url })
    }

    /// The HTTP address the hive's API is under, without a `/` at its end.
    pub fn base(&self) -> String {
        self.url.as_str().trim_end_matches('/').to_string()
    }

    /// Whether what is sent there is not encrypted.
    pub fn is_http(&self) -> bool {
        self.url.scheme() == "http"
    }

    /// The address to register with and to give the relay, which takes only
    /// `ws://` and `wss://`.
    pub fn contribute(&self) -> String {
        format!("{}/contribute", self.base().replacen("http", "ws", 1))
    }

    /// Refuse an address that means the computer it is used on: the relay
    /// uses it inside a container, where that is the container.
    pub fn refuse_this_computer(&self) -> Result<(), HiveError> {
        let host = self.url.host_str().unwrap_or_default().trim_end_matches('.');
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>();
        let here = match ip.map(|ip| ip.to_canonical()) {
            Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
            Err(_) => host == "localhost" || host.ends_with(".localhost"),
        };
        if !here {
            return Ok(());
        }
        let port = self.url.port().map(|port| format!(":{port}")).unwrap_or_default();
        Err(HiveError::Address(format!(
            "Forager cannot use localhost here. The agent runs in a container, where localhost means the container itself. Use this computer's name or network address, such as {}://192.168.1.20{port}.",
            self.url.scheme()
        )))
    }

    /// A name for the hive that hivectl takes: the first part of its host, as
    /// hivectl's `ProfileNameFromHub` has it, or the whole of a number
    /// address, whose first part says nothing.
    pub fn suggested_name(&self) -> String {
        let host = self.url.host_str().unwrap_or_default().trim_matches(['[', ']']);
        let part = match host.parse::<IpAddr>() {
            Ok(_) => host,
            Err(_) => host.split('.').next().unwrap_or_default(),
        };
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_');
        let name: String = part.chars().map(|c| if allowed(c) { c } else { '-' }).collect();
        // Room for a number after it, within hivectl's 64.
        let name: String = name.trim_matches('-').chars().take(60).collect();
        if name.is_empty() { "hive".to_string() } else { name }
    }
}

/// Whether `address` is a hive's address without encryption.
pub fn is_http(address: &str) -> bool {
    HiveAddress::parse(address).is_ok_and(|address| address.is_http())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(address: &str) -> HiveAddress {
        HiveAddress::parse(address).unwrap_or_else(|e| panic!("{address}: {e}"))
    }

    #[test]
    fn the_ways_to_write_an_address_are_one_address() {
        for same in ["https://Hive.example", "wss://hive.example/contribute", " https://hive.example:443/contribute/?a#b "] {
            let address = parse(same);
            assert_eq!((address.base().as_str(), address.is_http()), ("https://hive.example", false));
            assert_eq!(address.contribute(), "wss://hive.example/contribute");
        }
        let http = parse("http://hive.home:3001/bees/");
        assert_eq!((http.base().as_str(), http.is_http()), ("http://hive.home:3001/bees", true));
        assert_eq!(http.contribute(), "ws://hive.home:3001/bees/contribute");
        assert_ne!(parse("http://hive.example"), parse("https://hive.example"));
    }

    #[test]
    fn an_address_that_cannot_be_used_is_refused_in_words() {
        for (address, word) in [
            ("hive.example", "whole address"),
            ("", "whole address"),
            ("ftp://hive.example", "https://"),
            ("https://bee:secret-placeholder@hive.example", "password"),
            ("https://hive.example/a,b", "character"),
        ] {
            let said = HiveAddress::parse(address).unwrap_err().to_string();
            assert!(said.contains(word), "{address}: {said}");
            assert!(!said.contains("secret-placeholder"));
        }
    }

    #[test]
    fn an_address_that_means_this_computer_is_told_apart() {
        for here in ["http://localhost:3001", "http://LOCALHOST.", "https://a.localhost", "http://127.0.0.1", "http://127.9.9.9", "http://127.1", "http://0.0.0.0", "http://[::1]:3001", "http://[::ffff:127.0.0.1]"] {
            let said = parse(here).refuse_this_computer().unwrap_err().to_string();
            assert!(said.starts_with("Forager cannot use localhost here."), "{here}: {said}");
        }
        for there in ["http://192.168.1.20:3001", "http://localhost.example", "http://[fd00::1]"] {
            assert!(parse(there).refuse_this_computer().is_ok(), "{there}");
        }
    }

    #[test]
    fn a_name_is_suggested_that_hivectl_takes() {
        for (address, name) in [
            ("https://Garden-hive.example", "garden-hive"),
            ("http://192.168.1.20:3001", "192-168-1-20"),
            ("http://[fd00::1]", "fd00--1"),
            ("https://hive", "hive"),
        ] {
            assert_eq!(parse(address).suggested_name(), name);
            crate::join::validate_hive_name(name).unwrap();
        }
        let long = format!("https://{}.example", "a".repeat(63));
        assert_eq!(parse(&long).suggested_name().len(), 60);
    }
}
