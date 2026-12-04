//! Short-code pairing: SRP-6a proofs bind the code to both TLS identities.
use std::net::SocketAddr;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::Sha256;
use srp::groups::G2048;
use srp::{ClientG2048, Group, ServerG2048};

use super::Inner;
use super::proto::{self, ServerTlsStream, WireError, WireResult};
use super::util::{b64_decode, b64_encode, random_bytes};

pub const MAX_ATTEMPTS: u8 = 5;

pub fn is_pin(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

pub fn generate() -> WireResult<String> {
    loop {
        let bytes: [u8; 4] = random_bytes(4)
            .map_err(|_| WireError::Io)?
            .try_into()
            .unwrap();
        let number = u32::from_be_bytes(bytes);
        if number < (u32::MAX / 1_000_000) * 1_000_000 {
            return Ok(format!("{:06}", number % 1_000_000));
        }
    }
}

fn identity(inviter: &str, joiner: &str) -> String {
    format!("LAN/1 PIN:{inviter}:{joiner}")
}

fn field(value: &Value, name: &str, min: usize, max: usize) -> WireResult<Vec<u8>> {
    let text = value[name].as_str().ok_or(WireError::BadRequest)?;
    if text.len() > (max * 4).div_ceil(3) {
        return Err(WireError::BadRequest);
    }
    let bytes = b64_decode(text).map_err(|_| WireError::BadRequest)?;
    if !(min..=max).contains(&bytes.len()) {
        return Err(WireError::BadRequest);
    }
    if max == 256 {
        let group = G2048::generator();
        let modulus = group.params().modulus().to_be_bytes();
        if bytes[0] == 0 || (bytes.len() == modulus.len() && bytes.as_slice() >= modulus.as_ref()) {
            return Err(WireError::BadRequest);
        }
    }
    Ok(bytes)
}

pub fn request(
    inner: &Inner,
    id: &str,
    address: SocketAddr,
    code: &str,
    name: &str,
) -> WireResult<Value> {
    let timeout = Duration::from_secs(2);
    let mut stream = proto::connect_pinned_with_timeout(inner, id, address, timeout, timeout)?;
    let client = ClientG2048::<Sha256>::new();
    let secret = random_bytes(48).map_err(|_| WireError::Io)?;
    proto::write_frame(
        &mut stream,
        &json!({
            "op": "pair_pin", "a": b64_encode(&client.compute_public_ephemeral(&secret)),
            "name": name, "platform": "windows"
        }),
    )?;
    let challenge = proto::read_frame(&mut stream)?;
    proto::require_ok(&challenge)?;
    let salt = field(&challenge, "salt", 16, 16)?;
    let public = field(&challenge, "b", 1, 256)?;
    let verifier = client
        .process_reply(
            &secret,
            identity(id, inner.identity.id()).as_bytes(),
            code.as_bytes(),
            &salt,
            &public,
        )
        .map_err(|_| WireError::Forbidden)?;
    if verifier.key().iter().all(|byte| *byte == 0) {
        return Err(WireError::Forbidden);
    }
    proto::write_frame(&mut stream, &json!({"m1": b64_encode(verifier.proof())}))?;
    let result = proto::read_frame(&mut stream)?;
    proto::require_ok(&result)?;
    let proof = field(&result, "m2", 32, 32)?;
    verifier
        .verify_server(&proof)
        .map_err(|_| WireError::Forbidden)?;
    Ok(result)
}

/// Returns the invitation generation to consume only after the TLS peer proves the PIN.
pub fn verify_client(
    inner: &Inner,
    id: &str,
    request: &Value,
    stream: &mut ServerTlsStream,
) -> WireResult<(String, String)> {
    let public = field(request, "a", 1, 256)?;
    let (generation, code) = {
        let mut slot = inner.lock_invite();
        let invite = slot
            .as_mut()
            .filter(|invite| invite.pin_active())
            .ok_or(WireError::Forbidden)?;
        // Count starts, including aborted challenges, globally rather than by self-reported identity.
        invite.attempts += 1;
        (invite.digest.clone(), invite.pin.clone())
    };
    let username = identity(inner.identity.id(), id);
    let salt = random_bytes(16).map_err(|_| WireError::Io)?;
    let secret = random_bytes(48).map_err(|_| WireError::Io)?;
    let registered =
        ClientG2048::<Sha256>::new().compute_verifier(username.as_bytes(), code.as_bytes(), &salt);
    let server = ServerG2048::<Sha256>::new();
    let verifier = server
        .process_reply(username.as_bytes(), &salt, &secret, &registered, &public)
        .map_err(|_| WireError::BadRequest)?;
    proto::write_frame(
        stream,
        &json!({
            "ok": true, "salt": b64_encode(&salt),
            "b": b64_encode(&server.compute_public_ephemeral(&secret, &registered)),
        }),
    )?;
    let reply = proto::read_frame(stream)?;
    verifier
        .verify_client(&field(&reply, "m1", 32, 32)?)
        .map_err(|_| WireError::Forbidden)?;
    Ok((generation, b64_encode(verifier.proof())))
}
