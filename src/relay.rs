use clipbridge::{new_pairing, pairing_key, relay_token, socket_config};
use futures_util::{SinkExt, StreamExt};
use std::{
    env, io,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{self, Instant},
};
use tokio_tungstenite::{
    accept_hdr_async_with_config,
    tungstenite::{
        handshake::server::{ErrorResponse, Request, Response},
        http::StatusCode,
        Bytes, Message,
    },
};

type Tx = mpsc::Sender<Bytes>;

struct Relay {
    token: String,
    sockets: Mutex<[Option<Tx>; 4]>,
    next_bulk: Mutex<Instant>,
    bulk_bps: u64,
}

fn reject(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}

impl Relay {
    fn route(&self, request: &Request) -> Option<usize> {
        let supplied = request
            .headers()
            .get("authorization")?
            .as_bytes()
            .strip_prefix(b"Bearer ")?;
        if !bool::from(self.token.as_bytes().ct_eq(supplied)) || request.uri().query().is_some() {
            return None;
        }
        match request.uri().path() {
            "/sync/A" => Some(0),
            "/sync/B" => Some(1),
            "/bulk/A" => Some(2),
            "/bulk/B" => Some(3),
            _ => None,
        }
    }

    async fn pace(&self, bytes: usize) {
        if self.bulk_bps == 0 {
            return;
        }
        let until = {
            let mut next = self.next_bulk.lock().expect("rate lock");
            let span = Duration::from_secs_f64(bytes as f64 * 8.0 / self.bulk_bps as f64);
            *next = (*next).max(Instant::now()) + span;
            *next
        };
        time::sleep_until(until).await;
    }
}

struct SocketLease {
    relay: Arc<Relay>,
    index: usize,
}

impl Drop for SocketLease {
    fn drop(&mut self) {
        self.relay.sockets.lock().expect("socket lock")[self.index] = None;
    }
}

async fn handle(stream: TcpStream, relay: Arc<Relay>) {
    let _ = stream.set_nodelay(true);
    let (tx, mut rx) = mpsc::channel::<Bytes>(4);
    let mut lease = None;
    let handshake = accept_hdr_async_with_config(
        stream,
        |request: &Request, mut response: Response| {
            let index = relay
                .route(request)
                .ok_or_else(|| reject(StatusCode::UNAUTHORIZED))?;
            let mut sockets = relay.sockets.lock().expect("socket lock");
            if sockets[index].is_some() {
                return Err(reject(StatusCode::CONFLICT));
            }
            sockets[index] = Some(tx.clone());
            let online = sockets[index ^ 1].is_some();
            response.headers_mut().insert(
                "x-clipbridge-peer",
                if online { "1" } else { "0" }.parse().unwrap(),
            );
            lease = Some(SocketLease {
                relay: relay.clone(),
                index,
            });
            Ok(response)
        },
        Some(socket_config()),
    );
    let Ok(Ok(socket)) = time::timeout(Duration::from_secs(5), handshake).await else {
        return;
    };
    let index = lease.as_ref().expect("accepted socket").index;
    let (mut sink, mut source) = socket.split();
    let mut heartbeat = time::interval(Duration::from_secs(20));
    heartbeat.tick().await;
    let writer = async {
        loop {
            let message = tokio::select! {
                Some(frame) = rx.recv() => {
                    if index >= 2 { relay.pace(frame.len()).await; }
                    Message::Binary(frame)
                }
                _ = heartbeat.tick() => Message::Ping(Bytes::new()),
            };
            if time::timeout(Duration::from_secs(8), sink.send(message))
                .await
                .map_or(true, |result| result.is_err())
            {
                break;
            }
        }
    };
    let reader = async {
        while let Ok(Some(Ok(message))) =
            time::timeout(Duration::from_secs(55), source.next()).await
        {
            match message {
                Message::Binary(frame) => {
                    let destination = relay.sockets.lock().expect("socket lock")[index ^ 1].clone();
                    if let Some(destination) = destination {
                        if time::timeout(Duration::from_secs(12), destination.send(frame))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    };
    tokio::select! { _ = writer => {}, _ = reader => {} }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args().nth(1).as_deref() == Some("--new-pair") {
        let code = new_pairing();
        println!("Pairing code (clients only): {code}");
        println!(
            "CLIPBRIDGE_TOKEN={}",
            relay_token(&pairing_key(&code).expect("generated key"))
        );
        return Ok(());
    }
    let token = env::var("CLIPBRIDGE_TOKEN")?;
    if pairing_key(&token).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "CLIPBRIDGE_TOKEN must be generated with --new-pair",
        )
        .into());
    }
    let listen = env::var("CLIPBRIDGE_LISTEN").unwrap_or_else(|_| "127.0.0.1:8787".into());
    let bulk_bps = env::var("CLIPBRIDGE_BULK_BPS")
        .unwrap_or_else(|_| "3000000".into())
        .parse()?;
    let listener = TcpListener::bind(&listen).await?;
    let relay = Arc::new(Relay {
        token,
        sockets: Mutex::new(Default::default()),
        next_bulk: Mutex::new(Instant::now()),
        bulk_bps,
    });
    let capacity = Arc::new(tokio::sync::Semaphore::new(32));
    println!("ClipBridge listening on {listen}");
    loop {
        let (socket, _) = listener.accept().await?;
        if let Ok(permit) = capacity.clone().try_acquire_owned() {
            let relay = relay.clone();
            tokio::spawn(async move {
                let _permit = permit;
                handle(socket, relay).await;
            });
        }
    }
}
