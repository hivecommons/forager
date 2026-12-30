use super::*;

#[test]
fn a_link_names_a_hive() {
    assert_eq!(from_args(&[]), Ok(None));
    assert_eq!(
        from_args(&[
            "--no-browser".into(),
            "forager://hive/https%3A%2F%2Fhub.example%2Fbees".into()
        ]),
        Ok(Some("https://hub.example/bees".into()))
    );
    // An address the link left plain reads as itself.
    assert_eq!(
        from_args(&["forager://hive/https://hub.example:3001/bees".into()]),
        Ok(Some("https://hub.example:3001/bees".into()))
    );
    // A scheme is read without regard to case, as a browser reads it.
    assert_eq!(
        from_args(&["Forager://hive/https%3A%2F%2Fhive.example".into()]),
        Ok(Some("https://hive.example".into()))
    );
}

#[test]
fn a_link_that_names_no_hive_says_so() {
    for link in [
        "forager://",
        "forager://hive/",
        "forager://hives/https://hub.example",
        "forager://open?hive=https://hub.example",
    ] {
        assert_eq!(
            from_args(&[link.into()]),
            Err("This Forager link does not name a hive.".into()),
            "{link}"
        );
    }
    // Only a Forager link is one: another address is not read as a link.
    assert_eq!(
        from_args(&["https://forager.example/hive/x".into()]),
        Ok(None)
    );
}

#[test]
fn the_page_a_tab_opens_at() {
    use forager_core::service::state_machine::ServiceStateMachine;
    let mut state = ServiceStateMachine::initial_state();
    // Without a link, the tab opens where it always did.
    assert_eq!(landing(None, &Ok(state.clone())), "/");
    // The first time, Welcome comes before the hive, and names it after it.
    assert_eq!(
        landing(Some("https://hub.example/bees"), &Ok(state.clone())),
        "/first-run.html?hive=https%3A%2F%2Fhub.example%2Fbees"
    );
    state.setup.consent = CheckResult::Ok;
    assert_eq!(
        landing(Some("https://hub.example/bees"), &Ok(state.clone())),
        "/choose-hive.html?hive=https%3A%2F%2Fhub.example%2Fbees"
    );
    // A service that does not answer decides nothing: the Hives page.
    assert_eq!(
        landing(Some("https://hub.example/bees"), &Err("no answer".into())),
        "/choose-hive.html?hive=https%3A%2F%2Fhub.example%2Fbees"
    );
}

#[test]
fn a_hives_address_in_a_parameter_cannot_end_it_or_name_another_page() {
    assert_eq!(
        encode_query("https://hub.example/bees"),
        "https%3A%2F%2Fhub.example%2Fbees"
    );
    assert_eq!(encode_query("hive.home.example"), "hive.home.example");
    assert_eq!(
        encode_query("a b&c=d?e#f%g/h\\i"),
        "a%20b%26c%3Dd%3Fe%23f%25g%2Fh%5Ci"
    );
    for ender in ['&', '=', '#', '?', '/', '\\', ' '] {
        let encoded = encode_query(&format!("a{ender}b"));
        assert!(!encoded.contains(ender), "{encoded}");
    }
    // A `%` is escaped too, as `%25`, so a reader of the parameter cannot
    // take it for the start of an escape of the bytes after it.
    assert_eq!(encode_query("a%b"), "a%25b");
}

#[test]
fn decoding_reads_what_encoding_wrote_and_leaves_the_rest_alone() {
    assert_eq!(decode("https%3A%2F%2Fhub.example%2Fbees"), "https://hub.example/bees");
    assert_eq!(decode("https://hub.example/bees"), "https://hub.example/bees");
    // A `%` that names no byte is a `%`, not the start of an escape.
    assert_eq!(decode("100%"), "100%");
    // Hex digits are read without regard to case, and the byte after an
    // escape is left alone.
    assert_eq!(decode("a%2bb"), "a+b");
    assert_eq!(decode("a%2Bb"), "a+b");
    assert_eq!(decode("a%zz"), "a%zz");
    assert_eq!(decode("a%2"), "a%2");
    // What encoding wrote, decoding reads back.
    for address in [
        "https://hub.example/bees",
        "http://hive.home.example:3001/bees",
        "wss://hub.example/contribute",
        "a b&c=d?e#f%g",
    ] {
        assert_eq!(decode(&encode_query(address)), address);
    }
}
