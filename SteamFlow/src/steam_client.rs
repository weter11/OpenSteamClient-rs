use crate::cm_list::get_cm_endpoints;
use crate::config::{load_session, save_session};
use crate::models::{LibraryGame, OwnedGame, SessionState};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use steam_vent::auth::{
    AuthConfirmationHandler, ConsoleAuthConfirmationHandler, DeviceConfirmationHandler,
    FileGuardDataStore,
};
use steam_vent::connection::Connection;
use steam_vent::proto::steammessages_player_steamclient::{
    CPlayer_GetOwnedGames_Request, CPlayer_GetOwnedGames_Response,
};
use steam_vent::{ConnectionTrait, ServerList};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoginState {
    Connected,
    AwaitingCredentialSession,
    AwaitingGuardConfirmation,
    AwaitingPollResult,
    AwaitingAccessTokenLogon,
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchTarget {
    NativeLinux,
    WindowsProton,
}

#[derive(Debug, Clone)]
pub struct LaunchInfo {
    pub app_id: u32,
    pub executable: String,
    pub arguments: String,
    pub target: LaunchTarget,
}

pub struct SteamClient {
    connection: Option<Connection>,
    state: LoginState,
    connected_at: Option<Instant>,
    active_cm: Option<SocketAddr>,
    server_list: Option<ServerList>,
}

impl SteamClient {
    pub fn new() -> Result<Self> {
        Ok(Self {
            connection: None,
            state: LoginState::Connected,
            connected_at: None,
            active_cm: None,
            server_list: None,
        })
    }

    pub async fn connect(&mut self) -> Result<()> {
        let server_list = self.resolve_server_list().await?;
        self.active_cm = Some(server_list.pick());
        self.connected_at = Some(Instant::now());
        self.state = LoginState::Connected;
        Ok(())
    }

    async fn resolve_server_list(&mut self) -> Result<ServerList> {
        if let Some(existing) = &self.server_list {
            return Ok(existing.clone());
        }

        match ServerList::discover().await {
            Ok(list) => {
                self.server_list = Some(list.clone());
                Ok(list)
            }
            Err(_) => {
                let tcp_servers = get_cm_endpoints().await;
                if tcp_servers.is_empty() {
                    bail!("failed to discover Steam CM servers and no fallback endpoints were available")
                }

                // steam-vent requires websocket entries in ServerList::new; they are not used by
                // TCP transport login, but must be present.
                let ws_servers = tcp_servers
                    .iter()
                    .map(|entry| format!("{}:{}", entry.ip(), entry.port()))
                    .collect();

                let list = ServerList::new(tcp_servers, ws_servers)
                    .context("failed constructing fallback server list")?;
                self.server_list = Some(list.clone());
                Ok(list)
            }
        }
    }

    pub fn connected_seconds(&self) -> Option<u64> {
        self.connected_at.map(|v| v.elapsed().as_secs())
    }

    pub fn active_cm(&self) -> Option<SocketAddr> {
        self.active_cm
    }

    pub async fn restore_session(&mut self) -> Result<SessionState> {
        let persisted = load_session().await?;
        let account_name = persisted
            .account_name
            .clone()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow!("no persisted account_name found"))?;
        let refresh_token = persisted
            .refresh_token
            .clone()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| anyhow!("no persisted refresh_token found"))?;

        self.connect().await?;
        self.state = LoginState::AwaitingAccessTokenLogon;

        let server_list = self.resolve_server_list().await?;
        let connection = Connection::access(&server_list, &account_name, &refresh_token)
            .await
            .context("refresh token login failed")?;

        self.connection = Some(connection);
        let session = self
            .session_from_connection(account_name)
            .context("refresh token login succeeded but no token was available for persistence")?;
        save_session(&session).await?;
        self.state = LoginState::Complete;
        Ok(session)
    }

    pub async fn login(&mut self, account_name: String, password: String) -> Result<SessionState> {
        self.connect().await?;

        self.state = LoginState::AwaitingCredentialSession;
        let server_list = self.resolve_server_list().await?;

        // Equivalent to OpenSteamworks LoginManager flow:
        // 1. BeginAuthSessionViaCredentials (RSA password exchange)
        // 2. Optional Steam Guard challenge resolution
        // 3. PollAuthSessionStatus until token generation
        // 4. Logon with the issued refresh token
        let confirmation_handler =
            ConsoleAuthConfirmationHandler::default().or(DeviceConfirmationHandler);

        self.state = LoginState::AwaitingGuardConfirmation;
        self.state = LoginState::AwaitingPollResult;
        self.state = LoginState::AwaitingAccessTokenLogon;

        let connection = Connection::login(
            &server_list,
            &account_name,
            &password,
            FileGuardDataStore::user_cache(),
            confirmation_handler,
        )
        .await
        .context("steam-vent login flow failed")?;

        self.connection = Some(connection);
        let session = self
            .session_from_connection(account_name)
            .context("login succeeded but no token was available for persistence")?;
        save_session(&session).await?;
        self.state = LoginState::Complete;
        Ok(session)
    }

    fn session_from_connection(&self, account_name: String) -> Option<SessionState> {
        let connection = self.connection.as_ref()?;
        let steam_id = u64::from(connection.steam_id());
        Some(SessionState {
            account_name: Some(account_name),
            steam_id: Some(steam_id),
            refresh_token: connection.access_token().map(ToString::to_string),
            client_instance_id: None,
        })
    }

    pub async fn fetch_owned_games(&mut self) -> Result<Vec<OwnedGame>> {
        let connection = self
            .connection
            .as_ref()
            .context("steam connection not initialized")?;

        let request = CPlayer_GetOwnedGames_Request {
            steamid: Some(u64::from(connection.steam_id())),
            include_appinfo: Some(true),
            include_played_free_games: Some(true),
            ..Default::default()
        };

        let response: CPlayer_GetOwnedGames_Response = connection
            .service_method(request)
            .await
            .context("failed calling Player.GetOwnedGames")?;

        let mut owned = Vec::new();
        for game in response.games {
            owned.push(OwnedGame {
                app_id: game.appid() as u32,
                name: if game.name().is_empty() {
                    format!("App {}", game.appid())
                } else {
                    game.name().to_string()
                },
                playtime_forever_minutes: game.playtime_forever() as u32,
            });
        }

        Ok(owned)
    }

    pub async fn refresh_owned_games(&mut self, _session: &SessionState) -> Result<Vec<OwnedGame>> {
        self.fetch_owned_games().await
    }

    pub async fn get_launch_info(&mut self, appid: u32) -> Result<LaunchInfo> {
        let _ = self
            .connection
            .as_ref()
            .context("steam connection not initialized")?;

        bail!(
            "launch metadata fetch via PICS is not yet implemented with steam-vent 0.4.2 for app {appid}"
        )
    }

    pub fn launch_game(
        &self,
        app: &LibraryGame,
        launch_info: &LaunchInfo,
        proton_path: Option<&str>,
    ) -> Result<()> {
        let install_dir = PathBuf::from(
            app.install_path
                .clone()
                .ok_or_else(|| anyhow!("game {} is not installed", app.app_id))?,
        );

        let executable = install_dir.join(&launch_info.executable);
        let args = split_args(&launch_info.arguments);

        match launch_info.target {
            LaunchTarget::NativeLinux => {
                let mut cmd = Command::new(&executable);
                cmd.args(args);

                let bin_dir = executable.parent().unwrap_or_else(|| Path::new("."));
                let existing_ld = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
                let new_ld = if existing_ld.is_empty() {
                    bin_dir.to_string_lossy().to_string()
                } else {
                    format!("{}:{}", bin_dir.to_string_lossy(), existing_ld)
                };
                cmd.env("LD_LIBRARY_PATH", new_ld);

                cmd.spawn().context("failed to spawn native linux game")?;
            }
            LaunchTarget::WindowsProton => {
                let proton = proton_path
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| anyhow!("proton path is required for Windows launch"))?;

                let mut cmd = Command::new(proton);
                cmd.arg("run").arg(&executable).args(args);
                cmd.env("SteamAppId", app.app_id.to_string());
                cmd.spawn().context("failed to spawn proton game")?;
            }
        }

        Ok(())
    }
}

fn parse_launch_info_from_vdf(appid: u32, raw_vdf: &str) -> Result<LaunchInfo> {
    let launch_sections = parse_launch_sections(raw_vdf);
    if launch_sections.is_empty() {
        bail!("no launch entries found for app {appid}")
    }

    let mut chosen = None;
    for section in &launch_sections {
        let oslist = section.get("oslist").cloned().unwrap_or_default();
        if oslist.to_ascii_lowercase().contains("linux") {
            chosen = Some((section, LaunchTarget::NativeLinux));
            break;
        }
    }
    if chosen.is_none() {
        for section in &launch_sections {
            let oslist = section.get("oslist").cloned().unwrap_or_default();
            if oslist.to_ascii_lowercase().contains("windows") {
                chosen = Some((section, LaunchTarget::WindowsProton));
                break;
            }
        }
    }

    let (section, target) =
        chosen.ok_or_else(|| anyhow!("no linux/windows launch option found"))?;

    Ok(LaunchInfo {
        app_id: appid,
        executable: section.get("executable").cloned().unwrap_or_default(),
        arguments: section.get("arguments").cloned().unwrap_or_default(),
        target,
    })
}

fn parse_launch_sections(raw: &str) -> Vec<HashMap<String, String>> {
    let lines: Vec<&str> = raw.lines().collect();
    let mut in_launch = false;
    let mut launch_depth = 0usize;
    let mut sections = Vec::new();
    let mut current = HashMap::<String, String>::new();
    let mut in_option_block = false;

    for line in lines {
        let trimmed = line.trim();

        if !in_launch && trimmed.contains("\"launch\"") {
            in_launch = true;
            continue;
        }

        if in_launch {
            if trimmed == "{" {
                launch_depth += 1;
                continue;
            }

            if trimmed == "}" {
                if in_option_block && !current.is_empty() {
                    sections.push(current.clone());
                    current.clear();
                    in_option_block = false;
                }

                if launch_depth == 0 {
                    in_launch = false;
                    continue;
                }

                launch_depth -= 1;
                if launch_depth == 0 {
                    in_launch = false;
                }
                continue;
            }

            let tokens: Vec<&str> = trimmed.split('"').collect();
            if tokens.len() >= 4 {
                let key = tokens[1];
                let value = tokens[3];

                if key.chars().all(|c| c.is_ascii_digit()) {
                    if in_option_block && !current.is_empty() {
                        sections.push(current.clone());
                        current.clear();
                    }
                    in_option_block = true;
                } else if in_option_block {
                    current.insert(key.to_string(), value.to_string());
                }
            }
        }
    }

    if !current.is_empty() {
        sections.push(current);
    }

    sections
}

fn split_args(args: &str) -> Vec<String> {
    args.split_whitespace().map(ToString::to_string).collect()
}
