# SteamFlow roadmap

## References from legacy OpenSteamClient
- `OpenSteamworks.Client/Login/LoginManager.cs`: credential + steam-guard + token exchange behavior.
- `OpenSteamworks.Client/Apps/Library/LibraryManager.cs`: Steam library parsing references.
- `tools/binaryvdfparser_src/Program.cs`: binary VDF support ideas for `appinfo.vdf`.

## Near-term milestones
1. Expand the current steam-vent login exchange to support QR auth and confirmation-type specific UX.
2. Replace ad-hoc launch VDF parsing with strict `keyvalues-serde` models.
3. Add install/download pipeline skeleton (`content manifest -> depot fetch -> install state`).
4. Add per-game launch profiles (env vars, custom args, compat tool preset).
5. Add settings view for Proton runtime and Steam library path discovery.
6. Add .deb packaging metadata and CI publication pipeline.
