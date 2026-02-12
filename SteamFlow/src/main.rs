use anyhow::{anyhow, Context, Result};
use std::io::{self, Write};
use steamflow::config::load_session;
use steamflow::library::{build_game_library, scan_installed_app_paths};
use steamflow::steam_client::SteamClient;
use steamflow::ui::SteamLauncher;
use tokio::runtime::Runtime;

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let runtime = Runtime::new()?;
    let mut client = SteamClient::new()?;

    let session = runtime.block_on(authenticate(&mut client))?;
    tracing::info!(steam_id = ?session.steam_id, "Authenticated to Steam");

    let owned = runtime
        .block_on(client.fetch_owned_games())
        .unwrap_or_default();
    let installed = runtime
        .block_on(scan_installed_app_paths())
        .unwrap_or_default();
    let library = build_game_library(owned, installed);

    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "SteamFlow",
        options,
        Box::new(move |_cc| Ok(Box::new(SteamLauncher::new(runtime, client, library.games)))),
    )
    .map_err(|err| anyhow!("failed to start SteamFlow UI: {err}"))?;

    Ok(())
}

async fn authenticate(client: &mut SteamClient) -> Result<steamflow::models::SessionState> {
    let saved = load_session().await?;

    if saved.refresh_token.is_some() && saved.account_name.is_some() {
        if let Ok(restored) = client.restore_session().await {
            return Ok(restored);
        }
        tracing::warn!("Stored refresh token failed, falling back to interactive login");
    }

    let username = prompt("Steam account name")?;
    let password = prompt("Steam password")?;

    client
        .login(username, password)
        .await
        .context("interactive login failed")
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}: ");
    io::stdout().flush()?;

    let mut value = String::new();
    io::stdin().read_line(&mut value)?;
    Ok(value.trim().to_string())
}
