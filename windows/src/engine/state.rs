//! UI-facing cached peer state and small persisted settings files.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::util::{
    is_lower_hex_32, is_lower_hex_64, now_ms, read_json_file, validate_basename, write_json_file,
};

const PEERS_FILE: &str = "peers.json";
pub const MAX_FILES_PER_PEER: usize = 512;
const SETTINGS_FILE: &str = "settings.json";
pub const ONLINE_WINDOW: Duration = Duration::from_secs(15);

// Tailscale assigns IPv4 addresses from 100.64.0.0/10. An address is only
// a connection hint; the peer must still authenticate as the chosen member.
pub fn parse_private_ip(value: &str) -> Option<Ipv4Addr> {
    let ip: Ipv4Addr = value.parse().ok()?;
    let [a, b, _, _] = ip.octets();
    (a == 100 && (64..=127).contains(&b)).then_some(ip)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

impl FileEntry {
    pub fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let id = object.get("id")?.as_str()?.to_string();
        let name = object.get("name")?.as_str()?.to_string();
        let size = object.get("size")?.as_u64()?;
        let sha256 = object.get("sha256")?.as_str()?.to_string();
        if !is_lower_hex_32(&id) || !is_lower_hex_64(&sha256) {
            return None;
        }
        if validate_basename(&name).is_err() {
            return None;
        }
        Some(Self {
            id,
            name,
            size,
            sha256,
        })
    }

    pub fn to_value(&self) -> Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "size": self.size,
            "sha256": self.sha256,
        })
    }

    pub fn validate(&self) -> Result<()> {
        if !is_lower_hex_32(&self.id) {
            bail!("文件 ID 无效");
        }
        if !is_lower_hex_64(&self.sha256) {
            bail!("文件哈希无效");
        }
        validate_basename(&self.name)
    }
}

#[derive(Debug, Clone)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub platform: Option<String>,
    pub files: Vec<FileEntry>,
    pub addr: Option<SocketAddr>,
    pub private_ip: Option<Ipv4Addr>,
    pub online: bool,
    pub last_auth: Option<Instant>,
    pub last_auth_ms: u64,
    pub last_hint: Option<Instant>,
    pub last_hint_ms: u64,
    pub last_sync_attempt: Option<Instant>,
    pub forbidden: bool,
}

impl PeerInfo {
    pub fn new(id: String) -> Self {
        let name = format!("设备 {}", &id[..id.len().min(8)]);
        Self {
            id,
            name,
            platform: None,
            files: Vec::new(),
            addr: None,
            private_ip: None,
            online: false,
            last_auth: None,
            last_auth_ms: 0,
            last_hint: None,
            last_hint_ms: 0,
            last_sync_attempt: None,
            forbidden: false,
        }
    }

    pub fn mark_authenticated(&mut self) {
        self.online = true;
        self.last_auth = Some(Instant::now());
        self.last_auth_ms = now_ms();
        self.forbidden = false;
    }

    pub fn refresh_online(&mut self) -> bool {
        if self
            .last_auth
            .is_some_and(|last| last.elapsed() > ONLINE_WINDOW)
        {
            self.online = false;
        }
        self.online
    }

    pub fn update_files(&mut self, files: Vec<FileEntry>) -> bool {
        if self.files == files {
            false
        } else {
            self.files = files;
            true
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPeer {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    platform: Option<String>,
    #[serde(default)]
    files: Vec<FileEntry>,
    #[serde(default)]
    addr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    private_ip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PeerCacheFile {
    version: u32,
    peers: Vec<StoredPeer>,
}

pub fn load_peer_cache(data_dir: &Path) -> Result<BTreeMap<String, PeerInfo>> {
    let Some(stored) = read_json_file::<PeerCacheFile>(&data_dir.join(PEERS_FILE))? else {
        return Ok(BTreeMap::new());
    };
    if stored.version != 1 {
        bail!("设备缓存版本不受支持");
    }
    let mut peers = BTreeMap::new();
    for stored in stored.peers {
        if !is_lower_hex_64(&stored.id) {
            continue;
        }
        let mut peer = PeerInfo::new(stored.id.clone());
        if !stored.name.trim().is_empty() {
            peer.name = super::util::sanitize_name(&stored.name);
        }
        peer.platform = stored
            .platform
            .filter(|value| value == "windows" || value == "android");
        peer.files = stored
            .files
            .into_iter()
            .filter(|file| file.validate().is_ok())
            .collect();
        peer.addr = stored.addr.and_then(|value| value.parse().ok());
        peer.private_ip = stored.private_ip.as_deref().and_then(parse_private_ip);
        peers.insert(stored.id, peer);
    }
    Ok(peers)
}

pub fn save_peer_cache(data_dir: &Path, peers: &BTreeMap<String, PeerInfo>) -> Result<()> {
    let stored = PeerCacheFile {
        version: 1,
        peers: peers
            .values()
            .map(|peer| StoredPeer {
                id: peer.id.clone(),
                name: peer.name.clone(),
                platform: peer.platform.clone(),
                files: peer.files.clone(),
                addr: peer.addr.map(|address| address.to_string()),
                private_ip: peer.private_ip.map(|ip| ip.to_string()),
            })
            .collect(),
    };
    write_json_file(&data_dir.join(PEERS_FILE), &stored)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SettingsFile {
    version: u32,
    receive_dir: String,
}

pub fn load_receive_dir(data_dir: &Path, default: PathBuf) -> Result<PathBuf> {
    let Some(stored) = read_json_file::<SettingsFile>(&data_dir.join(SETTINGS_FILE))? else {
        return Ok(default);
    };
    if stored.version != 1 {
        bail!("设置文件版本不受支持");
    }
    let path = PathBuf::from(stored.receive_dir);
    Ok(if path.is_absolute() {
        path
    } else {
        data_dir.join(path)
    })
}

pub fn save_receive_dir(data_dir: &Path, receive_dir: &Path) -> Result<()> {
    let stored = SettingsFile {
        version: 1,
        receive_dir: receive_dir.to_string_lossy().into_owned(),
    };
    write_json_file(&data_dir.join(SETTINGS_FILE), &stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_entry_rejects_unsafe_values() {
        assert!(
            FileEntry::parse(&serde_json::json!({
                "id": "a".repeat(32),
                "name": "../x",
                "size": 1,
                "sha256": "b".repeat(64)
            }))
            .is_none()
        );
        assert!(
            FileEntry::parse(&serde_json::json!({
                "id": "a".repeat(32),
                "name": "x.txt",
                "size": 1,
                "sha256": "b".repeat(64)
            }))
            .is_some()
        );
    }

    #[test]
    fn online_expires() {
        let id = "a".repeat(64);
        let mut peer = PeerInfo::new(id);
        peer.mark_authenticated();
        assert!(peer.refresh_online());
        peer.last_auth = Some(Instant::now() - ONLINE_WINDOW - Duration::from_secs(1));
        assert!(!peer.refresh_online());
    }
}
