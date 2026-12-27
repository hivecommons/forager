//! Reading and writing the settings file where Forager keeps it. The test
//! changes the environment of its process, so it is the only one in this file.

use forager_core::{Settings, load_settings, save_settings, settings_path};

/// A file that cannot be read is an error, so that a caller that loads,
/// changes one value and saves does not write defaults over the consent.
#[test]
fn settings_are_kept_in_the_config_folder_and_a_broken_file_is_not_replaced() {
    let config = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test of the process, and nothing it started
    // reads the environment yet.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", config.path());
    }
    let path = settings_path();
    assert_eq!(path, config.path().join("forager").join("settings.json"));

    let missing = load_settings().unwrap();
    assert_eq!(missing.quota_reserve_percent, 20);
    assert_eq!(missing.consent_given_at(), None);
    assert!(!path.exists());

    let mut settings = Settings::new();
    settings.start_at_login = true;
    settings.give_consent(1_700_000_000);
    save_settings(&settings).unwrap();

    let saved = load_settings().unwrap();
    assert!(saved.start_at_login);
    assert_eq!(saved.consent_given_at(), Some(1_700_000_000));

    std::fs::write(&path, "{ not json").unwrap();
    assert!(load_settings().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
}
