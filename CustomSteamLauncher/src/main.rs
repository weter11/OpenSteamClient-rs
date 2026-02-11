use anyhow::Result;
use custom_steam_launcher::config::load_session;
use custom_steam_launcher::library::{build_game_library, scan_installed_app_paths};
use custom_steam_launcher::steam_client::SteamClient;
use custom_steam_launcher::ui::SteamLauncher;
use tokio::runtime::Runtime;

fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    let mut runtime = Runtime::new()?;
    let session = runtime.block_on(load_session())?;

    let mut client = SteamClient::new()?;
    let _ = if session.refresh_token.is_some() {
        runtime.block_on(client.restore_session())
    } else {
        runtime.block_on(client.connect()).map(|_| session.clone())
    };

    let owned = runtime
        .block_on(client.fetch_owned_games())
        .unwrap_or_default();
    let installed = runtime
        .block_on(scan_installed_app_paths())
        .unwrap_or_default();
    let library = build_game_library(owned, installed);

    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "Custom Steam Launcher",
        options,
        Box::new(move |_cc| Ok(Box::new(SteamLauncher::new(runtime, client, library.games)))),
    )?;

    Ok(())
}
