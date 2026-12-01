use crate::pairing_key;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rcgen::{generate_simple_self_signed, CertifiedKey};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::Arc,
};
use tokio_rustls::rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    ClientConfig, RootCertStore, ServerConfig,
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
    let (key, certificate) = code.trim().strip_prefix(PREFIX)?.split_once('.')?;
    Some((pairing_key(key)?, certificate_config(certificate)?))
}

pub fn certificate_config(certificate: &str) -> Option<Arc<ClientConfig>> {
    if certificate.len() > MAX_CERT_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let certificate = URL_SAFE_NO_PAD.decode(certificate).ok()?;
    if certificate.len() > MAX_CERT_BYTES {
        return None;
    }
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(certificate)).ok()?;
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Some(Arc::new(config))
}
