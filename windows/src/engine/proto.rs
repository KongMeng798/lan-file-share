//! LAN/1 framing, TLS connections, and server-side request dispatch.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rustls::StreamOwned;
use rustls::pki_types::ServerName;
use serde_json::{Value, json};
use sha2::Digest;

use super::config::DEFAULT_TCP_PORT;
use super::group::Envelope;
use super::identity::{cert_spki_and_point, id_from_spki};
use super::shares;
use super::state::FileEntry;
use super::util::{b64_decode, is_lower_hex_64, sanitize_name};
use super::{Inner, PendingInvite};

pub const MAX_FRAME: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 16;
const IO_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    Forbidden,
    NotFound,
    Changed,
    NoSpace,
    Io,
    BadRequest,
    Busy,
}

impl WireError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::Changed => "changed",
            Self::NoSpace => "no_space",
            Self::Io => "io",
            Self::BadRequest => "bad_request",
            Self::Busy => "busy",
        }
    }

    pub fn from_io(error: &std::io::Error) -> Self {
        if super::util::is_no_space(error) {
            Self::NoSpace
        } else {
            Self::Io
        }
    }
}

pub type WireResult<T> = Result<T, WireError>;

pub fn require_ok(response: &Value) -> WireResult<()> {
    if response["ok"] == true {
        return Ok(());
    }
    Err(match response["error"].as_str() {
        Some("forbidden") => WireError::Forbidden,
        Some("busy") => WireError::Busy,
        Some("not_found") => WireError::NotFound,
        Some("io") => WireError::Io,
        _ => WireError::BadRequest,
    })
}

pub fn read_frame<R: Read>(reader: &mut R) -> WireResult<Value> {
    let mut length = [0u8; 4];
    reader
        .read_exact(&mut length)
        .map_err(|error| WireError::from_io(&error))?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(WireError::BadRequest);
    }
    let mut buffer = vec![0u8; length];
    reader
        .read_exact(&mut buffer)
        .map_err(|error| WireError::from_io(&error))?;
    let value: Value = serde_json::from_slice(&buffer).map_err(|_| WireError::BadRequest)?;
    if !value.is_object() {
        return Err(WireError::BadRequest);
    }
    Ok(value)
}

pub fn write_frame<W: Write>(writer: &mut W, value: &Value) -> WireResult<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| WireError::BadRequest)?;
    if bytes.is_empty() || bytes.len() > MAX_FRAME {
        return Err(WireError::BadRequest);
    }
    writer
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .map_err(|error| WireError::from_io(&error))?;
    writer
        .write_all(&bytes)
        .map_err(|error| WireError::from_io(&error))?;
    writer.flush().map_err(|error| WireError::from_io(&error))
}

pub fn write_error<W: Write>(writer: &mut W, error: WireError) {
    let _ = write_frame(writer, &json!({"ok": false, "error": error.code()}));
}

pub type ClientTlsStream = StreamOwned<rustls::ClientConnection, TcpStream>;
pub type ServerTlsStream = StreamOwned<rustls::ServerConnection, TcpStream>;

pub fn connect_pinned(
    inner: &Inner,
    peer_id: &str,
    address: SocketAddr,
) -> WireResult<ClientTlsStream> {
    connect_pinned_with_timeout(inner, peer_id, address, Duration::from_secs(5), IO_TIMEOUT)
}

/// Try alternate addresses only before an application request has been sent.
pub fn connect_routes(
    inner: &Inner,
    peer_id: &str,
    routes: super::PeerRoutes,
) -> WireResult<ClientTlsStream> {
    let mut failure = WireError::NotFound;
    for (i, address) in routes.iter().copied().enumerate() {
        if let Some(address) = address
            && !routes[..i].contains(&Some(address))
        {
            match connect_pinned(inner, peer_id, address) {
                Ok(stream) => return Ok(stream),
                Err(error) => failure = error,
            }
        }
    }
    Err(failure)
}

pub fn connect_pinned_with_timeout(
    inner: &Inner,
    peer_id: &str,
    address: SocketAddr,
    connect: Duration,
    io: Duration,
) -> WireResult<ClientTlsStream> {
    let mut tcp = TcpStream::connect_timeout(&address, connect)
        .map_err(|error| WireError::from_io(&error))?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(io))
        .map_err(|error| WireError::from_io(&error))?;
    tcp.set_write_timeout(Some(io))
        .map_err(|error| WireError::from_io(&error))?;
    let config = inner
        .tls
        .client_config(&inner.identity, peer_id)
        .map_err(|_| WireError::Forbidden)?;
    let name = ServerName::try_from("lanfile.local".to_string()).map_err(|_| WireError::Io)?;
    let mut connection = rustls::ClientConnection::new(config, name).map_err(|_| WireError::Io)?;
    connection.complete_io(&mut tcp).map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData {
            WireError::Forbidden
        } else {
            WireError::from_io(&error)
        }
    })?;
    Ok(StreamOwned::new(connection, tcp))
}

pub fn serve_listener(inner: Arc<Inner>, listener: TcpListener) {
    loop {
        let (tcp, _) = match listener.accept() {
            Ok(value) => value,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        let current = inner.connections.fetch_add(1, Ordering::SeqCst);
        if current >= MAX_CONNECTIONS {
            inner.connections.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let inner = inner.clone();
        std::thread::spawn(move || {
            serve_connection(&inner, tcp);
            inner.connections.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn serve_connection(inner: &Inner, tcp: TcpStream) {
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(IO_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(IO_TIMEOUT));
    let address = tcp.peer_addr().ok();
    let connection = match rustls::ServerConnection::new(inner.tls.server_config.clone()) {
        Ok(connection) => connection,
        Err(_) => return,
    };
    let mut stream = StreamOwned::new(connection, tcp);
    let request = match read_frame(&mut stream) {
        Ok(request) => request,
        Err(error) => {
            if error != WireError::Io {
                write_error(&mut stream, error);
            }
            return;
        }
    };
    let Some(peer) = peer_from_stream(&stream) else {
        write_error(&mut stream, WireError::Forbidden);
        return;
    };
    let operation = request.get("op").and_then(Value::as_str).unwrap_or("");
    let result = match operation {
        "pair" | "pair_pin" => handle_pair(inner, &peer, &request, address, &mut stream),
        "sync" => handle_sync(inner, &peer, &request, address, &mut stream),
        "push" => super::transfer::handle_push(inner, &peer, &request, &mut stream),
        "text" => super::transfer::handle_text(inner, &peer, &request, &mut stream),
        "get" => super::transfer::handle_get(inner, &peer, &request, address, &mut stream),
        _ => Err(WireError::BadRequest),
    };
    if let Err(error) = result {
        write_error(&mut stream, error);
    }
}

#[derive(Debug, Clone)]
pub struct PeerCtx {
    pub id: String,
    pub spki_b64: String,
}

fn peer_from_stream(stream: &ServerTlsStream) -> Option<PeerCtx> {
    let certificate = stream.conn.peer_certificates()?.first()?;
    let (spki, _) = cert_spki_and_point(certificate.as_ref()).ok()?;
    let id = id_from_spki(&spki).ok()?;
    Some(PeerCtx {
        id,
        spki_b64: super::util::b64_encode(&spki),
    })
}

fn handle_pair(
    inner: &Inner,
    peer: &PeerCtx,
    request: &Value,
    address: Option<SocketAddr>,
    stream: &mut ServerTlsStream,
) -> WireResult<()> {
    let (digest, proof) = if request["op"] == "pair_pin" {
        stream
            .sock
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|_| WireError::Io)?;
        let (digest, proof) = super::pin::verify_client(inner, &peer.id, request, stream)?;
        (digest, Some(proof))
    } else {
        let token = request["token"].as_str().ok_or(WireError::BadRequest)?;
        let bytes = b64_decode(token).map_err(|_| WireError::Forbidden)?;
        if bytes.len() < 16 {
            return Err(WireError::Forbidden);
        }
        (super::util::hex_lower(&sha2::Sha256::digest(&bytes)), None)
    };
    let name = sanitize_name(
        request
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("设备"),
    );
    let platform = request
        .get("platform")
        .and_then(Value::as_str)
        .filter(|value| *value == "windows" || *value == "android")
        .map(str::to_string);
    let (events, local_name) = {
        let _pairing = inner.try_pairing()?;
        let root_id = consume_invite(inner, &digest).ok_or(WireError::Forbidden)?;
        let mut state = inner.lock_state();
        let Some(group) = state.group.as_ref() else {
            return Err(WireError::Forbidden);
        };
        if group.root_id() != root_id || !group.is_member(inner.identity.id()) {
            return Err(WireError::Forbidden);
        }
        if group.revoked_ids().contains(&peer.id) {
            return Err(WireError::Forbidden);
        }
        let mut updated = group.clone();
        let mut changed = false;
        if !updated.is_member(&peer.id) {
            updated
                .add_member(&inner.identity, &peer.spki_b64)
                .map_err(|_| WireError::Forbidden)?;
            changed = true;
        }
        let events = updated.envelopes();
        if changed {
            updated.save(&inner.data_dir).map_err(|_| WireError::Io)?;
            state.group = Some(updated);
        }
        let peer = state
            .peers
            .entry(peer.id.clone())
            .or_insert_with(|| super::state::PeerInfo::new(peer.id.clone()));
        peer.name = name.clone();
        peer.platform = platform.clone();
        peer.mark_authenticated();
        set_connection_address(peer, address);
        let local_name = state.name.clone();
        let _ = super::state::save_peer_cache(&inner.data_dir, &state.peers);
        (events, local_name)
    };
    let mut response = json!({
        "ok": true,
        "events": events.iter().map(Envelope::to_value).collect::<Vec<_>>(),
        "name": local_name,
        "platform": "windows",
    });
    if let Some(proof) = proof {
        response["m2"] = json!(proof);
    }
    write_frame(stream, &response)
}

fn handle_sync(
    inner: &Inner,
    peer: &PeerCtx,
    request: &Value,
    address: Option<SocketAddr>,
    stream: &mut ServerTlsStream,
) -> WireResult<()> {
    let offered_values = request
        .get("events")
        .and_then(Value::as_array)
        .ok_or(WireError::BadRequest)?;
    if offered_values.len() > 8192 {
        return Err(WireError::BadRequest);
    }
    let mut offered = Vec::with_capacity(offered_values.len());
    for value in offered_values {
        offered.push(Envelope::from_value(value).ok_or(WireError::BadRequest)?);
    }
    let name = sanitize_name(
        request
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("设备"),
    );
    let platform = request
        .get("platform")
        .and_then(Value::as_str)
        .filter(|value| *value == "windows" || *value == "android")
        .map(str::to_string);
    let mut files = Vec::new();
    if let Some(values) = request.get("files").and_then(Value::as_array) {
        for value in values.iter().take(super::state::MAX_FILES_PER_PEER) {
            if let Some(entry) = FileEntry::parse(value) {
                files.push(entry);
            }
        }
    }

    let (events, local_name, files_out, self_member) = {
        let mut state = inner.lock_state();
        let Some(group) = state.group.as_ref() else {
            return Err(WireError::Forbidden);
        };
        let mut merged = group.clone();
        merged.merge(&offered).map_err(|_| WireError::BadRequest)?;
        if !merged.is_member(&peer.id) {
            // Tentative merge failed authorization: do not persist anything.
            return Err(WireError::Forbidden);
        }
        let self_member = merged.is_member(inner.identity.id());
        let changed = merged.event_count() != group.event_count();
        if changed {
            merged.save(&inner.data_dir).map_err(|_| WireError::Io)?;
            state.group = Some(merged.clone());
        }
        let files_out = if self_member {
            let peer = state
                .peers
                .entry(peer.id.clone())
                .or_insert_with(|| super::state::PeerInfo::new(peer.id.clone()));
            peer.name = name;
            peer.platform = platform;
            peer.mark_authenticated();
            set_connection_address(peer, address);
            peer.update_files(files);
            let _ = super::state::save_peer_cache(&inner.data_dir, &state.peers);
            state
                .group_shares()
                .filter(|record| shares::is_available(record))
                .map(shares::entry_for)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        (
            merged.envelopes(),
            state.name.clone(),
            files_out,
            self_member,
        )
    };
    if !self_member {
        return Err(WireError::Forbidden);
    }
    write_frame(
        stream,
        &json!({
            "ok": true,
            "events": events.iter().map(Envelope::to_value).collect::<Vec<_>>(),
            "name": local_name,
            "files": files_out.iter().map(FileEntry::to_value).collect::<Vec<_>>(),
            "platform": "windows",
        }),
    )
}

fn set_connection_address(peer: &mut super::state::PeerInfo, address: Option<SocketAddr>) {
    if let Some(address) = address
        && peer.private_ip.is_none_or(|ip| address.ip() != ip)
    {
        let port = peer
            .addr
            .map(|existing| existing.port())
            .unwrap_or(DEFAULT_TCP_PORT);
        peer.addr = Some(SocketAddr::new(address.ip(), port));
    }
}

/// Adds a one-time invitation. Returns the code consumed by the UI.
pub fn create_invitation(inner: &Inner) -> WireResult<Value> {
    let _pairing = inner.try_pairing()?;
    let (self_id, host, port, root_id) = {
        let state = inner.lock_state();
        let Some(group) = state.group.as_ref() else {
            return Err(WireError::Forbidden);
        };
        if !group.is_member(inner.identity.id()) {
            return Err(WireError::Forbidden);
        }
        (
            inner.identity.id().to_string(),
            inner.config.advertised_host().ok_or(WireError::NotFound)?,
            inner.tcp_port,
            group.root_id().to_string(),
        )
    };
    let token = super::util::random_bytes(32).map_err(|_| WireError::Io)?;
    let token_text = super::util::b64_encode(&token);
    let digest = super::util::hex_lower(&sha2::Sha256::digest(&token));
    let pin = super::pin::generate()?;
    let payload = json!({
        "host": host,
        "port": port,
        "id": self_id,
        "token": token_text,
    });
    let bytes = serde_json::to_vec(&payload).map_err(|_| WireError::Io)?;
    *inner.lock_invite() = Some(PendingInvite {
        digest,
        root_id,
        pin: pin.clone(),
        attempts: 0,
        expires_at: std::time::Instant::now() + Duration::from_secs(300),
    });
    Ok(json!({"ok": true, "code": pin, "qr": format!("LFS1.{}", super::util::b64_encode(&bytes))}))
}

fn consume_invite(inner: &Inner, digest: &str) -> Option<String> {
    let mut slot = inner.lock_invite();
    if slot.as_ref().is_some_and(|invite| {
        invite.expires_at > std::time::Instant::now()
            && super::util::constant_time_eq(invite.digest.as_bytes(), digest.as_bytes())
    }) {
        slot.take().map(|invite| invite.root_id)
    } else {
        None
    }
}

/// Parsed `LFS1.` invitation used by the joining side.
#[derive(Debug, Clone)]
pub struct Invitation {
    pub host: String,
    pub port: u16,
    pub id: String,
    pub token: String,
}

impl Invitation {
    pub fn parse(code: &str) -> WireResult<Self> {
        let text = code.strip_prefix("LFS1.").ok_or(WireError::BadRequest)?;
        let bytes = b64_decode(text).map_err(|_| WireError::BadRequest)?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| WireError::BadRequest)?;
        let host = value
            .get("host")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(WireError::BadRequest)?;
        let port = value
            .get("port")
            .and_then(Value::as_u64)
            .filter(|port| *port > 0 && *port <= u16::MAX as u64)
            .ok_or(WireError::BadRequest)? as u16;
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(WireError::BadRequest)?;
        if !is_lower_hex_64(&id) {
            return Err(WireError::BadRequest);
        }
        let token = value
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(WireError::BadRequest)?;
        let token_bytes = b64_decode(&token).map_err(|_| WireError::BadRequest)?;
        if token_bytes.len() < 16 {
            return Err(WireError::BadRequest);
        }
        Ok(Self {
            host,
            port,
            id,
            token,
        })
    }

    pub fn address(&self) -> WireResult<SocketAddr> {
        if let Ok(ip) = self.host.parse::<std::net::Ipv4Addr>() {
            return Ok(SocketAddr::from((ip, self.port)));
        }
        let mut addresses = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|_| WireError::BadRequest)?;
        addresses
            .find(|address| address.is_ipv4())
            .ok_or(WireError::BadRequest)
    }
}

use std::net::ToSocketAddrs;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitation_round_trip() {
        let token = super::super::util::b64_encode(&super::super::util::random_bytes(32).unwrap());
        let payload = json!({
            "host": "192.168.1.2",
            "port": 45167,
            "id": "a".repeat(64),
            "token": token,
        });
        let code = format!(
            "LFS1.{}",
            super::super::util::b64_encode(&serde_json::to_vec(&payload).unwrap())
        );
        let parsed = Invitation::parse(&code).unwrap();
        assert_eq!(parsed.host, "192.168.1.2");
        assert_eq!(parsed.port, 45167);
        assert_eq!(parsed.id, "a".repeat(64));
        assert!(Invitation::parse("LFS1.%%%").is_err());
    }

    #[test]
    fn alternate_route_still_pins_the_same_device() {
        let root = std::env::temp_dir().join(format!(
            "lfs-route-{}",
            super::super::util::random_hex(12).unwrap()
        ));
        let make = |label: &str| {
            let dir = root.join(label);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("engine.json"),
                r#"{"tcp_port":0,"discovery":false}"#,
            )
            .unwrap();
            super::super::Engine::open(dir).unwrap()
        };
        let a = make("sender");
        let wrong = make("wrong");
        let correct = make("correct");
        let route = |engine: &super::super::Engine| {
            SocketAddr::from(([127, 0, 0, 1], engine.inner.tcp_port))
        };
        let requested_id = correct.inner.identity.id();
        assert!(connect_routes(&a.inner, requested_id, [Some(route(&wrong)), None]).is_err());
        let stream = connect_routes(
            &a.inner,
            requested_id,
            [Some(route(&wrong)), Some(route(&correct))],
        )
        .unwrap();
        assert_eq!(stream.sock.peer_addr().unwrap(), route(&correct));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn frame_limit_is_enforced() {
        let mut output = Vec::new();
        write_frame(&mut output, &json!({"ok": true})).unwrap();
        let mut input = output.as_slice();
        assert_eq!(read_frame(&mut input).unwrap()["ok"], true);

        let mut zero = Vec::new();
        zero.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(
            read_frame(&mut zero.as_slice()).unwrap_err(),
            WireError::BadRequest
        );
    }
}
