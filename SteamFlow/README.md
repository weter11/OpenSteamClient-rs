# SteamFlow

Rust prototype of a Steam launcher that uses `steam-vent` for protocol/auth transport and `egui` for desktop UI.

## Stack
- `steam-vent` (`0.4.2`) for Steam protocol and login exchanges.
- `steam-vent-proto` (`=0.5.2`) for protobuf request/response types.
- `egui` / `eframe` for desktop GUI.
- `tokio` for async tasks and background downloads.
- `keyvalues-serde` for VDF parsing.

## Current behavior

### Authentication flow (steam-vent 0.4.2)
- Connects to CM endpoints resolved from Steam directory + fallback list.
- Performs credential login with optional Steam Guard 2FA challenge.
- Extracts a refresh token from the successful login response.
- Exchanges that refresh token through a second logon request.
- Persists session state in `~/.config/SteamFlow/session.json`.
- Reuses persisted refresh token on subsequent launches.

### Library
- `fetch_owned_games()` via `Player.GetOwnedGames`.
- Local install scan from `steamapps/libraryfolders.vdf` and `appmanifest_*.acf`.
- Unified `GameLibrary` with per-game install status.

### GUI
- Sidebar game list.
- "Show Installed Only" filter.
- Selected-game details with cached cover art.
- Launch actions:
  - installed -> green `PLAY`
  - not installed -> blue `INSTALL`

### Launch flow
- Product metadata lookup through PICS.
- Linux-first launch target selection, then Windows fallback (Proton path required).

## Run
```bash
cargo run --manifest-path SteamFlow/Cargo.toml
```
