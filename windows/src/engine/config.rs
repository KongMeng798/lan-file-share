//! Development/test overrides and the default network ports.
//!
//! Only `LANFILE_TESTING` deliberately suppresses LAN broadcast; the test
//! harness can still connect over 127.0.0.1 with explicit ports.

#[cfg(not(windows))]
use std::net::UdpSocket;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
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
    pub fn advertised_host(&self) -> Option<String> {
        self.invite_host
            .clone()
            .or_else(|| local_ipv4().map(|ip| ip.to_string()))
    }

    pub fn broadcast_targets(&self) -> Vec<SocketAddr> {
        let mut targets = vec![SocketAddr::from((Ipv4Addr::BROADCAST, self.discovery_port))];
        for (_, broadcast, _) in lan_interfaces() {
            if let Some(broadcast) = broadcast {
                let address = SocketAddr::from((broadcast, self.discovery_port));
                if !targets.contains(&address) {
                    targets.push(address);
                }
            }
        }
        if self.invite_host.as_deref() == Some("127.0.0.1") {
            targets.push(SocketAddr::from((Ipv4Addr::LOCALHOST, self.discovery_port)));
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

type LanInterface = (Ipv4Addr, Option<Ipv4Addr>, (bool, u32));

fn local_ipv4() -> Option<Ipv4Addr> {
    lan_interfaces()
        .into_iter()
        .min_by_key(|(ip, _, rank)| (*rank, !ip.is_private()))
        .map(|(ip, _, _)| ip)
}

#[cfg(windows)]
fn lan_interfaces() -> Vec<LanInterface> {
    use std::mem::{MaybeUninit, size_of};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp};
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    // The Windows API fills one aligned caller-owned buffer with all list nodes.
    let mut size = 15_000u32;
    let mut buffer: Vec<MaybeUninit<IP_ADAPTER_ADDRESSES_LH>>;
    loop {
        buffer = vec![
            MaybeUninit::uninit();
            (size as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>())
        ];
        // SAFETY: buffer has at least `size` writable bytes and the API's required alignment.
        let result = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET),
                GAA_FLAG_INCLUDE_GATEWAYS,
                null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result == NO_ERROR {
            break;
        }
        if result != ERROR_BUFFER_OVERFLOW {
            return Vec::new();
        }
    }
    if size == 0 {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: after success the API provides initialized linked records in `buffer`;
    // neither the adapter nor its address pointers are retained after the buffer drops.
    unsafe {
        while let Some(entry) = adapter.as_ref() {
            adapter = entry.Next;
            if entry.OperStatus != IfOperStatusUp
                || !matches!(entry.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
            {
                continue;
            }
            let rank = (entry.FirstGatewayAddress.is_null(), entry.Ipv4Metric);
            let mut address = entry.FirstUnicastAddress as *const IP_ADAPTER_UNICAST_ADDRESS_LH;
            while let Some(unicast) = address.as_ref() {
                address = unicast.Next;
                let socket = unicast.Address.lpSockaddr;
                if socket == null_mut()
                    || (unicast.Address.iSockaddrLength as usize) < size_of::<SOCKADDR_IN>()
                    || (*socket).sa_family != AF_INET
                {
                    continue;
                }
                let ip = Ipv4Addr::from(
                    (*socket.cast::<SOCKADDR_IN>())
                        .sin_addr
                        .S_un
                        .S_addr
                        .to_ne_bytes(),
                );
                if !is_lan_ipv4(ip) {
                    continue;
                }
                result.push((ip, subnet_broadcast(ip, unicast.OnLinkPrefixLength), rank));
            }
        }
    }
    result
}

fn is_lan_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !(a == 198 && matches!(b, 18 | 19))
}

fn subnet_broadcast(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    (1..=30)
        .contains(&prefix)
        .then(|| Ipv4Addr::from(u32::from(ip) | (u32::MAX >> prefix)))
}

#[cfg(not(windows))]
fn lan_interfaces() -> Vec<LanInterface> {
    let address = UdpSocket::bind(("0.0.0.0", 0)).and_then(|socket| {
        socket.connect(("8.8.8.8", 80))?;
        socket.local_addr()
    });
    match address {
        Ok(SocketAddr::V4(addr)) if is_lan_ipv4(*addr.ip()) => {
            vec![(*addr.ip(), subnet_broadcast(*addr.ip(), 24), (false, 0))]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_invites_exclude_proxy_tun_ips_and_use_the_subnet_prefix() {
        for address in ["198.18.0.1", "198.19.124.5", "127.0.0.1", "169.254.2.3"] {
            assert!(!is_lan_ipv4(address.parse().unwrap()));
        }
        let address = "192.168.31.137".parse().unwrap();
        assert!(is_lan_ipv4(address));
        assert_eq!(
            subnet_broadcast(address, 25),
            Some(Ipv4Addr::new(192, 168, 31, 255))
        );
        assert_eq!(
            subnet_broadcast(address, 26),
            Some(Ipv4Addr::new(192, 168, 31, 191))
        );
        assert_eq!(subnet_broadcast(address, 32), None);
    }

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
