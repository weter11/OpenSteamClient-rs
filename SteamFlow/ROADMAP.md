# SteamFlow roadmap

## References from legacy OpenSteamClient
- `OpenSteamworks.Client/Login/LoginManager.cs`: credential + steam-guard + token exchange behavior.
- `OpenSteamworks.Client/Login/LoginPoll.cs`: polling semantics for auth session state and token generation.
- `OpenSteamworks.Client/Apps/Library/LibraryManager.cs`: Steam library parsing references.
- `tools/binaryvdfparser_src/Program.cs`: binary VDF support ideas for `appinfo.vdf`.

## Current auth baseline
- ✅ SteamFlow uses steam-vent 0.4.2 full auth pipeline (`Connection::login` / `Connection::access`), including:
  - RSA credential exchange and auth-session creation.
  - Steam Guard challenge handling.
  - PollAuthSessionStatus token retrieval.
  - Refresh-token-based client logon and persisted session restore.

## Next milestones
1. Add explicit QR-code auth option (`BeginAuthSessionViaQR`) alongside credential flow.
2. Surface available confirmation methods in the UI before prompting for guard input.
3. Add robust token/session expiry handling and automatic re-auth fallback in UI state.
4. Replace ad-hoc launch VDF parsing with strict `keyvalues-serde` models.
5. Add install/download pipeline skeleton (`content manifest -> depot fetch -> install state`).
6. Add per-game launch profiles (env vars, custom args, compat tool preset).
7. Add settings view for Proton runtime and Steam library path discovery.
8. Extend CI to publish signed .deb artifacts from tags.
