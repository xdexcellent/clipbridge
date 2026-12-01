use clipbridge::{
    encode_key,
    pairing::{self, Failure, Request, Response},
};
use futures_util::{SinkExt, StreamExt};
use rand::{rngs::OsRng, Rng, RngCore};
use ring::hmac;
use std::{collections::HashMap, net::IpAddr, sync::Mutex, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::oneshot,
    time::{self, Instant},
};
use tokio_tungstenite::{tungstenite::Message, WebSocketStream};

const MAX_INVITES: usize = 8;
const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);

struct Invite {
    public: [u8; 32],
    expires: Instant,
    partner: oneshot::Sender<Response>,
}

struct Attempts {
    reset: Instant,
    total: usize,
    by_ip: HashMap<IpAddr, usize>,
}

pub struct Pairing {
    signer: hmac::Key,
    invites: Mutex<HashMap<String, Invite>>,
    attempts: Mutex<Attempts>,
}

impl Pairing {
    pub fn new(signer: hmac::Key) -> Self {
        Self {
            signer,
            invites: Mutex::new(HashMap::new()),
            attempts: Mutex::new(Attempts {
                reset: Instant::now() + ATTEMPT_WINDOW,
                total: 0,
                by_ip: HashMap::new(),
            }),
        }
    }

    fn allow_join(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut attempts = self.attempts.lock().expect("attempt lock");
        if now >= attempts.reset {
            attempts.reset = now + ATTEMPT_WINDOW;
            attempts.total = 0;
            attempts.by_ip.clear();
        }
        if attempts.total >= 50 {
            return false;
        }
        let count = attempts.by_ip.entry(ip).or_default();
        if *count >= 8 {
            return false;
        }
        *count += 1;
        attempts.total += 1;
        true
    }

    fn invite(&self, public: [u8; 32]) -> Option<(String, oneshot::Receiver<Response>)> {
        let mut invites = self.invites.lock().expect("invite lock");
        let now = Instant::now();
        invites.retain(|_, invite| invite.expires > now && !invite.partner.is_closed());
        if invites.len() >= MAX_INVITES {
            return None;
        }
        let pin = loop {
            let pin = format!("{:06}", OsRng.gen_range(0..1_000_000));
            if !invites.contains_key(&pin) {
                break pin;
            }
        };
        let (partner, result) = oneshot::channel();
        invites.insert(
            pin.clone(),
            Invite {
                public,
                expires: now + pairing::LIFETIME,
                partner,
            },
        );
        Some((pin, result))
    }

    fn ticket(&self, room: &[u8; 32], slot: usize) -> String {
        let signature = hmac::sign(&self.signer, &ticket_message(room, slot));
        format!(
            "{}.{}",
            encode_key(room),
            encode_key(signature.as_ref().try_into().expect("SHA-256 tag size"))
        )
    }

    pub fn authenticate(&self, ticket: &str, slot: usize) -> Option<[u8; 32]> {
        let (room, signature) = pairing::decode_ticket(ticket)?;
        hmac::verify(&self.signer, &ticket_message(&room, slot), &signature).ok()?;
        Some(room)
    }

    fn join(&self, ip: IpAddr, pin: &str, public: [u8; 32]) -> Response {
        if !self.allow_join(ip) {
            return Response::Failed(Failure::Limited);
        }
        if !pairing::valid_pin(pin) || public == [0; 32] {
            return Response::Failed(Failure::Expired);
        }
        let invite = self
            .invites
            .lock()
            .expect("invite lock")
            .remove(pin)
            .filter(|invite| invite.expires > Instant::now());
        let Some(invite) = invite else {
            return Response::Failed(Failure::Expired);
        };
        let mut room = [0; 32];
        OsRng.fill_bytes(&mut room);
        if invite
            .partner
            .send(Response::Paired {
                peer: public,
                ticket: self.ticket(&room, 0),
            })
            .is_err()
        {
            return Response::Failed(Failure::Expired);
        }
        Response::Paired {
            peer: invite.public,
            ticket: self.ticket(&room, 1),
        }
    }

    pub async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        mut socket: WebSocketStream<S>,
        ip: IpAddr,
    ) {
        let Ok(Ok(request)) =
            time::timeout(Duration::from_secs(5), pairing::receive(&mut socket)).await
        else {
            return;
        };
        let response = match request {
            Request::Join { pin, public } => self.join(ip, &pin, public),
            Request::Create { public } if public != [0; 32] => {
                let Some((pin, mut partner)) = self.invite(public) else {
                    let _ = pairing::send(&mut socket, &Response::Failed(Failure::Busy)).await;
                    return;
                };
                if pairing::send(&mut socket, &Response::Pin(pin))
                    .await
                    .is_err()
                {
                    return;
                }
                let deadline = time::sleep(pairing::LIFETIME);
                tokio::pin!(deadline);
                let mut heartbeat = time::interval_at(
                    Instant::now() + Duration::from_secs(20),
                    Duration::from_secs(20),
                );
                loop {
                    tokio::select! {
                        result = &mut partner => {
                            break result.unwrap_or(Response::Failed(Failure::Expired));
                        }
                        _ = &mut deadline => break Response::Failed(Failure::Expired),
                        _ = heartbeat.tick() => {
                            if time::timeout(Duration::from_secs(5), socket.send(Message::Ping(Default::default())))
                                .await.map_or(true, |result| result.is_err())
                            {
                                return;
                            }
                        }
                        frame = socket.next() => match frame {
                            Some(Ok(Message::Ping(payload))) => {
                                if time::timeout(Duration::from_secs(5), socket.send(Message::Pong(payload)))
                                    .await.map_or(true, |result| result.is_err())
                                {
                                    return;
                                }
                            }
                            Some(Ok(Message::Pong(_))) => {}
                            _ => return,
                        }
                    }
                }
            }
            _ => Response::Failed(Failure::Unavailable),
        };
        let _ = pairing::send(&mut socket, &response).await;
    }
}

fn ticket_message(room: &[u8; 32], slot: usize) -> [u8; 33] {
    let mut message = [0; 33];
    message[..32].copy_from_slice(room);
    message[32] = slot as u8;
    message
}
