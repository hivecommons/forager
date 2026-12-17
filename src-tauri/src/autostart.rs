//! Autostart management for "start at login" feature.

use anyhow::Result;
use std::path::PathBuf;

/// Path to the autostart desktop entry.
fn autostart_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("autostart")
        .join("forager.desktop")
}

/// Enable or disable autostart.
pub async fn set_autostart(enabled: bool) -> Result<()> {
    let path = autostart_path();

    if enabled {
        let exe = std::env::current_exe()?;
        let content = format!(
            r#"[Desktop Entry]
Type=Application
Name=Forager
Exec={} --service
Hidden=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
"#,
            exe.display()
        );

        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&path, content).await?;
    } else {
        let _ = tokio::fs::remove_file(&path).await;
    }

    Ok(())
}

/// Check if autostart is currently enabled.
pub async fn is_autostart_enabled() -> bool {
    let path = autostart_path();
    path.exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn autostart_roundtrip() {
        set_autostart(true).await.unwrap();
        assert!(is_autostart_enabled().await);

        set_autostart(false).await.unwrap();
        assert!(!is_autostart_enabled().await);
    }
}
