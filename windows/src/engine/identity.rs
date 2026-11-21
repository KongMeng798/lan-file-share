//! Persistent device identity and the mutual-TLS configuration.
//!
//! The device id is SHA-256 of the exact DER SubjectPublicKeyInfo in the
//! self-signed leaf certificate. The private key never leaves this machine.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, anyhow, bail};
#[cfg(test)]
use p256::ecdsa::VerifyingKey;
use p256::ecdsa::signature::Signer;
#[cfg(test)]
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::elliptic_curve::Generate;
#[cfg(test)]
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey};
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyUsagePurpose,
    PublicKeyData, SignatureAlgorithm,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName as RustlsDn, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x509_parser::parse_x509_certificate;

use super::util::{
    b64_decode, b64_encode, hex_lower, is_lower_hex_64, read_json_file, write_json_file,
};

const IDENTITY_FILE: &str = "identity.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredIdentity {
    version: u32,
    name: String,
    private_key: String,
    certificate: String,
}

/// A persisted P-256 identity and its self-signed leaf certificate.
pub struct Identity {
    signing_key: SigningKey,
    /// Uncompressed SEC1 point, as stored inside the certificate SPKI.
    #[allow(dead_code)]
    point: Vec<u8>,
    /// The exact DER SubjectPublicKeyInfo bytes.
    spki: Vec<u8>,
    id: String,
    cert_der: Vec<u8>,
    pkcs8: Vec<u8>,
    path: PathBuf,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Identity")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Identity {
    pub fn load_or_create(data_dir: &Path) -> Result<(Self, String)> {
        let path = data_dir.join(IDENTITY_FILE);
        if let Some(stored) = read_json_file::<StoredIdentity>(&path)? {
            if stored.version != 1 {
                bail!("身份文件版本不受支持");
            }
            let pkcs8 = b64_decode(&stored.private_key).context("身份私钥损坏")?;
            let cert_der = b64_decode(&stored.certificate).context("身份证书损坏")?;
            let identity = Self::from_parts(pkcs8, cert_der, path)?;
            return Ok((identity, super::util::sanitize_name(&stored.name)));
        }

        let default_name = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Windows 设备".to_string());
        let name = super::util::sanitize_name(&default_name);
        let signing_key = SigningKey::generate();
        let point = signing_key
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec();
        let pkcs8 = signing_key
            .to_pkcs8_der()
            .map_err(|error| anyhow!("无法编码身份私钥: {error}"))?
            .as_bytes()
            .to_vec();
        let cert_der = build_certificate(&signing_key, &point)?;
        let identity = Self::from_parts(pkcs8, cert_der, path.clone())?;
        identity.save(&name)?;
        Ok((identity, name))
    }

    fn from_parts(pkcs8: Vec<u8>, cert_der: Vec<u8>, path: PathBuf) -> Result<Self> {
        let signing_key = SigningKey::from_pkcs8_der(&pkcs8)
            .map_err(|error| anyhow!("无法读取身份私钥: {error}"))?;
        let point = signing_key
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec();
        let (spki, cert_point) = cert_spki_and_point(&cert_der)?;
        if cert_point.as_slice() != point.as_slice() {
            bail!("身份证书与私钥不匹配");
        }
        if spki.len() < 30 {
            bail!("身份证书公钥数据无效");
        }
        let id = hex_lower(&Sha256::digest(&spki));
        Ok(Self {
            signing_key,
            point,
            spki,
            id,
            cert_der,
            pkcs8,
            path,
        })
    }

    #[cfg(test)]
    pub fn generate_for_test() -> Result<Self> {
        let signing_key = SigningKey::generate();
        let point = signing_key
            .verifying_key()
            .to_sec1_point(false)
            .as_bytes()
            .to_vec();
        let pkcs8 = signing_key
            .to_pkcs8_der()
            .map_err(|error| anyhow!("无法编码身份私钥: {error}"))?
            .as_bytes()
            .to_vec();
        let cert_der = build_certificate(&signing_key, &point)?;
        Self::from_parts(pkcs8, cert_der, PathBuf::new())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    #[cfg(test)]
    pub fn spki(&self) -> &[u8] {
        &self.spki
    }

    pub fn spki_b64(&self) -> String {
        b64_encode(&self.spki)
    }

    pub fn cert_der(&self) -> &[u8] {
        &self.cert_der
    }

    pub fn private_key_der(&self) -> &[u8] {
        &self.pkcs8
    }

    pub fn save_name(&self, name: &str) -> Result<()> {
        self.save(name)
    }

    fn save(&self, name: &str) -> Result<()> {
        let stored = StoredIdentity {
            version: 1,
            name: name.to_string(),
            private_key: b64_encode(&self.pkcs8),
            certificate: b64_encode(&self.cert_der),
        };
        write_json_file(&self.path, &stored)
    }

    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        let signature: DerSignature = self
            .signing_key
            .try_sign(message)
            .map_err(|error| anyhow!("签名失败: {error}"))?;
        Ok(signature.as_bytes().to_vec())
    }

    #[cfg(test)]
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        verify_signature(&self.point, message, signature)
    }
}

#[cfg(test)]
fn verify_signature(point: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(signature) = DerSignature::from_bytes(signature) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_sec1_bytes(point) else {
        return false;
    };
    key.verify(message, &signature).is_ok()
}

fn build_certificate(signing_key: &SigningKey, point: &[u8]) -> Result<Vec<u8>> {
    let mut params = CertificateParams::new(vec!["lanfile.local".to_string()])?;
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, "Lan File Share");
    params.distinguished_name = name;
    params.serial_number = Some(rcgen::SerialNumber::from(super::util::random_bytes(16)?));
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    let view = SigningKeyView {
        key: signing_key,
        point,
    };
    let certificate = params
        .self_signed(&view)
        .map_err(|error| anyhow!("无法生成身份证书: {error}"))?;
    Ok(certificate.der().to_vec())
}

struct SigningKeyView<'a> {
    key: &'a SigningKey,
    point: &'a [u8],
}

impl PublicKeyData for SigningKeyView<'_> {
    fn der_bytes(&self) -> &[u8] {
        self.point
    }

    fn algorithm(&self) -> &'static SignatureAlgorithm {
        &rcgen::PKCS_ECDSA_P256_SHA256
    }
}

impl rcgen::SigningKey for SigningKeyView<'_> {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        let signature: DerSignature = self
            .key
            .try_sign(message)
            .map_err(|_| rcgen::Error::RemoteKeyError)?;
        Ok(signature.as_bytes().to_vec())
    }
}

/// Returns the exact SPKI DER and the uncompressed EC point.
pub fn cert_spki_and_point(cert_der: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let (remaining, certificate) =
        parse_x509_certificate(cert_der).map_err(|_| anyhow!("无法解析证书"))?;
    if !remaining.is_empty() {
        bail!("证书包含多余数据");
    }
    let spki = certificate.tbs_certificate.subject_pki.raw.to_vec();
    let point = certificate
        .tbs_certificate
        .subject_pki
        .subject_public_key
        .data
        .to_vec();
    // Parsing through p256 rejects non-P-256 keys and malformed points.
    p256::PublicKey::from_public_key_der(&spki).map_err(|_| anyhow!("证书不是 P-256 公钥"))?;
    Ok((spki, point))
}

pub fn id_from_spki(spki: &[u8]) -> Result<String> {
    p256::PublicKey::from_public_key_der(spki).map_err(|_| anyhow!("不是 P-256 SPKI"))?;
    Ok(hex_lower(&Sha256::digest(spki)))
}

pub fn id_from_cert(cert_der: &[u8]) -> Result<String> {
    let (spki, _) = cert_spki_and_point(cert_der)?;
    Ok(hex_lower(&Sha256::digest(&spki)))
}

pub fn validate_spki_b64(spki_b64: &str) -> Result<(String, Vec<u8>)> {
    let spki = b64_decode(spki_b64).context("SPKI 不是有效 base64url")?;
    let id = id_from_spki(&spki)?;
    Ok((id, spki))
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    static PROVIDER: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| Arc::new(rustls_rustcrypto::provider()))
        .clone()
}

#[derive(Clone)]
pub struct TlsContext {
    pub provider: Arc<rustls::crypto::CryptoProvider>,
    pub server_config: Arc<rustls::ServerConfig>,
}

impl TlsContext {
    pub fn new(identity: &Identity) -> Result<Self> {
        let provider = provider();
        let server_config = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|error| anyhow!("TLS 版本配置失败: {error}"))?
            .with_client_cert_verifier(Arc::new(AnyP256ClientVerifier {
                algorithms: provider.signature_verification_algorithms,
            }))
            .with_single_cert(
                vec![CertificateDer::from(identity.cert_der().to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                    identity.private_key_der().to_vec(),
                )),
            )
            .map_err(|error| anyhow!("TLS 服务端证书配置失败: {error}"))?;
        Ok(Self {
            provider,
            server_config: Arc::new(server_config),
        })
    }

    pub fn client_config(
        &self,
        identity: &Identity,
        expected_peer_id: &str,
    ) -> Result<Arc<rustls::ClientConfig>> {
        if !is_lower_hex_64(expected_peer_id) {
            bail!("目标设备 ID 无效");
        }
        let config = rustls::ClientConfig::builder_with_provider(self.provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|error| anyhow!("TLS 版本配置失败: {error}"))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(PinnedServerVerifier {
                pin: expected_peer_id.to_string(),
                algorithms: self.provider.signature_verification_algorithms,
            }))
            .with_client_auth_cert(
                vec![CertificateDer::from(identity.cert_der().to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                    identity.private_key_der().to_vec(),
                )),
            )
            .map_err(|error| anyhow!("TLS 客户端证书配置失败: {error}"))?;
        Ok(Arc::new(config))
    }
}

/// Server-side verifier: every client must present a parseable P-256
/// certificate. Group membership is checked by each request handler, so an
/// unknown device can do nothing except present a valid one-time `pair` token.
#[derive(Debug)]
struct AnyP256ClientVerifier {
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for AnyP256ClientVerifier {
    fn root_hint_subjects(&self) -> &[RustlsDn] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        cert_spki_and_point(end_entity.as_ref())
            .map(|_| ClientCertVerified::assertion())
            .map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))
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

/// Client-side verifier: strict SPKI pin plus real handshake-signature checks.
#[derive(Debug)]
struct PinnedServerVerifier {
    pin: String,
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let id = id_from_cert(end_entity.as_ref()).map_err(|_| {
            rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding)
        })?;
        if super::util::constant_time_eq(id.as_bytes(), self.pin.as_bytes()) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_identity_round_trips_and_signs() {
        let identity = Identity::generate_for_test().unwrap();
        assert!(is_lower_hex_64(identity.id()));
        assert_eq!(id_from_spki(identity.spki()).unwrap(), identity.id());
        assert_eq!(id_from_cert(identity.cert_der()).unwrap(), identity.id());
        let message = b"exact payload bytes";
        let signature = identity.sign(message).unwrap();
        assert!(identity.verify(message, &signature));
        assert!(!identity.verify(b"other", &signature));
        assert!(!identity.verify(message, &signature[..signature.len() - 1]));
    }

    #[test]
    fn spki_identity_is_derived_from_certificate() {
        let identity = Identity::generate_for_test().unwrap();
        let (spki, point) = cert_spki_and_point(identity.cert_der()).unwrap();
        assert_eq!(spki, identity.spki());
        let key = p256::PublicKey::from_public_key_der(&spki).unwrap();
        assert_eq!(key.to_sec1_point(false).as_bytes(), point.as_slice());
    }
}
