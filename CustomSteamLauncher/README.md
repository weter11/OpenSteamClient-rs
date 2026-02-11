# CustomSteamLauncher

Rust prototype of a custom Steam launcher that uses Steam network features while managing local installs and execution flow manually.

## Stack
- `steam-vent` (`0.4.2`) for Steam protocol/auth transport.
- `steam-vent-proto` (`=0.5.2`) for protobuf request/response types.
- `egui` / `eframe` for desktop GUI.
- `tokio` for async tasks and background downloads.
- `keyvalues-serde` for VDF parsing.

## Implemented phases

### Phase 1: Login
- `SteamClient` with CM discovery (Steam Directory API + hardcoded fallback list).
- Reactive login state machine for user/pass and optional 2FA.
- Session persistence in `~/.config/CustomSteamLauncher/session.json`.

### Phase 2: Library Manager
- `fetch_owned_games()` using `CPlayer_GetOwnedGames_Request` / `Response`.
- Local install scan from `steamapps/libraryfolders.vdf` and `appmanifest_*.acf`.
- Unified `GameLibrary` with per-game `is_installed` status.

### Phase 3: GUI
- `SteamLauncher` implements `eframe::App` with:
  - left sidebar game list,
  - "Show Installed Only" filter,
  - selected-game detail panel.
- Async cover loading with `tokio::spawn` and local cache:
  - `./config/CustomSteamLauncher/images`
  - `https://steamcdn-a.akamaihd.net/steam/apps/{appid}/library_600x900.jpg`
- Button behavior:
  - installed -> green `PLAY`
  - not installed -> blue `INSTALL`
- Main initializes `SteamClient` and prefetches library before UI starts.

### Launch flow additions
- `SteamClient::get_launch_info(appid)` fetches PICS product info and parses launch entries (`config -> launch`) choosing linux first, windows second (for Proton).
- `SteamClient::launch_game()` supports:
  - native Linux game launch with `LD_LIBRARY_PATH` including executable folder,
  - Proton launch via `{proton_path} run {install_dir/exe} {args}` with `SteamAppId`.

## Run
```bash
cargo run --manifest-path CustomSteamLauncher/Cargo.toml
```
