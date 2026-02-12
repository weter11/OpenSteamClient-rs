use anyhow::{anyhow, bail, Context, Result};
use flate2::read::GzDecoder;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use steam_vent::connection::Connection;
use steam_vent::proto::content_manifest::ContentManifestPayload;
use steam_vent::proto::protobuf::Message;
use steam_vent::proto::steammessages_clientserver_2::{
    CMsgClientGetDepotDecryptionKey, CMsgClientGetDepotDecryptionKeyResponse,
};
use steam_vent::proto::steammessages_clientserver_appinfo::{
    cmsg_client_picsproduct_info_request, CMsgClientPICSProductInfoRequest,
    CMsgClientPICSProductInfoResponse,
};
use steam_vent::proto::steammessages_contentsystem_steamclient::{
    CContentServerDirectory_GetCDNAuthToken_Request,
    CContentServerDirectory_GetCDNAuthToken_Response,
    CContentServerDirectory_GetServersForSteamPipe_Request,
    CContentServerDirectory_GetServersForSteamPipe_Response,
};
use steam_vent::ConnectionTrait;
use xz2::read::XzDecoder;

pub struct ManifestSelection {
    pub app_id: u32,
    pub depot_id: u32,
    pub manifest_id: u64,
    pub appinfo_vdf: String,
}

pub struct SecurityInfo {
    pub depot_id: u32,
    pub depot_key: Vec<u8>,
    pub cdn_host: String,
    pub cdn_auth_token: String,
}

#[derive(Debug, Clone, Copy)]
pub enum DepotPlatform {
    Linux,
    Windows,
}

#[derive(Debug, Clone)]
pub struct DepotDownloadPlan {
    pub app_id: u32,
    pub depot_id: u32,
    pub manifest_id: u64,
    pub platform: DepotPlatform,
    pub language: String,
}

#[derive(Debug, serde::Deserialize)]
struct AppInfoRoot {
    #[serde(default)]
    appinfo: Option<AppInfoNode>,
    #[serde(default)]
    depots: HashMap<String, DepotNode>,
}

#[derive(Debug, serde::Deserialize)]
struct AppInfoNode {
    #[serde(default)]
    depots: HashMap<String, DepotNode>,
}

#[derive(Debug, serde::Deserialize)]
struct DepotNode {
    #[serde(default)]
    config: Option<DepotConfig>,
    #[serde(default)]
    manifests: Option<DepotManifests>,
    #[serde(flatten)]
    _other: HashMap<String, serde_json::Value>,
}

#[derive(Debug, serde::Deserialize)]
struct DepotConfig {
    #[serde(default)]
    oslist: Option<String>,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
struct DepotManifests {
    #[serde(default)]
    public: Option<String>,
}

pub async fn phase1_get_manifest_id(
    connection: &Connection,
    app_id: u32,
    platform: DepotPlatform,
    language: &str,
) -> Result<ManifestSelection> {
    let mut request = CMsgClientPICSProductInfoRequest::new();
    request
        .apps
        .push(cmsg_client_picsproduct_info_request::AppInfo {
            appid: Some(app_id),
            ..Default::default()
        });

    let response: CMsgClientPICSProductInfoResponse = connection
        .job(request)
        .await
        .context("failed requesting appinfo product info")?;

    let app = response
        .apps
        .iter()
        .find(|entry| entry.appid() == app_id)
        .ok_or_else(|| anyhow!("missing app info payload for app {app_id}"))?;

    let appinfo_vdf = String::from_utf8_lossy(app.buffer()).to_string();
    if appinfo_vdf.trim().is_empty() {
        bail!("appinfo buffer was empty for app {app_id}")
    }

    let parsed: AppInfoRoot =
        keyvalues_serde::from_str(&appinfo_vdf).context("failed parsing appinfo VDF")?;
    let depots = parsed
        .appinfo
        .map(|node| node.depots)
        .unwrap_or(parsed.depots);
    if depots.is_empty() {
        bail!("missing appinfo/depots root for app {app_id}")
    }

    let platform_str = match platform {
        DepotPlatform::Linux => "linux",
        DepotPlatform::Windows => "windows",
    };

    for (depot_id, depot) in depots {
        if !depot_id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }

        let Some(manifests) = depot.manifests else {
            continue;
        };
        let Some(gid_text) = manifests.public else {
            continue;
        };

        let platform_ok = depot
            .config
            .as_ref()
            .and_then(|cfg| cfg.oslist.as_deref())
            .map(|os| os.to_ascii_lowercase().contains(platform_str))
            .unwrap_or(true);

        let language_ok = depot
            .config
            .as_ref()
            .and_then(|cfg| cfg.language.as_deref())
            .map(|lang| lang.eq_ignore_ascii_case(language))
            .unwrap_or(true);

        if platform_ok && language_ok {
            return Ok(ManifestSelection {
                app_id,
                depot_id: depot_id.parse::<u32>()?,
                manifest_id: gid_text.parse::<u64>()?,
                appinfo_vdf,
            });
        }
    }

    bail!("failed to locate matching depot/manifest for app {app_id}")
}

pub async fn phase2_get_security_info(
    connection: &Connection,
    app_id: u32,
    depot_id: u32,
) -> Result<SecurityInfo> {
    let depot_request = CMsgClientGetDepotDecryptionKey {
        app_id: Some(app_id),
        depot_id: Some(depot_id),
        ..Default::default()
    };

    let depot_response: CMsgClientGetDepotDecryptionKeyResponse = connection
        .job(depot_request)
        .await
        .context("failed requesting depot decryption key")?;

    let depot_key = depot_response.depot_encryption_key().to_vec();
    if depot_key.is_empty() {
        bail!("Steam returned empty depot decryption key")
    }

    let servers_response: CContentServerDirectory_GetServersForSteamPipe_Response = connection
        .service_method(CContentServerDirectory_GetServersForSteamPipe_Request {
            cell_id: Some(connection.cell_id()),
            max_servers: Some(20),
            ..Default::default()
        })
        .await
        .context("failed requesting SteamPipe CDN server list")?;

    let server = servers_response
        .servers
        .first()
        .ok_or_else(|| anyhow!("Steam did not return any CDN server"))?;
    let cdn_host = server.host().to_string();

    let token_response: CContentServerDirectory_GetCDNAuthToken_Response = connection
        .service_method(CContentServerDirectory_GetCDNAuthToken_Request {
            app_id: Some(app_id),
            depot_id: Some(depot_id),
            host_name: Some(cdn_host.clone()),
            ..Default::default()
        })
        .await
        .context("failed requesting CDN auth token")?;

    Ok(SecurityInfo {
        depot_id,
        depot_key,
        cdn_host,
        cdn_auth_token: token_response.token().to_string(),
    })
}

pub async fn phase3_download_manifest(
    selection: &ManifestSelection,
    security: &SecurityInfo,
) -> Result<ContentManifestPayload> {
    let url = format!(
        "https://{}/depot/{}/manifest/{}/5",
        security.cdn_host, selection.depot_id, selection.manifest_id
    );

    let mut request = reqwest::Client::new().get(&url);
    if !security.cdn_auth_token.is_empty() {
        request = request.header("x-steam-auth", &security.cdn_auth_token);
    }

    let response = request
        .send()
        .await
        .with_context(|| format!("failed to download manifest from {url}"))?;
    if !response.status().is_success() {
        bail!("manifest download failed with status {}", response.status())
    }

    let body = response.bytes().await?.to_vec();
    decode_manifest_payload(&body)
}

pub fn phase4_download_chunks(
    manifest: &ContentManifestPayload,
    security: &SecurityInfo,
    install_root: &Path,
) -> Result<()> {
    fs::create_dir_all(install_root)
        .with_context(|| format!("failed creating install root {}", install_root.display()))?;

    let client = reqwest::blocking::Client::new();

    for file in &manifest.mappings {
        let filename = file.filename();
        if filename.is_empty() {
            continue;
        }

        let path = install_root.join(filename);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut output = File::options()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("failed to create {}", path.display()))?;

        for chunk in &file.chunks {
            let chunk_id = hex::encode(chunk.sha());
            let url = format!(
                "https://{}/depot/{}/chunk/{}",
                security.cdn_host, security.depot_id, chunk_id
            );

            let mut request = client.get(&url);
            if !security.cdn_auth_token.is_empty() {
                request = request.header("x-steam-auth", &security.cdn_auth_token);
            }

            let response = request
                .send()
                .with_context(|| format!("failed downloading chunk {}", chunk_id))?;
            if !response.status().is_success() {
                bail!("chunk {} download failed ({})", chunk_id, response.status())
            }

            let encrypted = response.bytes()?.to_vec();
            let decrypted = decrypt_chunk_best_effort(&encrypted, &security.depot_key);
            let decompressed = decompress_chunk_best_effort(&decrypted)?;

            output.seek(SeekFrom::Start(chunk.offset()))?;
            output.write_all(&decompressed)?;
        }
    }

    Ok(())
}

pub fn execute_four_step_download(
    connection: &Connection,
    plan: &DepotDownloadPlan,
    install_root: &Path,
) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let selection = runtime.block_on(phase1_get_manifest_id(
        connection,
        plan.app_id,
        plan.platform,
        &plan.language,
    ))?;

    let security = runtime.block_on(phase2_get_security_info(
        connection,
        plan.app_id,
        selection.depot_id,
    ))?;

    let manifest = runtime.block_on(phase3_download_manifest(&selection, &security))?;
    phase4_download_chunks(&manifest, &security, install_root)?;
    Ok(())
}

fn decode_manifest_payload(bytes: &[u8]) -> Result<ContentManifestPayload> {
    if let Ok(payload) = ContentManifestPayload::parse_from_bytes(bytes) {
        return Ok(payload);
    }

    let mut gzip = Vec::new();
    if GzDecoder::new(Cursor::new(bytes))
        .read_to_end(&mut gzip)
        .is_ok()
    {
        if let Ok(payload) = ContentManifestPayload::parse_from_bytes(&gzip) {
            return Ok(payload);
        }
    }

    let mut xz = Vec::new();
    if XzDecoder::new(Cursor::new(bytes))
        .read_to_end(&mut xz)
        .is_ok()
    {
        if let Ok(payload) = ContentManifestPayload::parse_from_bytes(&xz) {
            return Ok(payload);
        }
    }

    bail!("failed decoding manifest payload (raw/gzip/xz)")
}

fn decrypt_chunk_best_effort(encrypted: &[u8], _depot_key: &[u8]) -> Vec<u8> {
    // Placeholder: real depot chunk decryption (AES-ECB/CBC with Steam depot metadata)
    // requires additional crypto framing rules that vary by depot/chunk format.
    encrypted.to_vec()
}

fn decompress_chunk_best_effort(data: &[u8]) -> Result<Vec<u8>> {
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_manifest_gid_from_vdf() {
        let vdf = r#""appinfo"
{
  "appid" "10"
  "depots"
  {
    "12345"
    {
      "config"
      {
        "oslist" "linux"
        "language" "english"
      }
      "manifests"
      {
        "public" "892913123"
      }
    }
  }
}"#;

        let parsed: AppInfoRoot = keyvalues_serde::from_str(vdf).expect("parse appinfo");
        let depots = parsed
            .appinfo
            .map(|node| node.depots)
            .unwrap_or(parsed.depots);
        let depot = depots.get("12345").expect("depot");
        let gid = depot
            .manifests
            .as_ref()
            .and_then(|m| m.public.as_ref())
            .expect("gid");
        assert_eq!(gid, "892913123");
    }
}
