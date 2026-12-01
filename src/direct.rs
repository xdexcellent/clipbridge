use crate::pairing_key;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rcgen::{generate_simple_self_signed, CertifiedKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    net::SocketAddr,
    path::Path,
    sync::Arc,
};
use tokio::net::TcpStream;
use tokio_rustls::rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        WebPkiServerVerifier,
    },
    crypto::{
        ring::default_provider, verify_tls12_signature, verify_tls13_signature,
        WebPkiSupportedAlgorithms,
    },
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, ServerConfig,
    SignatureScheme,
};

pub const TLS_NAME: &str = "relay.clipbridge.invalid";
const PREFIX: &str = "CB2.";
const MAX_CERT_BYTES: usize = 512;

#[derive(Deserialize, Serialize)]
pub struct RelayIdentity {
    certificate: Vec<u8>,
    private_key: Vec<u8>,
}

impl RelayIdentity {
    pub fn create(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let CertifiedKey { cert, signing_key } =
            generate_simple_self_signed(vec![TLS_NAME.to_owned()])?;
        let identity = Self {
            certificate: cert.der().to_vec(),
            private_key: signing_key.serialize_der(),
        };
        let mut bytes = serde_json::to_vec(&identity)?;
        bytes.push(b'\n');
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        if let Err(error) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(error.into());
        }
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    pub fn public_certificate(&self) -> String {
        URL_SAFE_NO_PAD.encode(&self.certificate)
    }

    pub fn fingerprint(&self) -> String {
        fingerprint_bytes(&self.certificate)
    }

    pub fn pairing_signer(&self) -> ring::hmac::Key {
        let mut key = [0; 32];
        hkdf::Hkdf::<sha2::Sha256>::new(None, &self.private_key)
            .expand(b"ClipBridge relay pairing tickets v1", &mut key)
            .expect("32-byte HKDF output");
        ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key)
    }

    pub fn pairing_code(&self, code: &str) -> io::Result<String> {
        if pairing_key(code).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid existing pairing code",
            ));
        }
        Ok(format!(
            "{PREFIX}{}.{}",
            code.trim(),
            URL_SAFE_NO_PAD.encode(&self.certificate)
        ))
    }

    pub fn server_config(self) -> Result<Arc<ServerConfig>, tokio_rustls::rustls::Error> {
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(self.certificate)],
                PrivatePkcs8KeyDer::from(self.private_key).into(),
            )?;
        Ok(Arc::new(config))
    }
}

pub fn client_config(code: &str) -> Option<([u8; 32], Arc<ClientConfig>)> {
    let (key, certificate) = split_code(code)?;
    Some((pairing_key(key)?, certificate_config(certificate)?))
}

pub fn split_code(code: &str) -> Option<(&str, &str)> {
    code.trim().strip_prefix(PREFIX)?.split_once('.')
}

pub fn certificate_config(certificate: &str) -> Option<Arc<ClientConfig>> {
    let certificate = decode_certificate(certificate)?;
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(certificate)).ok()?;
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Some(Arc::new(config))
}

fn decode_certificate(certificate: &str) -> Option<Vec<u8>> {
    if certificate.len() > MAX_CERT_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let certificate = URL_SAFE_NO_PAD.decode(certificate).ok()?;
    if certificate.len() > MAX_CERT_BYTES {
        return None;
    }
    Some(certificate)
}

pub fn fingerprint(certificate: &str) -> Option<String> {
    Some(fingerprint_bytes(&decode_certificate(certificate)?))
}

fn fingerprint_bytes(certificate: &[u8]) -> String {
    format!("{:x}", Sha256::digest(certificate))
}

// This connection only reads the relay certificate. No pairing or sync data
// may be sent until the user verifies the fingerprint and we reconnect pinned.
pub async fn probe_certificate(address: SocketAddr) -> io::Result<String> {
    let algorithms = default_provider().signature_verification_algorithms;
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(RelayCertificateProbe(algorithms)))
        .with_no_client_auth();
    let socket = TcpStream::connect(address).await?;
    socket.set_nodelay(true)?;
    let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(
            ServerName::try_from(TLS_NAME).expect("static TLS name"),
            socket,
        )
        .await?;
    let certificate = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|certificates| certificates.first())
        .ok_or_else(|| io::Error::other("relay did not provide a certificate"))?;
    Ok(URL_SAFE_NO_PAD.encode(certificate))
}

#[derive(Debug)]
struct RelayCertificateProbe(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for RelayCertificateProbe {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if !intermediates.is_empty() || certificate.len() > MAX_CERT_BYTES {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        let mut roots = RootCertStore::empty();
        roots.add(certificate.clone())?;
        let verifier = WebPkiServerVerifier::builder(Arc::new(roots))
            .build()
            .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?;
        verifier.verify_server_cert(certificate, intermediates, server_name, ocsp, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, certificate, signature, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, certificate, signature, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}
