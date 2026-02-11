use crate::cm_list::get_cm_endpoints;
use crate::config::{load_session, save_session};
use crate::models::{LibraryGame, OwnedGame, SessionState};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use steam_vent_proto::steammessages_clientserver_login::{
    CSourceUser_Logon_Request, CSourceUser_Logon_Response,
};
use steam_vent_proto::steammessages_player::{
    CPlayer_GetOwnedGames_Request, CPlayer_GetOwnedGames_Response,
};

const ERESULT_OK: i32 = 1;
const ERESULT_INVALID_PASSWORD: i32 = 5;
const ERESULT_INVALID_TOKEN: i32 = 63;
const ERESULT_NEED_2FA: i32 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoginState {
    Connected,
    AwaitingPrimaryResponse,
    AwaitingTwoFactorResponse,
    AwaitingRefreshTokenResponse,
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
    connection: Option<steam_vent::connection::Connection>,
    state: LoginState,
    connected_at: Option<Instant>,
    prefer_password_hash: bool,
    active_cm: Option<SocketAddr>,
}

impl SteamClient {
    pub fn new() -> Result<Self> {
        Ok(Self {
            connection: None,
            state: LoginState::Connected,
            connected_at: None,
            prefer_password_hash: std::env::var("CSL_HASH_PASSWORD").ok().as_deref() == Some("1"),
            active_cm: None,
        })
    }

    pub async fn connect(&mut self) -> Result<()> {
        let mut last_error = None;

        for endpoint in get_cm_endpoints().await {
            match steam_vent::connection::Connection::connect(endpoint).await {
                Ok(connection) => {
                    self.connection = Some(connection);
                    self.state = LoginState::Connected;
                    self.connected_at = Some(Instant::now());
                    self.active_cm = Some(endpoint);
                    return Ok(());
                }
                Err(err) => {
                    last_error = Some(err);
                }
            }
        }

        Err(last_error
            .map(anyhow::Error::from)
            .unwrap_or_else(|| anyhow!("failed to connect to any CM endpoint")))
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
        self.exchange_refresh_token(account_name, refresh_token)
            .await
    }

    pub async fn login(&mut self, account_name: String, password: String) -> Result<SessionState> {
        if self.connection.is_none() {
            self.connect().await?;
        }

        let encrypted_password = prepare_password(&password, self.prefer_password_hash);
        let mut request = CSourceUser_Logon_Request {
            account_name: account_name.clone(),
            password: encrypted_password,
            ..Default::default()
        };

        self.state = LoginState::AwaitingPrimaryResponse;
        let mut response = self.send_logon_request(&request).await?;

        loop {
            match response.eresult {
                ERESULT_OK => {
                    let refresh_token = response.refresh_token.clone().trim().to_string();

                    if refresh_token.is_empty() {
                        bail!("Steam logon did not return a refresh token")
                    }

                    return self
                        .exchange_refresh_token(account_name.clone(), refresh_token)
                        .await;
                }
                ERESULT_NEED_2FA => {
                    self.state = LoginState::AwaitingTwoFactorResponse;
                    let code = prompt_two_factor_code()?;
                    request.two_factor_code = code;
                    response = self.send_logon_request(&request).await?;
                }
                ERESULT_INVALID_PASSWORD => {
                    bail!("invalid password")
                }
                other => {
                    bail!("logon failed with EResult={other}")
                }
            }
        }
    }

    async fn exchange_refresh_token(
        &mut self,
        account_name: String,
        refresh_token: String,
    ) -> Result<SessionState> {
        self.state = LoginState::AwaitingRefreshTokenResponse;

        let request = CSourceUser_Logon_Request {
            account_name: account_name.clone(),
            refresh_token,
            ..Default::default()
        };

        let response = self.send_logon_request(&request).await?;
        match response.eresult {
            ERESULT_OK => {
                let session = build_session(account_name, response);
                save_session(&session).await?;
                self.state = LoginState::Complete;
                Ok(session)
            }
            ERESULT_INVALID_TOKEN => bail!("stored refresh token is no longer valid"),
            other => bail!("refresh token logon failed with EResult={other}"),
        }
    }

    pub async fn fetch_owned_games(&mut self) -> Result<Vec<OwnedGame>> {
        let connection = self
            .connection
            .as_mut()
            .context("steam connection not initialized")?;

        let request = CPlayer_GetOwnedGames_Request {
            include_appinfo: Some(true),
            include_played_free_games: Some(true),
            ..Default::default()
        };

        let response: CPlayer_GetOwnedGames_Response = connection
            .send_service_request("Player", "GetOwnedGames", request)
            .await
            .context("failed calling Player.GetOwnedGames")?;

        let mut owned = Vec::new();
        for game in response.games {
            owned.push(OwnedGame {
                app_id: game.appid,
                name: if game.name.is_empty() {
                    format!("App {}", game.appid)
                } else {
                    game.name
                },
                playtime_forever_minutes: game.playtime_forever as u32,
            });
        }

        Ok(owned)
    }

    pub async fn refresh_owned_games(&mut self, _session: &SessionState) -> Result<Vec<OwnedGame>> {
        self.fetch_owned_games().await
    }

    pub async fn get_launch_info(&mut self, appid: u32) -> Result<LaunchInfo> {
        let connection = self
            .connection
            .as_mut()
            .context("steam connection not initialized")?;

        let product_info = connection
            .get_product_info(vec![appid])
            .await
            .context("failed fetching PICS product info")?;

        let raw_vdf = product_info
            .apps
            .get(&appid)
            .map(|entry| entry.vdf.clone())
            .ok_or_else(|| anyhow!("missing product info for app {appid}"))?;

        parse_launch_info_from_vdf(appid, &raw_vdf)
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

    async fn send_logon_request(
        &mut self,
        request: &CSourceUser_Logon_Request,
    ) -> Result<CSourceUser_Logon_Response> {
        let connection = self
            .connection
            .as_mut()
            .context("steam connection not initialized")?;

        connection
            .send_protobuf_message::<CSourceUser_Logon_Request, CSourceUser_Logon_Response>(
                request.clone(),
            )
            .await
            .context("failed to exchange CSourceUser_Logon messages")
    }
}

fn build_session(account_name: String, response: CSourceUser_Logon_Response) -> SessionState {
    SessionState {
        account_name: Some(account_name),
        steam_id: if response.steamid == 0 {
            None
        } else {
            Some(response.steamid)
        },
        refresh_token: if response.refresh_token.is_empty() {
            None
        } else {
            Some(response.refresh_token)
        },
        client_instance_id: if response.client_instance_id == 0 {
            None
        } else {
            Some(response.client_instance_id)
        },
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

fn prompt_two_factor_code() -> Result<String> {
    print!("Enter Steam Guard 2FA code: ");
    io::stdout().flush()?;

    let mut code = String::new();
    io::stdin().read_line(&mut code)?;
    let code = code.trim().to_string();
    if code.is_empty() {
        bail!("empty 2FA code")
    }
    Ok(code)
}

fn prepare_password(password: &str, prefer_hash: bool) -> String {
    if !prefer_hash {
        return password.to_string();
    }

    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(password.as_bytes());
    hex::encode(hasher.finalize())
}
