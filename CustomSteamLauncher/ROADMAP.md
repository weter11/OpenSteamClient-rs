# Reimplementation roadmap notes

## Reference files from legacy OpenSteamClient
- `tools/binaryvdfparser_src/Program.cs`: binary VDF parsing approach for future `appinfo.vdf` support.
- `OpenSteamworks.Client/Apps/Library/LibraryManager.cs`: source logic used for reading Steam library folders.
- `tools/protobuftester_src/Program.cs`: protobuf request construction examples.

## Next technical milestones
1. Replace current session scaffold with complete steam-vent `=0.4.2` login/refresh token exchange flow.
2. Implement `GetOwnedGames` through steam-vent Player API wrappers.
3. Replace lightweight text parsing with `keyvalues-serde` model parsing.
4. Add launch presets and per-game environment profiles.
5. Add image download/cache and egui texture loading from Steam CDN.
