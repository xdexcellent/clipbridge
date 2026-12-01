use aes_gcm_siv::{
    aead::{Aead, KeyInit},
    Aes256GcmSiv, Nonce,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub mod direct;
pub mod pairing;

pub const TEXT_MAX: usize = 64 * 1024;
pub const CHUNK: usize = 64 * 1024;
pub const FRAME_MAX: usize = CHUNK + 1024;
pub const IMAGE_MAX: u64 = 16 * 1024 * 1024;
pub const FILE_MAX: u64 = 4 * 1024 * 1024 * 1024;
pub const TEXT: u8 = 1;
pub const ACK: u8 = 2;
pub const IMAGE_BEGIN: u8 = 3;
pub const FILE_BEGIN: u8 = 4;
pub const CHUNK_DATA: u8 = 5;
pub const FINISH: u8 = 6;
pub const ACCEPT: u8 = 7;
pub const REJECT: u8 = 8;
pub const FILE_DONE: u8 = 9;
pub const DEVICE_NAME: u8 = 10;

pub fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(16 * 1024)
        .write_buffer_size(0)
        .max_write_buffer_size(FRAME_MAX * 2)
        .max_message_size(Some(FRAME_MAX))
        .max_frame_size(Some(FRAME_MAX))
}

pub fn pairing_key(value: &str) -> Option<[u8; 32]> {
    URL_SAFE_NO_PAD.decode(value.trim()).ok()?.try_into().ok()
}

pub fn new_pairing() -> String {
    let mut key = [0; 32];
    OsRng.fill_bytes(&mut key);
    URL_SAFE_NO_PAD.encode(key)
}

pub fn encode_key(key: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(key)
}

fn derive(key: &[u8; 32], purpose: &[u8]) -> [u8; 32] {
    let mut output = [0; 32];
    Hkdf::<Sha256>::new(Some(b"ClipBridge v1"), key)
        .expand(purpose, &mut output)
        .expect("32-byte HKDF output");
    output
}

pub fn relay_token(key: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(derive(key, b"relay authentication"))
}

pub struct Crypto {
    send: Aes256GcmSiv,
    receive: Aes256GcmSiv,
}

impl Crypto {
    pub fn new(key: &[u8; 32], slot: usize, bulk: bool) -> Self {
        let purpose: [&[u8]; 4] = [b"control A", b"control B", b"bulk A", b"bulk B"];
        let lane = usize::from(bulk) * 2;
        Self {
            send: Aes256GcmSiv::new((&derive(key, purpose[lane + slot])).into()),
            receive: Aes256GcmSiv::new((&derive(key, purpose[lane + (1 - slot)])).into()),
        }
    }

    pub fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        let mut nonce = [0; 12];
        OsRng.fill_bytes(&mut nonce);
        let encrypted = self.send.encrypt(Nonce::from_slice(&nonce), plain).ok()?;
        let mut frame = Vec::with_capacity(12 + encrypted.len());
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&encrypted);
        Some(frame)
    }

    pub fn open(&self, frame: &[u8]) -> Option<Vec<u8>> {
        let nonce = frame.get(..12)?;
        self.receive
            .decrypt(Nonce::from_slice(nonce), frame.get(12..)?)
            .ok()
    }
}

pub fn packet(kind: u8, id: u64, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(9 + payload.len());
    frame.push(kind);
    frame.extend_from_slice(&id.to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

pub fn unpack(frame: &[u8]) -> Option<(u8, u64, &[u8])> {
    Some((
        *frame.first()?,
        u64::from_le_bytes(frame.get(1..9)?.try_into().ok()?),
        frame.get(9..)?,
    ))
}
