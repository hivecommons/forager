//! Reading and writing the settings file where Forager keeps it. The test
//! changes the environment of its process, so it is the only one in this file.

use forager_core::{Settings, load_settings, save_settings, settings_path};

/// Start at login is changed by loading the whole file, changing one value and
/// saving. That must keep the consent, and a file that cannot be read must be
/// an error, not defaults that would then be written over it.
#[test]
fn settings_are_kept_in_the_config_folder_and_a_broken_file_is_an_error() {
    let config = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test of the process, and nothing it started
    // reads the environment yet.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", config.path());
    }
    let path = settings_path();
    assert_eq!(path, config.path().join("forager").join("settings.json"));

    // No file yet: the defaults, and reading them writes nothing.
    let missing = load_settings().unwrap();
    assert_eq!(missing.quota_reserve_percent, 20);
    assert!(!missing.start_at_login);
    assert_eq!(missing.consent_given_at(), None);
    assert!(!path.exists());

    // The first save makes the folder too.
    let mut settings = Settings::new();
    settings.quota_reserve_percent = 35;
    settings.give_consent(1_700_000_000);
    save_settings(&settings).unwrap();

    // One value changed in the saved file leaves the others as they were.
    let mut settings = load_settings().unwrap();
    settings.start_at_login = true;
    save_settings(&settings).unwrap();
    let saved = load_settings().unwrap();
    assert!(saved.start_at_login);
    assert_eq!(saved.quota_reserve_percent, 35);
    assert_eq!(saved.consent_given_at(), Some(1_700_000_000));

    std::fs::write(&path, "{ not json").unwrap();
    assert!(load_settings().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
}
