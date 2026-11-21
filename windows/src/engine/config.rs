//! Development/test overrides and the default network ports.
//!
//! Only `LANFILE_TESTING` deliberately suppresses LAN broadcast; the test
//! harness can still connect over 127.0.0.1 with explicit ports.

use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::util::read_json_file;

pub const DEFAULT_TCP_PORT: u16 = 45167;
pub const DEFAULT_DISCOVERY_PORT: u16 = 45166;

#[derive(Debug, Clone, Deserialize)]
struct EngineFileConfig {
    #[serde(default)]
    tcp_port: Option<u16>,
    #[serde(default)]
    discovery_port: Option<u16>,
    #[serde(default)]
    discovery: Option<bool>,
    #[serde(default)]
    invite_host: Option<String>,
    #[serde(default)]
    receive_dir: Option<String>,
    #[serde(default)]
    peer_hints: Vec<PeerHint>,
}

#[derive(Debug, Clone, Deserialize)]
struct PeerHint {
    id: String,
    host: String,
    port: u16,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub tcp_port: u16,
    pub discovery_port: u16,
    pub discovery_enabled: bool,
    pub invite_host: Option<String>,
    pub peer_hints: Vec<(String, SocketAddr)>,
    pub receive_dir_override: Option<PathBuf>,
}

impl EngineConfig {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let file: EngineFileConfig =
            read_json_file(&data_dir.join("engine.json"))?.unwrap_or(EngineFileConfig {
                tcp_port: None,
                discovery_port: None,
                discovery: None,
                invite_host: None,
                receive_dir: None,
                peer_hints: Vec::new(),
            });
        let testing = std::env::var("LANFILE_TESTING")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let tcp_port = env_port("LANFILE_PORT")?
            .or(file.tcp_port)
            .unwrap_or(DEFAULT_TCP_PORT);
        let discovery_port = env_port("LANFILE_DISCOVERY_PORT")?
            .or(file.discovery_port)
            .unwrap_or(DEFAULT_DISCOVERY_PORT);
        let discovery_enabled = !testing && file.discovery.unwrap_or(true);
        let mut invite_host = std::env::var("LANFILE_HOST").ok().or(file.invite_host);
        if testing && invite_host.is_none() {
            invite_host = Some("127.0.0.1".to_string());
        }
        let mut peer_hints = Vec::new();
        for hint in file.peer_hints {
            if !super::util::is_lower_hex_64(&hint.id) {
                bail!("engine.json 中的 peer hint ID 无效");
            }
            let address = resolve_ipv4(&hint.host, hint.port)
                .with_context(|| format!("无法解析 peer hint {}", hint.host))?;
            peer_hints.push((hint.id, address));
        }
        Ok(Self {
            tcp_port,
            discovery_port,
            discovery_enabled,
            invite_host,
            peer_hints,
            receive_dir_override: file.receive_dir.map(PathBuf::from),
        })
    }

    /// An address that is reachable by the other devices on the LAN.
    pub fn advertised_host(&self) -> String {
        if let Some(host) = &self.invite_host {
            return host.clone();
        }
        local_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".to_string())
    }

    pub fn broadcast_targets(&self) -> Vec<SocketAddr> {
        let mut targets = vec![SocketAddr::from((Ipv4Addr::BROADCAST, self.discovery_port))];
        if let Some(ip) = local_ipv4()
            && !ip.is_loopback()
        {
            let octets = ip.octets();
            let directed = Ipv4Addr::new(octets[0], octets[1], octets[2], 255);
            targets.push(SocketAddr::from((directed, self.discovery_port)));
        }
        targets
    }
}

fn env_port(name: &str) -> Result<Option<u16>> {
    match std::env::var(name) {
        Ok(value) => {
            let port: u16 = value
                .parse()
                .with_context(|| format!("{name} 必须是 0..65535 的端口号"))?;
            Ok(Some(port))
        }
        Err(_) => Ok(None),
    }
}

fn resolve_ipv4(host: &str, port: u16) -> Result<SocketAddr> {
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Ok(SocketAddr::from((ip, port)));
    }
    let mut addresses = (host, port).to_socket_addrs()?;
    if let Some(address) = addresses.find(|address| address.is_ipv4()) {
        Ok(address)
    } else {
        bail!("没有可用的 IPv4 地址")
    }
}

/// Picks the outbound IPv4 address without sending application traffic.
pub fn local_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("8.8.8.8", 80)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_targets_are_ipv4() {
        let config = EngineConfig {
            tcp_port: DEFAULT_TCP_PORT,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            discovery_enabled: true,
            invite_host: None,
            peer_hints: Vec::new(),
            receive_dir_override: None,
        };
        assert!(
            config
                .broadcast_targets()
                .iter()
                .all(|address| address.is_ipv4())
        );
    }
}
