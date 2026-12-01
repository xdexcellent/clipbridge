use clipbridge::{direct::RelayIdentity, new_pairing, pairing_key, relay_token, socket_config};
use futures_util::{SinkExt, StreamExt};
use std::{
    env, io,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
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

async fn handle(stream: impl AsyncRead + AsyncWrite + Unpin, relay: Arc<Relay>) {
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

async fn run_listener(
    listener: TcpListener,
    relay: Arc<Relay>,
    tls: Option<TlsAcceptor>,
    capacity: Arc<tokio::sync::Semaphore>,
) -> io::Result<()> {
    loop {
        let (socket, _) = listener.accept().await?;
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
                        handle(stream, relay).await;
                    }
                } else {
                    handle(socket, relay).await;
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
            "usage: clipbridge-relay [--new-pair [identity] | --init-direct identity | --direct-pair identity]").into()),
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
    if let Some(address) = env::var_os("CLIPBRIDGE_DIRECT_LISTEN") {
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
        let tls = TlsAcceptor::from(RelayIdentity::read(&identity)?.server_config()?);
        let direct = TcpListener::bind(&address).await?;
        println!("ClipBridge TLS listening on {address}");
        tokio::try_join!(
            run_listener(listener, relay.clone(), None, capacity.clone()),
            run_listener(direct, relay, Some(tls), capacity)
        )?;
    } else {
        run_listener(listener, relay, None, capacity).await?;
    }
    Ok(())
}
