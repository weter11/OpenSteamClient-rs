use crate::models::SessionState;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use std::path::PathBuf;
use tokio::fs;

pub fn config_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("io", "CustomSteamLauncher", "CustomSteamLauncher")
        .context("failed to resolve config directory")?;
    Ok(dirs.config_dir().to_path_buf())
}

pub fn opensteam_image_cache_dir() -> Result<PathBuf> {
    Ok(PathBuf::from("./config/CustomSteamLauncher/images"))
}

pub async fn load_session() -> Result<SessionState> {
    let session_path = config_dir()?.join("session.json");
    if !session_path.exists() {
        return Ok(SessionState::default());
    }

    let raw = fs::read_to_string(&session_path)
        .await
        .with_context(|| format!("failed reading {}", session_path.display()))?;
    let state = serde_json::from_str(&raw)
        .with_context(|| format!("failed parsing {}", session_path.display()))?;
    Ok(state)
}

pub async fn save_session(session: &SessionState) -> Result<()> {
    let config = config_dir()?;
    fs::create_dir_all(&config)
        .await
        .with_context(|| format!("failed creating {}", config.display()))?;

    let session_path = config.join("session.json");
    let body = serde_json::to_string_pretty(session)?;
    fs::write(&session_path, body)
        .await
        .with_context(|| format!("failed writing {}", session_path.display()))?;

    Ok(())
}
