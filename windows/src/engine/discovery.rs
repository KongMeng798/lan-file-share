//! IPv4 UDP presence hints. Discovery is never authorization: only the
//! source address is used, and the device id is confirmed by the pinned TLS
//! connection before any state is trusted.

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::proto::{WireError, WireResult};
use super::util::{b64_encode, random_bytes};

use serde_json::{Value, json};

use super::Inner;
use super::util::{is_lower_hex_64, now_ms};

const DISCOVERY_INTERVAL: Duration = Duration::from_secs(2);

pub fn spawn(inner: Arc<Inner>) {
    let port = inner.config.discovery_port;
    let socket = match UdpSocket::bind(("0.0.0.0", port)) {
        Ok(socket) => socket,
        Err(_) => return,
    };
    let _ = socket.set_broadcast(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
    let receiver = match socket.try_clone() {
        Ok(receiver) => receiver,
        Err(_) => return,
    };
    let send_inner = inner.clone();
    std::thread::spawn(move || send_loop(send_inner, socket));
    std::thread::spawn(move || receive_loop(inner, receiver));
}

fn send_loop(inner: Arc<Inner>, socket: UdpSocket) {
    loop {
        std::thread::sleep(DISCOVERY_INTERVAL);
        let message = {
            let state = inner.lock_state();
            let Some(group) = state.group.as_ref() else {
                continue;
            };
            if !group.is_member(inner.identity.id()) {
                continue;
            }
            json!({"lanfile": 1, "id": inner.identity.id(), "port": inner.tcp_port})
        };
        let bytes = match serde_json::to_vec(&message) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        for target in inner.config.broadcast_targets() {
            let _ = socket.send_to(&bytes, target);
        }
    }
}

fn receive_loop(inner: Arc<Inner>, socket: UdpSocket) {
    let mut buffer = [0u8; 2048];
    loop {
        let (length, source) = match socket.recv_from(&mut buffer) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if length == 0 || length > buffer.len() {
            continue;
        }
        let value: Value = match serde_json::from_slice(&buffer[..length]) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if value.get("lanfile").and_then(Value::as_u64) != Some(1) {
            continue;
        }
        if let Some(nonce) = value["find_pin"].as_str() {
            let other_device = value["id"]
                .as_str()
                .is_some_and(|id| is_lower_hex_64(id) && id != inner.identity.id());
            if nonce.len() == 22 && other_device && inner.pin_is_active() {
                let reply = json!({"lanfile": 1, "pin_here": nonce, "id": inner.identity.id(), "port": inner.tcp_port});
                if let Ok(bytes) = serde_json::to_vec(&reply) {
                    let _ = socket.send_to(&bytes, source);
                }
            }
            continue;
        }
        if value.get("pin_here").is_some() {
            continue;
        }
        let Some(id) = value.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !is_lower_hex_64(id) || id == inner.identity.id() {
            continue;
        }
        let port = match value.get("port").and_then(Value::as_u64) {
            Some(port) if (1..=u16::MAX as u64).contains(&port) => port as u16,
            _ => continue,
        };
        let Some(ip) = (match source.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
            _ => None,
        }) else {
            continue;
        };
        let mut changed = false;
        {
            let mut state = inner.lock_state();
            let is_member = state
                .group
                .as_ref()
                .is_some_and(|group| group.is_member(id));
            if !is_member {
                continue;
            }
            let peer = state
                .peers
                .entry(id.to_string())
                .or_insert_with(|| super::state::PeerInfo::new(id.to_string()));
            let hint = SocketAddr::from((ip, port));
            if peer.addr != Some(hint) {
                peer.addr = Some(hint);
                changed = true;
            }
            peer.last_hint = Some(std::time::Instant::now());
            peer.last_hint_ms = now_ms();
        }
        if changed {
            let state = inner.lock_state();
            let _ = super::state::save_peer_cache(&inner.data_dir, &state.peers);
        }
    }
}

pub fn find_inviters(inner: &Inner) -> WireResult<Vec<(String, SocketAddr)>> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(|_| WireError::Io)?;
    socket.set_broadcast(true).map_err(|_| WireError::Io)?;
    let nonce = b64_encode(&random_bytes(16).map_err(|_| WireError::Io)?);
    let request =
        serde_json::to_vec(&json!({"lanfile": 1, "find_pin": nonce, "id": inner.identity.id()}))
            .map_err(|_| WireError::Io)?;
    let targets = inner.config.broadcast_targets();
    let mut candidates = Vec::new();
    let mut buffer = [0; 512];
    for target in targets {
        let _ = socket.send_to(&request, target);
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while candidates.len() < 3 {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        socket
            .set_read_timeout(Some(remaining))
            .map_err(|_| WireError::Io)?;
        let Ok((len, source)) = socket.recv_from(&mut buffer) else {
            break;
        };
        let Ok(reply) = serde_json::from_slice::<Value>(&buffer[..len]) else {
            continue;
        };
        if reply["lanfile"] != 1 || reply["pin_here"] != nonce || !source.is_ipv4() {
            continue;
        }
        let Some(id) = reply["id"]
            .as_str()
            .filter(|id| is_lower_hex_64(id) && *id != inner.identity.id())
        else {
            continue;
        };
        let Some(port) = reply["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
        else {
            continue;
        };
        let candidate = (id.to_string(), SocketAddr::new(source.ip(), port));
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_hint_shape_is_validated() {
        let value = json!({"lanfile": 1, "id": "a".repeat(64), "port": 45167});
        assert_eq!(value["lanfile"], 1);
        assert!(is_lower_hex_64(value["id"].as_str().unwrap()));
        assert!(value["port"].as_u64().unwrap() <= u16::MAX as u64);
        let _ = std::net::Ipv4Addr::LOCALHOST;
    }
}
