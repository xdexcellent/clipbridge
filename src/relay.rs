use clipbridge::{
    direct::RelayIdentity, new_pairing, pairing, pairing_key, relay_token, socket_config,
};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::HashMap,
    env, io,
    net::IpAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
mod relay_pair;
use relay_pair::Pairing;
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpListener,
    sync::mpsc,
    time::{self, Instant},
};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::{
    accept_hdr_async_with_config,
    tungstenite::{
        handshake::server::{ErrorResponse, Request, Response},
        http::StatusCode,
        Bytes, Message,
    },
};

type Tx = mpsc::Sender<Bytes>;
type Room = Option<[u8; 32]>;

struct Relay {
    token: String,
    pairing: Option<Pairing>,
    sockets: Mutex<HashMap<Room, [Option<Tx>; 4]>>,
    next_bulk: Mutex<Instant>,
    bulk_bps: u64,
}

fn reject(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}

impl Relay {
    fn route(&self, request: &Request, direct: bool) -> Option<(Room, usize)> {
        let supplied = request
            .headers()
            .get("authorization")?
            .as_bytes()
            .strip_prefix(b"Bearer ")?;
        let index = match request.uri().path() {
            "/sync/A" => 0,
            "/sync/B" => 1,
            "/bulk/A" => 2,
            "/bulk/B" => 3,
            _ => return None,
        };
        if bool::from(self.token.as_bytes().ct_eq(supplied)) {
            return Some((None, index));
        }
        let pairing = self.pairing.as_ref().filter(|_| direct)?;
        let room = pairing.authenticate(std::str::from_utf8(supplied).ok()?, index % 2)?;
        Some((Some(room), index))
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
    room: Room,
    index: usize,
}

impl Drop for SocketLease {
    fn drop(&mut self) {
        let mut rooms = self.relay.sockets.lock().expect("socket lock");
        if let Some(sockets) = rooms.get_mut(&self.room) {
            sockets[self.index] = None;
            if sockets.iter().all(Option::is_none) {
                rooms.remove(&self.room);
            }
        }
    }
}

async fn handle(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    relay: Arc<Relay>,
    direct: bool,
    ip: IpAddr,
) {
    let (tx, mut rx) = mpsc::channel::<Bytes>(4);
    let mut lease = None;
    let mut pair_request = false;
    let handshake = accept_hdr_async_with_config(
        stream,
        |request: &Request, mut response: Response| {
            if request.uri().query().is_some() {
                return Err(reject(StatusCode::UNAUTHORIZED));
            }
            if direct && request.uri().path() == pairing::PATH && relay.pairing.is_some() {
                pair_request = true;
                return Ok(response);
            }
            let (room, index) = relay
                .route(request, direct)
                .ok_or_else(|| reject(StatusCode::UNAUTHORIZED))?;
            let mut rooms = relay.sockets.lock().expect("socket lock");
            let sockets = rooms.entry(room).or_default();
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
                room,
                index,
            });
            Ok(response)
        },
        Some(socket_config()),
    );
    let Ok(Ok(socket)) = time::timeout(Duration::from_secs(5), handshake).await else {
        return;
    };
    if pair_request {
        relay
            .pairing
            .as_ref()
            .expect("direct pairing")
            .serve(socket, ip)
            .await;
        return;
    }
    let lease = lease.as_ref().expect("accepted socket");
    let (room, index) = (lease.room, lease.index);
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
                    let destination = relay
                        .sockets
                        .lock()
                        .expect("socket lock")
                        .get(&room)
                        .and_then(|sockets| sockets[index ^ 1].clone());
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

async fn run_listener(
    listener: TcpListener,
    relay: Arc<Relay>,
    tls: Option<TlsAcceptor>,
    capacity: Arc<tokio::sync::Semaphore>,
) -> io::Result<()> {
    loop {
        let (socket, peer) = listener.accept().await?;
        if let Ok(permit) = capacity.clone().try_acquire_owned() {
            let relay = relay.clone();
            let tls = tls.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let _ = socket.set_nodelay(true);
                if let Some(acceptor) = tls {
                    if let Ok(Ok(stream)) =
                        time::timeout(Duration::from_secs(5), acceptor.accept(socket)).await
                    {
                        handle(stream, relay, true, peer.ip()).await;
                    }
                } else {
                    handle(socket, relay, false, peer.ip()).await;
                }
            });
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [command, path] if command == "--init-direct" => {
            RelayIdentity::create(Path::new(path))?;
            return Ok(());
        }
        [command, path] if command == "--direct-pair" => {
            let mut code = String::new();
            io::stdin().read_line(&mut code)?;
            println!("{}", RelayIdentity::read(Path::new(path))?.pairing_code(&code)?);
            return Ok(());
        }
        [command, path] if command == "--direct-cert" => {
            println!("{}", RelayIdentity::read(Path::new(path))?.public_certificate());
            return Ok(());
        }
        [command, path] if command == "--direct-fingerprint" => {
            println!("{}", RelayIdentity::read(Path::new(path))?.fingerprint());
            return Ok(());
        }
        [command, ..] if command == "--new-pair" && args.len() <= 2 => {
            let key = new_pairing();
            let code = if let Some(path) = args.get(1) {
                RelayIdentity::read(Path::new(path))?.pairing_code(&key)?
            } else {
                key.clone()
            };
            println!("Pairing code (clients only): {code}");
            println!("CLIPBRIDGE_TOKEN={}", relay_token(&pairing_key(&key).expect("generated key")));
            return Ok(());
        }
        [] => {}
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput,
            "usage: clipbridge-relay [--new-pair [identity] | --init-direct identity | --direct-pair identity | --direct-cert identity | --direct-fingerprint identity]").into()),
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
    let direct = if let Some(address) = env::var_os("CLIPBRIDGE_DIRECT_LISTEN") {
        let address = address
            .into_string()
            .map_err(|_| io::Error::other("invalid direct listen address"))?;
        let identity = env::var_os("CLIPBRIDGE_DIRECT_IDENTITY")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                env::var_os("CREDENTIALS_DIRECTORY")
                    .map(|directory| std::path::PathBuf::from(directory).join("clipbridge-direct"))
            })
            .ok_or_else(|| io::Error::other("direct listener requires a relay identity"))?;
        let identity = RelayIdentity::read(&identity)?;
        let pairing = Pairing::new(identity.pairing_signer());
        let tls = TlsAcceptor::from(identity.server_config()?);
        let direct = TcpListener::bind(&address).await?;
        println!("ClipBridge TLS listening on {address}");
        Some((direct, tls, pairing))
    } else {
        None
    };
    let (direct, pairing) = match direct {
        Some((listener, tls, pairing)) => (Some((listener, tls)), Some(pairing)),
        None => (None, None),
    };
    let relay = Arc::new(Relay {
        token,
        pairing,
        sockets: Mutex::new(HashMap::new()),
        next_bulk: Mutex::new(Instant::now()),
        bulk_bps,
    });
    let capacity = Arc::new(tokio::sync::Semaphore::new(32));
    println!("ClipBridge listening on {listen}");
    if let Some((direct, tls)) = direct {
        tokio::try_join!(
            run_listener(listener, relay.clone(), None, capacity.clone()),
            run_listener(direct, relay, Some(tls), capacity)
        )?;
    } else {
        run_listener(listener, relay, None, capacity).await?;
    }
    Ok(())
}
