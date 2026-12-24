//! Error types for forager-core.

use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Json(serde_json::Error),
    Toml(toml::de::Error),
    TokioTask(tokio::task::JoinError),
    Protocol(String),
    Hivectl(String),
    Http(reqwest::Error),
    Config(String),
    NotFound(String),
    PermissionDenied(String),
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O error: {}", e),
            Error::Json(e) => write!(f, "JSON error: {}", e),
            Error::Toml(e) => write!(f, "TOML error: {}", e),
            Error::TokioTask(e) => write!(f, "Task error: {}", e),
            Error::Protocol(e) => write!(f, "Protocol error: {}", e),
            Error::Hivectl(e) => write!(f, "hivectl error: {}", e),
            Error::Http(e) => write!(f, "HTTP error: {}", e),
            Error::Config(e) => write!(f, "Config error: {}", e),
            Error::NotFound(e) => write!(f, "Not found: {}", e),
            Error::PermissionDenied(e) => write!(f, "Permission denied: {}", e),
            Error::Other(e) => write!(f, "Error: {}", e),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            Error::Json(e) => Some(e),
            Error::Toml(e) => Some(e),
            Error::TokioTask(e) => Some(e),
            Error::Http(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

impl From<toml::de::Error> for Error {
    fn from(e: toml::de::Error) -> Self {
        Error::Toml(e)
    }
}

impl From<tokio::task::JoinError> for Error {
    fn from(e: tokio::task::JoinError) -> Self {
        Error::TokioTask(e)
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error::Http(e)
    }
}

impl From<std::string::FromUtf8Error> for Error {
    fn from(e: std::string::FromUtf8Error) -> Self {
        Error::Other(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display() {
        let err = Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "file not found"));
        assert!(err.to_string().contains("I/O error"));
    }

    #[test]
    fn display_prefixes_every_message_variant() {
        let cases = [
            (Error::Protocol("p".into()), "Protocol error: p"),
            (Error::Hivectl("h".into()), "hivectl error: h"),
            (Error::Config("c".into()), "Config error: c"),
            (Error::NotFound("n".into()), "Not found: n"),
            (Error::PermissionDenied("d".into()), "Permission denied: d"),
            (Error::Other("o".into()), "Error: o"),
        ];
        for (err, want) in cases {
            assert_eq!(err.to_string(), want);
        }
    }

    #[test]
    fn source_is_exposed_only_for_wrapped_errors() {
        use std::error::Error as _;
        let io = Error::Io(std::io::Error::other("boom"));
        assert!(io.source().is_some());
        let json = Error::from(serde_json::from_str::<u8>("x").unwrap_err());
        assert!(json.source().is_some());
        let toml_err = Error::from(toml::from_str::<toml::Value>("= 1").unwrap_err());
        assert!(toml_err.source().is_some());
        assert!(Error::Protocol("p".into()).source().is_none());
        assert!(Error::Other("o".into()).source().is_none());
    }

    #[test]
    fn from_conversions_pick_the_matching_variant() {
        let io: Error = std::io::Error::other("x").into();
        assert!(matches!(io, Error::Io(_)));
        let json: Error = serde_json::from_str::<u8>("x").unwrap_err().into();
        assert!(matches!(json, Error::Json(_)));
        assert!(json.to_string().starts_with("JSON error: "));
        let toml: Error = toml::from_str::<toml::Value>("= 1").unwrap_err().into();
        assert!(matches!(toml, Error::Toml(_)));
        assert!(toml.to_string().starts_with("TOML error: "));
        let utf8: Error = String::from_utf8(vec![0xff]).unwrap_err().into();
        assert!(matches!(utf8, Error::Other(_)));
    }

    #[tokio::test]
    async fn tokio_task_join_error_display_source_and_from() {
        use std::error::Error as _;
        let join_err = tokio::spawn(async { panic!("task panicked") })
            .await
            .unwrap_err();
        let err: Error = join_err.into();
        assert!(matches!(err, Error::TokioTask(_)));
        assert!(err.to_string().starts_with("Task error: "));
        assert!(err.source().is_some());
    }

    // reqwest::Error has no public constructor, but an unparseable URL makes
    // RequestBuilder::send short-circuit with a builder-kind error before any
    // network I/O, so a genuine reqwest::Error is obtainable offline.
    #[tokio::test]
    async fn http_error_display_source_and_from() {
        use std::error::Error as _;
        let req_err = reqwest::Client::new()
            .get("not a url")
            .send()
            .await
            .unwrap_err();
        let err: Error = req_err.into();
        assert!(matches!(err, Error::Http(_)));
        assert!(err.to_string().starts_with("HTTP error: "));
        assert!(err.source().is_some());
    }
}
