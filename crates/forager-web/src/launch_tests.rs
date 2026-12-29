use super::*;

#[test]
fn only_the_foragers_own_tab_address_is_an_answer() {
    let ticket = "f".repeat(64);
    assert!(is_own_tab_address(
        &format!("http://127.0.0.1:47837/open?ticket={ticket}"),
        47837
    ));
    // Another scheme, site, host or port is not, nor another path or query.
    assert!(!is_own_tab_address(
        &format!("https://evil.example/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://evil.example/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://localhost:47837/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://127.0.0.1:47838/open?ticket={ticket}"),
        47837
    ));
    assert!(!is_own_tab_address(
        &format!("http://127.0.0.1:47837/open?ticket={ticket}&next=/x"),
        47837
    ));
    assert!(!is_own_tab_address(
        "http://127.0.0.1:47837/index.html",
        47837
    ));
    // The ticket itself is only hexadecimal digits, and never empty.
    assert!(!is_own_tab_address("http://127.0.0.1:47837/open?ticket=", 47837));
    assert!(!is_own_tab_address(
        "http://127.0.0.1:47837/open?ticket=http://evil.example",
        47837
    ));
}
