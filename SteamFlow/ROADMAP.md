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
<<<<<<< codex/delete-dotnet.yaml-and-add-rust-workflow-gwxppv
1. Keep credential + refresh-token auth as baseline; QR helper can be added later when steam-vent exposes a stable high-level helper.
2. Improve Steam Guard UX with confirmation-type specific UI hints (email/device/approval) and validation messaging.
3. Expand robust token/session expiry handling and automatic re-auth fallback paths for all networked actions.
4. Integrate the implemented 4-phase download pipeline (`manifest id -> security -> manifest -> chunks`) with real filesystem deployment and progress reporting.
5. Add per-game launch profiles (env vars, custom args, compat tool preset).
6. Add settings view for Proton runtime and Steam library path discovery.
7. Extend CI to publish signed .deb artifacts from tags.
=======
1. ✅ SteamFlow uses steam-vent 0.4.2 full auth pipeline, including persisted sessions.
2. ✅ Improved Steam Guard UX with confirmation-type specific hints.
3. ✅ Integrated 4-phase download pipeline logic (`manifest id -> security -> manifest -> chunks`).
4. Improve download UI with real-time progress reporting and better error handling.
5. Integrate PICS metadata fetch into the main `SteamClient` launch flow.
6. Add per-game launch profiles (env vars, custom args, compat tool preset).
7. Add settings view for Proton runtime and Steam library path discovery.
8. Extend CI to publish signed .deb artifacts from tags.
>>>>>>> c#-remake
