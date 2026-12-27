//! The Claude Code sign-in opens one page in the browser. The test changes the
//! environment of its process, so it is the only one in this file.
#![cfg(unix)]

use forager_core::hive::hivectl::auth::sign_in_claude_with;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn program(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `claude auth login` opens a page of its own with the program in `BROWSER`,
/// which gives no code to paste. hivectl gives Forager the address of the page
/// that does, and hands its own environment on to `claude`.
#[tokio::test]
async fn claude_code_opens_no_second_page() {
    let dir = tempfile::tempdir().unwrap();
    let (browser, hivectl) = (dir.path().join("browser"), dir.path().join("hivectl"));
    let opened = dir.path().join("opened-by-claude");
    program(&browser, &format!("#!/bin/sh\necho \"$1\" >> '{}'\n", opened.display()));
    program(
        &hivectl,
        r#"#!/bin/sh
"$BROWSER" 'https://claude.ai/oauth/authorize?redirect_uri=http%3A%2F%2Flocalhost'
echo '{"schema":"hive.ai_login/v1","event":"open_url","url":"https://claude.ai/oauth/authorize?code=true"}'
echo '{"event":"need_code"}'
read -r code
test "$code" = claude-fixture && echo '{"event":"done","ok":true}'
"#,
    );
    // SAFETY: this is the only test of the process, and nothing it started
    // reads the environment yet.
    unsafe { std::env::set_var("BROWSER", &browser) };

    let mut pages = Vec::new();
    let open = |url: &str| {
        pages.push(url.to_string());
        Ok(())
    };
    let code = || std::future::ready(Some("claude-fixture".to_string()));
    let ended = sign_in_claude_with(hivectl.to_str(), open, code).await;

    assert_eq!(ended, Ok(()));
    assert_eq!(pages, ["https://claude.ai/oauth/authorize?code=true"]);
    let by_claude = std::fs::read_to_string(&opened).unwrap_or_default();
    assert_eq!(by_claude, "", "Claude Code opened a second page");
}
