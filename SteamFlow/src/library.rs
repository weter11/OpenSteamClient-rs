use crate::models::{GameLibrary, GameModel, LibraryGame, LocalGame, OwnedGame};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::fs;

#[derive(Debug, Deserialize)]
struct LibraryFoldersFile {
    #[serde(default)]
    libraryfolders: HashMap<String, LibraryFolderRecord>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum LibraryFolderRecord {
    LegacyPath(String),
    Detailed {
        path: Option<String>,
        #[serde(flatten)]
        _other: HashMap<String, serde_json::Value>,
    },
    Ignore(HashMap<String, serde_json::Value>),
}

#[derive(Debug, Deserialize)]
struct AppManifestFile {
    #[serde(rename = "AppState", alias = "appstate")]
    app_state: AppState,
}

#[derive(Debug, Deserialize)]
struct AppState {
    appid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    installdir: String,
}

pub async fn find_local_games() -> Result<Vec<LocalGame>> {
    let installed_paths = scan_installed_app_paths().await?;
    let mut all_games = Vec::new();

    for (app_id, install_path) in installed_paths {
        all_games.push(LocalGame {
            app_id,
            name: format!("App {app_id}"),
            install_dir: PathBuf::from(install_path),
            proton_version: None,
        });
    }

    Ok(all_games)
}

pub async fn scan_installed_app_paths() -> Result<HashMap<u32, String>> {
    let mut installed = HashMap::new();
    let libraries = parse_library_folders(default_library_file()).await?;

    for library in libraries {
        let steamapps = library.join("steamapps");
        if !steamapps.exists() {
            continue;
        }

        let mut dir = fs::read_dir(&steamapps)
            .await
            .with_context(|| format!("failed to read {}", steamapps.display()))?;

        while let Some(entry) = dir.next_entry().await? {
            let path = entry.path();
            if !is_app_manifest(&path) {
                continue;
            }

            if let Some((app_id, install_dir)) = parse_app_manifest_install_path(&path).await? {
                installed.insert(app_id, install_dir.to_string_lossy().to_string());
            }
        }
    }

    Ok(installed)
}

fn steam_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(program_files_x86) = std::env::var("PROGRAMFILES(X86)") {
            return PathBuf::from(program_files_x86).join("Steam");
        }
        if let Ok(program_files) = std::env::var("PROGRAMFILES") {
            return PathBuf::from(program_files).join("Steam");
        }
        return PathBuf::from(r"C:\Program Files (x86)\Steam");
    }

    #[cfg(not(target_os = "windows"))]
    {
        directories::BaseDirs::new()
            .map(|d| d.home_dir().to_path_buf())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "~".to_string()))
            })
            .join(".steam/steam")
    }
}

fn default_library_file() -> PathBuf {
    steam_root().join("steamapps/libraryfolders.vdf")
}

fn is_app_manifest(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };

    name.starts_with("appmanifest_") && name.ends_with(".acf")
}

pub async fn parse_library_folders(path: PathBuf) -> Result<Vec<PathBuf>> {
    if !path.exists() {
        return Ok(Vec::new());
    }

    let raw = fs::read_to_string(&path)
        .await
        .with_context(|| format!("failed reading {}", path.display()))?;

    let parsed = keyvalues_serde::from_str::<LibraryFoldersFile>(&raw)
        .or_else(|_| parse_library_folders_fallback(&raw))?;

    let mut libraries = Vec::new();
    for (key, value) in parsed.libraryfolders {
        if !key.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }

        match value {
            LibraryFolderRecord::LegacyPath(p) if !p.is_empty() => libraries.push(PathBuf::from(p)),
            LibraryFolderRecord::Detailed { path: Some(p), .. } if !p.is_empty() => {
                libraries.push(PathBuf::from(p))
            }
            _ => {}
        }
    }

    libraries.sort();
    libraries.dedup();
    Ok(libraries)
}

fn parse_library_folders_fallback(raw: &str) -> Result<LibraryFoldersFile> {
    let mut out = HashMap::new();
    for line in raw.lines() {
        let line = line.trim();
        if !line.contains('"') {
            continue;
        }

        let tokens: Vec<&str> = line.split('"').collect();
        if tokens.len() < 4 {
            continue;
        }
        let key = tokens[1].to_string();
        let value = tokens[3].to_string();

        if key.chars().all(|ch| ch.is_ascii_digit()) && value.contains('/') {
            out.insert(key, LibraryFolderRecord::LegacyPath(value));
        }
    }

    Ok(LibraryFoldersFile {
        libraryfolders: out,
    })
}

async fn parse_app_manifest_install_path(path: &Path) -> Result<Option<(u32, PathBuf)>> {
    let raw = fs::read_to_string(path)
        .await
        .with_context(|| format!("failed reading {}", path.display()))?;

    if let Ok(parsed) = keyvalues_serde::from_str::<AppManifestFile>(&raw) {
        let app_id = match parsed.app_state.appid.parse::<u32>() {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };

        let install_dir = path
            .parent()
            .map(|p| p.join("common").join(parsed.app_state.installdir))
            .unwrap_or_default();

        return Ok(Some((app_id, install_dir)));
    }

    let mut app_id = None;
    let mut install_dir = None;

    for line in raw.lines() {
        let tokens: Vec<&str> = line.trim().split('"').collect();
        if tokens.len() < 4 {
            continue;
        }

        let key = tokens[1];
        let value = tokens[3];
        match key {
            "appid" => app_id = value.parse::<u32>().ok(),
            "installdir" => {
                let library_root = path.parent().map(|p| p.join("common")).unwrap_or_default();
                install_dir = Some(library_root.join(value));
            }
            _ => {}
        }
    }

    match (app_id, install_dir) {
        (Some(id), Some(dir)) => Ok(Some((id, dir))),
        _ => Ok(None),
    }
}

pub fn build_game_library(
    owned: Vec<OwnedGame>,
    installed_paths: HashMap<u32, String>,
) -> GameLibrary {
    let mut games = Vec::new();

    for owned_game in owned {
        let install_path = installed_paths.get(&owned_game.app_id).cloned();
        games.push(LibraryGame {
            app_id: owned_game.app_id,
            name: owned_game.name,
            playtime_forever_minutes: Some(owned_game.playtime_forever_minutes),
            is_installed: install_path.is_some(),
            install_path,
        });
    }

    for (app_id, install_path) in installed_paths {
        if games.iter().any(|g| g.app_id == app_id) {
            continue;
        }

        games.push(LibraryGame {
            app_id,
            name: format!("App {app_id}"),
            playtime_forever_minutes: None,
            is_installed: true,
            install_path: Some(install_path),
        });
    }

    games.sort_by(|a, b| a.name.cmp(&b.name));
    GameLibrary { games }
}

pub fn merge_games(owned: Vec<OwnedGame>, installed: Vec<LocalGame>) -> Vec<GameModel> {
    let mut merged: HashMap<u32, GameModel> = HashMap::new();

    for game in owned {
        merged.insert(
            game.app_id,
            GameModel {
                app_id: game.app_id,
                name: game.name,
                playtime_forever_minutes: Some(game.playtime_forever_minutes),
                install_dir: None,
                proton_version: None,
                image_cache_path: None,
            },
        );
    }

    for local in installed {
        merged
            .entry(local.app_id)
            .and_modify(|existing| {
                existing.install_dir = Some(local.install_dir.clone());
                existing.proton_version = local.proton_version.clone();
                if existing.name.trim().is_empty() {
                    existing.name = local.name.clone();
                }
            })
            .or_insert(GameModel {
                app_id: local.app_id,
                name: local.name,
                playtime_forever_minutes: None,
                install_dir: Some(local.install_dir),
                proton_version: local.proton_version,
                image_cache_path: None,
            });
    }

    let mut games: Vec<GameModel> = merged.into_values().collect();
    games.sort_by(|a, b| a.name.cmp(&b.name));
    games
}
