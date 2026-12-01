use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures_util::{SinkExt, StreamExt};
use hkdf::Hkdf;
use ring::{agreement, rand::SystemRandom};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::Sha256;
use std::{io, time::Duration};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{tungstenite::Message, WebSocketStream};

pub const PATH: &str = "/pair/v1";
pub const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Serialize, Deserialize)]
pub enum Request {
    Create { public: [u8; 32] },
    Join { pin: String, public: [u8; 32] },
}

#[derive(Serialize, Deserialize)]
pub enum Response {
    Pin(String),
    Paired { peer: [u8; 32], ticket: String },
    Failed(Failure),
}

#[derive(Serialize, Deserialize)]
pub enum Failure {
    Expired,
    Busy,
    Limited,
    Unavailable,
}

pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 6 && pin.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.encode_utf16().count() <= 32 && !name.chars().any(char::is_control)
}

pub fn keypair() -> io::Result<(agreement::EphemeralPrivateKey, [u8; 32])> {
    let private =
        agreement::EphemeralPrivateKey::generate(&agreement::X25519, &SystemRandom::new())
            .map_err(|_| io::Error::other("pairing key generation failed"))?;
    let public = private
        .compute_public_key()
        .map_err(|_| io::Error::other("pairing public key generation failed"))?;
    Ok((
        private,
        public.as_ref().try_into().expect("X25519 key size"),
    ))
}

pub fn shared_key(private: agreement::EphemeralPrivateKey, peer: [u8; 32]) -> io::Result<[u8; 32]> {
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, peer);
    agreement::agree_ephemeral(private, &peer, |secret| {
        let mut key = [0; 32];
        Hkdf::<Sha256>::new(Some(b"ClipBridge device pairing v1"), secret)
            .expand(b"clipboard and file transfer", &mut key)
            .expect("32-byte HKDF output");
        key
    })
    .map_err(|_| io::Error::other("invalid pairing public key"))
}

pub fn decode_ticket(ticket: &str) -> Option<([u8; 32], [u8; 32])> {
    let (room, signature) = ticket.split_once('.')?;
    let decode = |value: &str| -> Option<[u8; 32]> {
        if value.len() != 43 {
            return None;
        }
        URL_SAFE_NO_PAD.decode(value).ok()?.try_into().ok()
    };
    Some((decode(room)?, decode(signature)?))
}

pub async fn send<S: AsyncRead + AsyncWrite + Unpin, T: Serialize>(
    socket: &mut WebSocketStream<S>,
    value: &T,
) -> io::Result<()> {
    let message = Message::Text(serde_json::to_string(value)?.into());
    tokio::time::timeout(Duration::from_secs(5), socket.send(message))
        .await?
        .map_err(io::Error::other)
}

pub async fn receive<S: AsyncRead + AsyncWrite + Unpin, T: DeserializeOwned>(
    socket: &mut WebSocketStream<S>,
) -> io::Result<T> {
    while let Some(message) = socket.next().await {
        match message.map_err(io::Error::other)? {
            Message::Text(json) if json.len() <= 768 => return Ok(serde_json::from_str(&json)?),
            Message::Ping(payload) => {
                socket
                    .send(Message::Pong(payload))
                    .await
                    .map_err(io::Error::other)?;
            }
            Message::Pong(_) => {}
            _ => break,
        }
    }
    Err(io::Error::other("pairing connection closed"))
}
