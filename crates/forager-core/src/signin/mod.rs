pub mod github;

/// Write why a sign-in failed to the log. The window shows the error once, and
/// a feedback report sends the log, not what was on the screen.
pub(crate) fn log_failure(provider: &str, error: &impl std::fmt::Display) {
    // What hivectl says on stderr can run over several lines.
    let error = error.to_string().replace(char::is_control, " ");
    if crate::hive::hivectl::contains_token(&error) {
        tracing::warn!("{provider} sign-in failed: the error carries a token and is withheld");
    } else {
        tracing::warn!("{provider} sign-in failed: {error}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_logged_failure_is_one_line_and_holds_no_token() {
        crate::captured_log::start();
        // Put together here so that the file holds nothing token-shaped.
        let token = format!("ghp_{}", "a".repeat(36));

        super::log_failure("GitHub", &"refused\nby hivectl");
        super::log_failure("GitHub", &format!("refused {token}"));

        assert_eq!(
            crate::captured_log::take(&["sign-in"]),
            [
                "WARN GitHub sign-in failed: refused by hivectl",
                "WARN GitHub sign-in failed: the error carries a token and is withheld",
            ]
        );
    }
}
