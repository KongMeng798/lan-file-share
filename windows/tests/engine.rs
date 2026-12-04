//! End-to-end engine tests. They use real TCP listeners, real mutual TLS,
//! real temporary files, and a TCP proxy that cuts a transfer mid-stream.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use lan_file_share::Engine;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::pkcs8::EncodePrivateKey;
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyUsagePurpose,
    PublicKeyData, SignatureAlgorithm,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use x509_parser::parse_x509_certificate;

const CUT_THRESHOLD: u64 = 400 * 1024;
const TEST_SIZE: usize = 4 * 1024 * 1024;

static UNIQUE: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = base.join(format!(
        "lanfile-it-{}-{}-{label}",
        std::process::id(),
        UNIQUE.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn write_config(
    directory: &Path,
    tcp_port: u16,
    invite_host: Option<&str>,
    hints: &[(String, u16)],
) {
    std::fs::create_dir_all(directory).unwrap();
    let hints = hints
        .iter()
        .map(|(id, port)| json!({"id": id, "host": "127.0.0.1", "port": port}))
        .collect::<Vec<_>>();
    let config = json!({
        "tcp_port": tcp_port,
        "discovery_port": 0,
        "discovery": false,
        "invite_host": invite_host,
        "peer_hints": hints,
    });
    std::fs::write(
        directory.join("engine.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
}

fn open(directory: &Path) -> Engine {
    Engine::open(directory.to_path_buf()).unwrap()
}

fn device_id(directory: &Path) -> String {
    let stored: Value = serde_json::from_slice(
        &std::fs::read(directory.join("identity.json")).expect("identity.json"),
    )
    .unwrap();
    let der = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(stored["certificate"].as_str().unwrap())
        .unwrap();
    let (_, certificate) = parse_x509_certificate(&der).unwrap();
    let digest = Sha256::digest(certificate.tbs_certificate.subject_pki.raw);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn snapshot(engine: &Engine) -> Value {
    engine.snapshot()
}

fn wait_for<F>(timeout: Duration, mut predicate: F) -> bool
where
    F: FnMut() -> bool,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    predicate()
}

fn peers(snapshot: &Value) -> Vec<Value> {
    snapshot["peers"].as_array().cloned().unwrap_or_default()
}

fn files(snapshot: &Value) -> Vec<Value> {
    snapshot["files"].as_array().cloned().unwrap_or_default()
}

fn transfers(snapshot: &Value) -> Vec<Value> {
    snapshot["transfers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn wait_peer_online(engine: &Engine, peer: &str) -> bool {
    wait_for(Duration::from_secs(20), || {
        peers(&snapshot(engine))
            .iter()
            .any(|item| item["id"] == peer && item["online"] == true)
    })
}

fn wait_file(engine: &Engine, peer: &str, name: &str) -> Option<Value> {
    let mut found = None;
    wait_for(Duration::from_secs(20), || {
        found = files(&snapshot(engine))
            .into_iter()
            .find(|file| file["peer"] == peer && file["name"] == name);
        found.is_some()
    });
    found
}

fn latest_transfer(engine: &Engine, direction: &str) -> Option<Value> {
    transfers(&snapshot(engine))
        .into_iter()
        .find(|task| task["direction"] == direction && task["state"] == "saved")
}

fn transfer_id(engine: &Engine, direction: &str) -> Option<String> {
    transfers(&snapshot(engine))
        .into_iter()
        .find(|task| task["direction"] == direction)
        .and_then(|task| task["id"].as_str().map(str::to_string))
}

fn transfer_count(engine: &Engine, direction: &str) -> usize {
    transfers(&snapshot(engine))
        .iter()
        .filter(|task| task["direction"] == direction)
        .count()
}

fn wait_transfer_state(engine: &Engine, id: &str, state: &str, timeout: Duration) -> bool {
    wait_for(timeout, || {
        transfers(&snapshot(engine))
            .iter()
            .any(|task| task["id"] == id && task["state"] == state)
    })
}

fn write_payload(path: &Path, size: usize) {
    let mut bytes = vec![0u8; size];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = (index.wrapping_mul(31).wrapping_add(7) & 0xff) as u8;
    }
    std::fs::write(path, bytes).unwrap();
}

fn sha256_file(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap();
    Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn encode_invitation(value: &Value) -> String {
    format!(
        "LFS1.{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(value).unwrap())
    )
}

fn decode_invitation(code: &str) -> Value {
    let text = code.strip_prefix("LFS1.").unwrap();
    serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .unwrap(),
    )
    .unwrap()
}

fn invite(engine: &Engine) -> Value {
    let result = engine.command("invite", json!({})).unwrap();
    decode_invitation(result["qr"].as_str().unwrap())
}

fn pair(joiner: &Engine, invitation: &Value) {
    joiner
        .command("join", json!({"code": encode_invitation(invitation)}))
        .unwrap();
}

fn count_final_files(directory: &Path, name: &str) -> usize {
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name);
    std::fs::read_dir(directory)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            (file_name == name || file_name.starts_with(&format!("{stem} (")))
                && entry.path().is_file()
        })
        .count()
}

// ---------------------------------------------------------------------------
// Deliberately lossy TCP proxy for resume tests.
// ---------------------------------------------------------------------------

fn start_proxy(target_port: u16) -> (u16, Arc<AtomicBool>, Arc<AtomicU64>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let cut = Arc::new(AtomicBool::new(false));
    let observe = cut.clone();
    let bytes = Arc::new(AtomicU64::new(0));
    let observed_bytes = bytes.clone();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let cut = cut.clone();
            let bytes = bytes.clone();
            std::thread::spawn(move || {
                let Ok(server) = TcpStream::connect(("127.0.0.1", target_port)) else {
                    return;
                };
                let _ = client.set_nodelay(true);
                let _ = server.set_nodelay(true);
                let (Ok(client_read), Ok(server_read)) = (client.try_clone(), server.try_clone())
                else {
                    return;
                };
                let up_cut = cut.clone();
                let up_bytes = bytes.clone();
                let up = std::thread::spawn(move || {
                    pump(client_read, server, up_cut, CUT_THRESHOLD, up_bytes)
                });
                pump(server_read, client, cut, CUT_THRESHOLD, bytes);
                let _ = up.join();
            });
        }
    });
    (port, observe, observed_bytes)
}

fn pump(
    mut from: TcpStream,
    mut to: TcpStream,
    cut: Arc<AtomicBool>,
    threshold: u64,
    bytes: Arc<AtomicU64>,
) {
    let mut buffer = vec![0u8; 16 * 1024];
    let mut total = 0u64;
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => break,
        };
        if to.write_all(&buffer[..read]).is_err() {
            break;
        }
        total += read as u64;
        bytes.fetch_add(read as u64, Ordering::SeqCst);
        if total > threshold
            && cut
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            let _ = from.shutdown(Shutdown::Both);
            let _ = to.shutdown(Shutdown::Both);
            break;
        }
    }
    let _ = to.shutdown(Shutdown::Write);
}

// ---------------------------------------------------------------------------
// Raw TLS client used to prove the server rejects unauthenticated requests.
// ---------------------------------------------------------------------------

struct TestKey {
    cert: Vec<u8>,
    pkcs8: Vec<u8>,
}

fn test_key() -> TestKey {
    let signing_key = SigningKey::generate();
    let point = signing_key
        .verifying_key()
        .to_sec1_point(false)
        .as_bytes()
        .to_vec();
    let pkcs8 = signing_key.to_pkcs8_der().unwrap().as_bytes().to_vec();
    let mut params = CertificateParams::new(vec!["lanfile.local".to_string()]).unwrap();
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, "Lan File Share Test");
    params.distinguished_name = name;
    params.serial_number = Some(rcgen::SerialNumber::from(vec![7u8; 16]));
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    let view = SigningView {
        key: signing_key,
        point,
    };
    let certificate = params.self_signed(&view).unwrap();
    TestKey {
        cert: certificate.der().to_vec(),
        pkcs8,
    }
}

struct SigningView {
    key: SigningKey,
    point: Vec<u8>,
}

impl PublicKeyData for SigningView {
    fn der_bytes(&self) -> &[u8] {
        &self.point
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &rcgen::PKCS_ECDSA_P256_SHA256
    }
}

impl rcgen::SigningKey for SigningView {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        let signature: DerSignature = self
            .key
            .try_sign(message)
            .map_err(|_| rcgen::Error::RemoteKeyError)?;
        Ok(signature.as_bytes().to_vec())
    }
}

#[derive(Debug)]
struct NoVerify {
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

type RawStream = StreamOwned<ClientConnection, TcpStream>;

fn raw_client(port: u16) -> RawStream {
    let key = test_key();
    let provider = Arc::new(rustls_rustcrypto::provider());
    let config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoVerify {
            algorithms: provider.signature_verification_algorithms,
        }))
        .with_client_auth_cert(
            vec![CertificateDer::from(key.cert)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.pkcs8)),
        )
        .unwrap();
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    tcp.set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let connection = ClientConnection::new(
        Arc::new(config),
        ServerName::try_from("lanfile.local".to_string()).unwrap(),
    )
    .unwrap();
    StreamOwned::new(connection, tcp)
}

fn raw_write(stream: &mut RawStream, value: &Value) {
    let bytes = serde_json::to_vec(value).unwrap();
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&bytes).unwrap();
    stream.flush().unwrap();
}

fn raw_read(stream: &mut RawStream) -> Value {
    let mut length = [0u8; 4];
    stream.read_exact(&mut length).unwrap();
    let mut bytes = vec![0u8; u32::from_be_bytes(length) as usize];
    stream.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn share_download_resume_and_no_overwrite() {
    let a_dir = scratch_dir("a");
    let b_dir = scratch_dir("b");
    let a_port = free_port();
    let b_port = free_port();
    write_config(&b_dir, b_port, None, &[]);
    let b = open(&b_dir);
    let b_id = device_id(&b_dir);

    let (proxy, cut, forwarded) = start_proxy(a_port);
    write_config(&a_dir, a_port, Some("127.0.0.1"), &[]);
    let a = open(&a_dir);
    let a_id = device_id(&a_dir);
    a.command("create", json!({})).unwrap();
    let mut invitation = invite(&a);
    invitation["port"] = json!(proxy);
    pair(&b, &invitation);
    assert!(wait_peer_online(&a, &b_id), "A did not see B online");
    assert!(wait_peer_online(&b, &a_id), "B did not see A online");

    let source = a_dir.join("shared.bin");
    write_payload(&source, TEST_SIZE);
    let expected = sha256_file(&source);
    a.command("share", json!({"paths": [source.to_string_lossy()]}))
        .unwrap();
    let file = wait_file(&b, &a_id, "shared.bin").expect("B did not receive A's file list");
    let file_id = file["id"].as_str().unwrap().to_string();

    forwarded.store(0, Ordering::SeqCst);
    b.command("download", json!({"peer": a_id, "id": file_id}))
        .unwrap();
    let task_id = transfer_id(&b, "download").expect("download task was not created");
    assert!(
        wait_for(Duration::from_secs(20), || cut.load(Ordering::SeqCst)),
        "proxy did not cut the first download"
    );
    // The same task must reconnect and resume; no second download command.
    assert!(
        wait_transfer_state(&b, &task_id, "saved", Duration::from_secs(60)),
        "download did not resume automatically: {:?}",
        transfers(&snapshot(&b))
    );
    let resumed_bytes = forwarded.load(Ordering::SeqCst);
    assert!(
        resumed_bytes < TEST_SIZE as u64 + CUT_THRESHOLD / 2,
        "download re-sent the file instead of resuming: {resumed_bytes} bytes through proxy"
    );
    assert_eq!(transfer_count(&b, "download"), 1);
    let saved = latest_transfer(&b, "download").unwrap();
    let path = PathBuf::from(saved["path"].as_str().unwrap());
    assert_eq!(sha256_file(&path), expected);
    assert_eq!(count_final_files(&b_dir.join("received"), "shared.bin"), 1);

    // A deliberate second download is a new task and must use a new name.
    b.command("download", json!({"peer": a_id, "id": file_id}))
        .unwrap();
    assert!(wait_for(Duration::from_secs(30), || {
        transfers(&snapshot(&b))
            .iter()
            .filter(|task| task["direction"] == "download" && task["state"] == "saved")
            .count()
            >= 2
    }));
    assert_eq!(transfer_count(&b, "download"), 2);
    assert_eq!(count_final_files(&b_dir.join("received"), "shared.bin"), 2);
}

#[test]
fn push_resume_and_intentional_resend_create_new_file() {
    let a_dir = scratch_dir("pa");
    let b_dir = scratch_dir("pb");
    let a_port = free_port();
    let b_port = free_port();
    write_config(&b_dir, b_port, None, &[]);
    let b = open(&b_dir);
    let b_id = device_id(&b_dir);

    let (proxy, cut, forwarded) = start_proxy(b_port);
    write_config(&a_dir, a_port, Some("127.0.0.1"), &[(b_id.clone(), proxy)]);
    let a = open(&a_dir);
    a.command("create", json!({})).unwrap();
    let invitation = invite(&a);
    pair(&b, &invitation);
    assert!(wait_peer_online(&a, &b_id));

    let source = a_dir.join("push.bin");
    write_payload(&source, TEST_SIZE);
    let expected = sha256_file(&source);
    forwarded.store(0, Ordering::SeqCst);
    a.command(
        "send",
        json!({"peer": b_id, "paths": [source.to_string_lossy()]}),
    )
    .unwrap();
    let send_id = transfer_id(&a, "send").expect("send task was not created");
    assert!(
        wait_for(Duration::from_secs(20), || cut.load(Ordering::SeqCst)),
        "proxy did not cut the first push"
    );
    // The same task must reconnect and resume with the same file id.
    assert!(
        wait_transfer_state(&a, &send_id, "saved", Duration::from_secs(60)),
        "push did not resume automatically: {:?}",
        transfers(&snapshot(&a))
    );
    let resumed_bytes = forwarded.load(Ordering::SeqCst);
    assert!(
        resumed_bytes < TEST_SIZE as u64 + CUT_THRESHOLD / 2,
        "push re-sent the file instead of resuming: {resumed_bytes} bytes through proxy"
    );
    assert_eq!(transfer_count(&a, "send"), 1);
    assert!(
        wait_for(Duration::from_secs(20), || {
            transfers(&snapshot(&b))
                .iter()
                .any(|task| task["direction"] == "receive" && task["state"] == "saved")
        }),
        "B did not record the received file: {:?}",
        transfers(&snapshot(&b))
    );
    assert_eq!(transfer_count(&b, "receive"), 1);
    let received = latest_transfer(&b, "receive").unwrap();
    assert_eq!(
        sha256_file(Path::new(received["path"].as_str().unwrap())),
        expected
    );
    assert_eq!(count_final_files(&b_dir.join("received"), "push.bin"), 1);

    // A deliberate second send is a new task with a new file id, so the
    // receiver keeps both files instead of matching the first retry.
    a.command(
        "send",
        json!({"peer": b_id, "paths": [source.to_string_lossy()]}),
    )
    .unwrap();
    assert!(wait_for(Duration::from_secs(30), || {
        transfers(&snapshot(&a))
            .iter()
            .filter(|task| task["direction"] == "send" && task["state"] == "saved")
            .count()
            >= 2
    }));
    assert_eq!(transfer_count(&a, "send"), 2);
    assert!(
        wait_for(Duration::from_secs(20), || {
            transfers(&snapshot(&b))
                .iter()
                .filter(|task| task["direction"] == "receive" && task["state"] == "saved")
                .count()
                >= 2
        }),
        "B did not record the intentional resend: {:?}",
        transfers(&snapshot(&b))
    );
    assert_eq!(transfer_count(&b, "receive"), 2);
    assert_eq!(count_final_files(&b_dir.join("received"), "push.bin"), 2);
}

#[test]
fn send_to_initially_offline_peer_fails_without_retry() {
    let b_dir = scratch_dir("offline-b");
    let b_port = free_port();
    write_config(&b_dir, b_port, None, &[]);
    let b = open(&b_dir);
    let b_id = device_id(&b_dir);

    let a_dir = scratch_dir("offline-a");
    let a_port = free_port();
    let closed_port = free_port();
    write_config(
        &a_dir,
        a_port,
        Some("127.0.0.1"),
        &[(b_id.clone(), closed_port)],
    );
    let a = open(&a_dir);
    a.command("create", json!({})).unwrap();
    let invitation = invite(&a);
    pair(&b, &invitation);
    assert!(
        wait_for(Duration::from_secs(20), || {
            peers(&snapshot(&a)).iter().any(|peer| peer["id"] == b_id)
        }),
        "A did not learn the joined member"
    );

    let source = a_dir.join("offline.bin");
    write_payload(&source, TEST_SIZE);
    let started = Instant::now();
    a.command(
        "send",
        json!({"peer": b_id, "paths": [source.to_string_lossy()]}),
    )
    .unwrap();
    let failed = wait_for(Duration::from_secs(8), || {
        transfers(&snapshot(&a)).iter().any(|task| {
            task["direction"] == "send"
                && task["state"] == "failed"
                && task["error"]
                    .as_str()
                    .is_some_and(|error| error.contains("无法连接") || error.contains("不在线"))
        })
    });
    assert!(
        failed,
        "initial offline send should fail immediately: {:?}",
        transfers(&snapshot(&a))
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "initial offline send waited for retries"
    );
    assert_eq!(count_final_files(&b_dir.join("received"), "offline.bin"), 0);
}

#[test]
fn private_address_is_local_and_bound_to_a_paired_identity() {
    let a_dir = scratch_dir("private-a");
    let b_dir = scratch_dir("private-b");
    let b_port = free_port();
    write_config(&b_dir, b_port, None, &[]);
    let b = open(&b_dir);
    let b_id = device_id(&b_dir);
    write_config(&a_dir, 0, Some("127.0.0.1"), &[(b_id.clone(), b_port)]);
    let a = open(&a_dir);
    let a_id = device_id(&a_dir);
    a.command("create", json!({})).unwrap();
    let set = |address: &str| json!({"peer": b_id, "address": address});
    assert!(a.command("peer_address", set("100.64.22.8")).is_err());
    assert!(
        a.command(
            "peer_address",
            json!({"peer": a_id, "address": "100.64.22.8"})
        )
        .is_err()
    );
    pair(&b, &invite(&a));
    for invalid in [
        "100.63.22.8",
        "100.128.22.8",
        "100.64.022.8",
        "100.64.22.8:45167",
    ] {
        assert!(a.command("peer_address", set(invalid)).is_err());
    }
    a.command("peer_address", set(" 100.64.22.8 ")).unwrap();
    assert_eq!(snapshot(&a)["peers"][0]["private_ip"], "100.64.22.8");
    assert!(snapshot(&b)["peers"][0].get("private_ip").is_none());
    let persisted = || -> Value {
        serde_json::from_slice(&std::fs::read(a_dir.join("peers.json")).unwrap()).unwrap()
    };
    assert_eq!(persisted()["peers"][0]["private_ip"], "100.64.22.8");
    a.command("peer_address", set("")).unwrap();
    assert!(snapshot(&a)["peers"][0].get("private_ip").is_none());
    assert!(persisted()["peers"][0].get("private_ip").is_none());
}

#[test]
fn peer_removal_propagates_and_removed_device_loses_access() {
    let a_dir = scratch_dir("ra");
    let b_dir = scratch_dir("rb");
    let c_dir = scratch_dir("rc");
    let a_port = free_port();
    let b_port = free_port();
    let c_port = free_port();

    write_config(&c_dir, c_port, None, &[]);
    let c = open(&c_dir);
    let c_id = device_id(&c_dir);

    write_config(&b_dir, b_port, None, &[(c_id.clone(), c_port)]);
    let b = open(&b_dir);
    let b_id = device_id(&b_dir);

    write_config(&a_dir, a_port, Some("127.0.0.1"), &[(b_id.clone(), b_port)]);
    let a = open(&a_dir);
    let a_id = device_id(&a_dir);
    a.command("create", json!({})).unwrap();
    pair(&b, &invite(&a));
    pair(&c, &invite(&a));
    assert!(wait_peer_online(&a, &b_id));
    assert!(wait_peer_online(&a, &c_id));
    assert!(
        wait_for(Duration::from_secs(20), || {
            peers(&snapshot(&b)).iter().any(|peer| peer["id"] == c_id)
        }),
        "B never learned about C"
    );

    b.command("remove", json!({"peer": c_id})).unwrap();
    assert!(
        wait_for(Duration::from_secs(20), || {
            snapshot(&c)["group"] == false
        }),
        "removed device C did not learn about its removal: {}",
        snapshot(&c)
    );
    assert!(c.command("create", json!({})).is_err());
    assert!(
        c.command("download", json!({"peer": a_id, "id": "a".repeat(32)}))
            .is_err()
    );
    assert!(
        wait_for(Duration::from_secs(20), || {
            !peers(&snapshot(&a)).iter().any(|peer| peer["id"] == c_id)
        }),
        "A still lists removed device C: {}",
        snapshot(&a)
    );
    assert!(peers(&snapshot(&b)).iter().all(|peer| peer["id"] != c_id));
    assert!(
        b.command("send", json!({"peer": c_id, "paths": []}))
            .is_err()
    );
}

#[test]
fn unauthorized_peer_cannot_sync_or_read_and_wrong_pin_fails() {
    let a_dir = scratch_dir("ua");
    let a_port = free_port();
    write_config(&a_dir, a_port, Some("127.0.0.1"), &[]);
    let a = open(&a_dir);
    a.command("create", json!({})).unwrap();
    let invitation = invite(&a);
    let port = invitation["port"].as_u64().unwrap() as u16;

    let mut raw = raw_client(port);
    raw_write(
        &mut raw,
        &json!({
            "op": "sync",
            "events": [],
            "name": "陌生人",
            "files": [],
            "platform": "windows",
        }),
    );
    let response = raw_read(&mut raw);
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"], "forbidden");

    let mut raw = raw_client(port);
    raw_write(
        &mut raw,
        &json!({
            "op": "get",
            "id": "a".repeat(32),
            "offset": 0,
            "sha256": "b".repeat(64),
        }),
    );
    let response = raw_read(&mut raw);
    assert_eq!(response["ok"], false);
    assert_eq!(response["error"], "forbidden");

    // A different device pinning the wrong inviter id must fail before pair.
    let d_dir = scratch_dir("ud");
    write_config(&d_dir, free_port(), None, &[]);
    let d = open(&d_dir);
    let mut wrong = invitation.clone();
    wrong["id"] = json!("c".repeat(64));
    assert!(
        d.command("join", json!({"code": encode_invitation(&wrong)}))
            .is_err()
    );
    assert_eq!(snapshot(&d)["group"], false);

    // The valid invitation is still usable after the failed pin attempt.
    d.command("join", json!({"code": encode_invitation(&invitation)}))
        .unwrap();
    assert!(wait_for(Duration::from_secs(20), || snapshot(&d)["group"] == true));
}

#[test]
fn pairing_can_replace_a_solo_group_but_only_after_confirmation_if_it_has_history() {
    let a_dir = scratch_dir("pair-root-a");
    let b_dir = scratch_dir("pair-root-b");
    let c_dir = scratch_dir("pair-root-c");
    for dir in [&a_dir, &b_dir, &c_dir] {
        write_config(dir, 0, Some("127.0.0.1"), &[]);
    }
    let a = open(&a_dir);
    let b = open(&b_dir);
    let c = open(&c_dir);
    for engine in [&a, &b, &c] {
        engine.command("create", json!({})).unwrap();
    }

    let old_invite = invite(&b);
    let a_invite = invite(&a);
    pair(&b, &a_invite);
    assert_eq!(snapshot(&a)["peers"][0]["id"], device_id(&b_dir));
    assert_eq!(snapshot(&b)["peers"][0]["id"], device_id(&a_dir));
    let group_path = b_dir.join("group.json");
    let paired_group = std::fs::read(&group_path).unwrap();

    let rejected = c.command("join", json!({"code": encode_invitation(&old_invite)}));
    assert!(rejected.is_err());
    assert_eq!(std::fs::read(&group_path).unwrap(), paired_group);

    let c_invite = invite(&c);
    let rejected = b.command("join", json!({"code": encode_invitation(&c_invite)}));
    assert!(rejected.is_err());
    assert_eq!(std::fs::read(&group_path).unwrap(), paired_group);
    assert!(snapshot(&c)["peers"].as_array().unwrap().is_empty());

    assert!(
        b.command(
            "join",
            json!({"code": encode_invitation(&c_invite), "confirm_switch": true})
        )
        .is_err()
    );
    let source = b_dir.join("old-share.txt");
    std::fs::write(&source, b"old group only").unwrap();
    b.command("share", json!({"paths":[source]})).unwrap();
    b.command("remove", json!({"peer": device_id(&a_dir)}))
        .unwrap();
    let group_with_revocation = std::fs::read(&group_path).unwrap();
    assert!(snapshot(&b)["peers"].as_array().unwrap().is_empty());
    assert_eq!(snapshot(&b)["confirm_group_switch"], true);
    let rejected = b.command("join", json!({"code": encode_invitation(&c_invite)}));
    assert!(rejected.is_err());
    let mut wrong_invite = c_invite.clone();
    wrong_invite["token"] = json!("a".repeat(32));
    assert!(
        b.command(
            "join",
            json!({"code": encode_invitation(&wrong_invite), "confirm_switch": true})
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&group_path).unwrap(), group_with_revocation);
    assert!(snapshot(&c)["peers"].as_array().unwrap().is_empty());

    b.command(
        "join",
        json!({"code": encode_invitation(&c_invite), "confirm_switch": true}),
    )
    .unwrap();
    assert_eq!(snapshot(&b)["peers"][0]["id"], device_id(&c_dir));
    assert_eq!(snapshot(&c)["peers"][0]["id"], device_id(&b_dir));
    assert_eq!(snapshot(&b)["confirm_group_switch"], false);
    assert!(files(&snapshot(&b)).is_empty());
    assert_eq!(std::fs::read(&source).unwrap(), b"old group only");
    let persisted: Value = serde_json::from_slice(&std::fs::read(&group_path).unwrap()).unwrap();
    let old: Value = serde_json::from_slice(&group_with_revocation).unwrap();
    assert!(
        persisted["retired_roots"]
            .as_array()
            .unwrap()
            .contains(&old["root"])
    );
}

#[test]
fn multi_file_send_reports_each_file() {
    let a_dir = scratch_dir("ma");
    let b_dir = scratch_dir("mb");
    let a_port = free_port();
    let b_port = free_port();
    write_config(&b_dir, b_port, None, &[]);
    let b = open(&b_dir);
    let b_id = device_id(&b_dir);
    write_config(&a_dir, a_port, Some("127.0.0.1"), &[(b_id.clone(), b_port)]);
    let a = open(&a_dir);
    a.command("create", json!({})).unwrap();
    let invitation = invite(&a);
    pair(&b, &invitation);
    assert!(wait_peer_online(&a, &b_id));

    let first = a_dir.join("one.txt");
    let second = a_dir.join("two.txt");
    std::fs::write(&first, b"one").unwrap();
    std::fs::write(&second, b"two").unwrap();
    a.command(
        "send",
        json!({"peer": b_id, "paths": [first.to_string_lossy(), second.to_string_lossy()]}),
    )
    .unwrap();
    assert!(
        wait_for(Duration::from_secs(30), || {
            let tasks = transfers(&snapshot(&a));
            tasks
                .iter()
                .filter(|task| task["direction"] == "send" && task["state"] == "saved")
                .count()
                >= 2
        }),
        "not all files reported saved: {:?}",
        transfers(&snapshot(&a))
    );
    assert_eq!(count_final_files(&b_dir.join("received"), "one.txt"), 1);
    assert_eq!(count_final_files(&b_dir.join("received"), "two.txt"), 1);
}
