use clipbridge::{
    pairing::{Failure, Request, Response},
    *,
};
use futures_util::{SinkExt, StreamExt};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::SocketAddr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{mpsc::SyncSender, Arc},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::mpsc,
    time::{self, Instant},
};
use tokio_rustls::rustls::ClientConfig;
use tokio_tungstenite::{
    client_async_tls_with_config, connect_async_with_config,
    tungstenite::{client::IntoClientRequest, http::HeaderValue, Bytes, Message},
    Connector,
};
use windows_sys::Win32::{
    Foundation::HWND,
    Storage::FileSystem::MoveFileExW,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub const NETWORK_EVENT: u32 = WM_APP + 2;

#[derive(Clone, Copy)]
pub enum ControlState {
    Connecting,
    Connected,
    Retrying,
}

pub enum Event {
    ControlState(ControlState),
    Status(&'static str),
    PeerName(String),
    Pairing {
        id: u64,
        update: PairUpdate,
    },
    Text {
        id: u64,
        sequence: u32,
        data: Vec<u8>,
    },
    Image {
        sequence: u32,
        data: Vec<u8>,
    },
    Offer {
        id: u64,
        name: String,
        size: u64,
    },
    Received(String),
    Delivered {
        id: u64,
    },
}

#[derive(Clone)]
pub struct Notify {
    pub tx: SyncSender<Event>,
    pub window: usize,
}

impl Notify {
    fn send(&self, event: Event) {
        if self.tx.try_send(event).is_ok() {
            unsafe {
                PostMessageW(self.window as HWND, NETWORK_EVENT, 0, 0);
            }
        }
    }
}

pub enum Bulk {
    Image(Vec<u8>),
    File(PathBuf),
    Accept(u64, PathBuf),
    Reject(u64),
}

pub struct Network {
    pub control: mpsc::Sender<Vec<u8>>,
    pub bulk: mpsc::Sender<Bulk>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for Network {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

pub enum Endpoint {
    WebSocket(String),
    Direct {
        address: SocketAddr,
        identity: Arc<ClientConfig>,
        ticket: Option<String>,
    },
}

pub fn endpoint(
    address: &str,
    code: &str,
    connection: Option<&Connection>,
) -> Option<(Endpoint, [u8; 32])> {
    if let Ok(address) = address.parse::<SocketAddr>() {
        if address.port() == 0 {
            return None;
        }
        let (key, identity, ticket) = if let Some(connection) = connection {
            pairing::decode_ticket(&connection.ticket)?;
            (
                pairing_key(code)?,
                direct::certificate_config(&connection.certificate)?,
                Some(connection.ticket.clone()),
            )
        } else {
            let (key, identity) = direct::client_config(code)?;
            (key, identity, None)
        };
        return Some((
            Endpoint::Direct {
                address,
                identity,
                ticket,
            },
            key,
        ));
    }
    let uri = address
        .parse::<tokio_tungstenite::tungstenite::http::Uri>()
        .ok()?;
    let host = uri.host()?;
    if uri.path() != "/" || uri.query().is_some() || address.contains('@') {
        return None;
    }
    match uri.scheme_str() {
        Some("wss") => {}
        Some("ws") if matches!(host, "127.0.0.1" | "localhost" | "[::1]") => {}
        _ => return None,
    }
    Some((Endpoint::WebSocket(address.to_owned()), pairing_key(code)?))
}

pub enum PairMode {
    Create,
    Join(String),
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct Connection {
    pub certificate: String,
    pub ticket: String,
}

pub enum PairUpdate {
    Pin(String),
    ConfirmRelay {
        address: SocketAddr,
        fingerprint: String,
        decision: tokio::sync::oneshot::Sender<bool>,
    },
    Paired {
        address: String,
        code: String,
        slot: usize,
        connection: Connection,
    },
    Failed(&'static str),
}

pub struct PairJob {
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Drop for PairJob {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
    }
}

pub fn pair(
    address: SocketAddr,
    certificate: Option<String>,
    mode: PairMode,
    id: u64,
    notify: Notify,
) -> PairJob {
    let (cancel, done) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let send = |update| notify.send(Event::Pairing { id, update });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let Ok(runtime) = runtime else {
            send(PairUpdate::Failed("网络初始化失败。"));
            return;
        };
        runtime.block_on(async {
            tokio::select! {
                result = pair_session(address, certificate, mode, &send) => {
                    send(result.unwrap_or_else(PairUpdate::Failed));
                }
                _ = done => {}
            }
        });
    });
    PairJob {
        cancel: Some(cancel),
    }
}

async fn pair_session(
    address: SocketAddr,
    certificate: Option<String>,
    mode: PairMode,
    notify: impl Fn(PairUpdate),
) -> Result<PairUpdate, &'static str> {
    const NETWORK_ERROR: &str = "中转连接失败，请检查地址和服务器状态。";
    let certificate = if let Some(certificate) = certificate {
        certificate
    } else {
        let certificate = time::timeout(Duration::from_secs(8), direct::probe_certificate(address))
            .await
            .map_err(|_| NETWORK_ERROR)?
            .map_err(|_| NETWORK_ERROR)?;
        let fingerprint = direct::fingerprint(&certificate).ok_or("无法读取中转证书指纹。")?;
        let (decision, accepted) = tokio::sync::oneshot::channel();
        notify(PairUpdate::ConfirmRelay {
            address,
            fingerprint,
            decision,
        });
        if !time::timeout(Duration::from_secs(180), accepted)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false)
        {
            return Err("已取消中转验证。");
        }
        certificate
    };
    let identity = direct::certificate_config(&certificate).ok_or("中转证书无效。")?;
    let url = format!("wss://{}{}", direct::TLS_NAME, pairing::PATH);
    let mut socket = time::timeout(Duration::from_secs(8), async {
        let stream = TcpStream::connect(address).await?;
        stream.set_nodelay(true)?;
        client_async_tls_with_config(
            url,
            stream,
            Some(socket_config()),
            Some(Connector::Rustls(identity)),
        )
        .await
    })
    .await
    .map_err(|_| NETWORK_ERROR)?
    .map_err(|_| NETWORK_ERROR)?
    .0;
    let (private, public) = pairing::keypair().map_err(|_| "无法生成配对密钥。")?;
    let (slot, request) = match mode {
        PairMode::Create => (0, Request::Create { public }),
        PairMode::Join(pin) => (1, Request::Join { public, pin }),
    };
    pairing::send(&mut socket, &request)
        .await
        .map_err(|_| NETWORK_ERROR)?;
    let mut response = time::timeout(Duration::from_secs(8), pairing::receive(&mut socket))
        .await
        .map_err(|_| NETWORK_ERROR)?
        .map_err(|_| NETWORK_ERROR)?;
    if let Response::Pin(pin) = response {
        if slot != 0 || !pairing::valid_pin(&pin) {
            return Err(NETWORK_ERROR);
        }
        notify(PairUpdate::Pin(pin));
        response = time::timeout(
            pairing::LIFETIME + Duration::from_secs(5),
            pairing::receive(&mut socket),
        )
        .await
        .map_err(|_| "配对码已过期，请重新生成。")?
        .map_err(|_| NETWORK_ERROR)?;
    }
    match response {
        Response::Paired { peer, ticket } if pairing::decode_ticket(&ticket).is_some() => {
            let key = pairing::shared_key(private, peer).map_err(|_| "设备配对失败，请重试。")?;
            Ok(PairUpdate::Paired {
                address: address.to_string(),
                code: encode_key(&key),
                slot,
                connection: Connection {
                    certificate,
                    ticket,
                },
            })
        }
        Response::Failed(Failure::Expired) => Err("配对码无效或已过期，请重新生成。"),
        Response::Failed(Failure::Busy) => Err("配对服务繁忙，请稍后重试。"),
        Response::Failed(Failure::Limited) => Err("尝试次数过多，请等一分钟再试。"),
        _ => Err(NETWORK_ERROR),
    }
}

pub fn start(
    endpoint: Endpoint,
    key: [u8; 32],
    slot: usize,
    device_name: String,
    notify: Notify,
) -> Network {
    let (control, control_rx) = mpsc::channel(8);
    let (bulk, bulk_rx) = mpsc::channel(2);
    let (shutdown, done) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let Ok(runtime) = runtime else {
            notify.send(Event::Status("网络初始化失败"));
            return;
        };
        runtime.block_on(async move {
            let settings = Arc::new(Settings {
                endpoint,
                key,
                slot,
                device_name,
                notify,
            });
            tokio::select! {
                _ = run_control(settings.clone(), control_rx) => {},
                _ = run_bulk(settings, bulk_rx) => {},
                _ = done => {},
            }
        });
    });
    Network {
        control,
        bulk,
        shutdown: Some(shutdown),
    }
}

struct Settings {
    endpoint: Endpoint,
    key: [u8; 32],
    slot: usize,
    device_name: String,
    notify: Notify,
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(settings: &Settings, lane: &str) -> Option<Socket> {
    let slot = if settings.slot == 0 { "A" } else { "B" };
    let url = match &settings.endpoint {
        Endpoint::WebSocket(url) => format!("{url}/{lane}/{slot}"),
        Endpoint::Direct { .. } => format!("wss://{}/{lane}/{slot}", direct::TLS_NAME),
    };
    let mut request = url.into_client_request().ok()?;
    let bearer = match &settings.endpoint {
        Endpoint::Direct {
            ticket: Some(ticket),
            ..
        } => ticket.clone(),
        _ => relay_token(&settings.key),
    };
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {bearer}")).ok()?,
    );
    let handshake = async {
        match &settings.endpoint {
            Endpoint::WebSocket(_) => {
                connect_async_with_config(request, Some(socket_config()), true).await
            }
            Endpoint::Direct {
                address, identity, ..
            } => {
                let stream = TcpStream::connect(address).await?;
                stream.set_nodelay(true)?;
                client_async_tls_with_config(
                    request,
                    stream,
                    Some(socket_config()),
                    Some(Connector::Rustls(identity.clone())),
                )
                .await
            }
        }
    };
    let (socket, _) = time::timeout(Duration::from_secs(8), handshake)
        .await
        .ok()?
        .ok()?;
    Some(socket)
}

async fn send(socket: &mut Socket, crypto: &Crypto, message: &[u8]) -> io::Result<()> {
    let encrypted = crypto
        .seal(message)
        .ok_or_else(|| io::Error::other("encryption failed"))?;
    send_ws(socket, Message::Binary(encrypted.into())).await
}

async fn send_ws(socket: &mut Socket, message: Message) -> io::Result<()> {
    time::timeout(Duration::from_secs(10), socket.send(message))
        .await?
        .map_err(io::Error::other)
}

async fn run_control(settings: Arc<Settings>, mut commands: mpsc::Receiver<Vec<u8>>) {
    let crypto = Crypto::new(&settings.key, settings.slot, false);
    loop {
        settings
            .notify
            .send(Event::ControlState(ControlState::Connecting));
        let socket = connect(&settings, "sync").await;
        while commands.try_recv().is_ok() {}
        if let Some(mut socket) = socket {
            settings
                .notify
                .send(Event::ControlState(ControlState::Connected));
            let _ = control_session(&mut socket, &crypto, &mut commands, &settings).await;
        }
        settings
            .notify
            .send(Event::ControlState(ControlState::Retrying));
        time::sleep(Duration::from_secs(3)).await;
    }
}

async fn control_session(
    socket: &mut Socket,
    crypto: &Crypto,
    commands: &mut mpsc::Receiver<Vec<u8>>,
    settings: &Settings,
) -> io::Result<()> {
    let notify = &settings.notify;
    let name = settings.device_name.as_bytes();
    send(socket, crypto, &packet(DEVICE_NAME, 0, name)).await?;
    let mut heartbeat = time::interval(Duration::from_secs(20));
    let mut last = Instant::now();
    loop {
        tokio::select! {
            message = commands.recv() => {
                let Some(message) = message else { return Ok(()) };
                send(socket, crypto, &message).await?;
            }
            message = socket.next() => {
                last = Instant::now();
                match message {
                    Some(Ok(Message::Binary(frame))) => {
                        if let Some(plain) = crypto.open(&frame) {
                            match unpack(&plain) {
                                Some((TEXT, id, data)) if data.len() <= TEXT_MAX && std::str::from_utf8(data).is_ok() => {
                                    notify.send(Event::Text {id, sequence: clipboard_sequence(), data: data.to_vec()});
                                }
                                Some((ACK, id, [])) => notify.send(Event::Delivered { id }),
                                Some((DEVICE_NAME, id @ (0 | 1), data)) => {
                                    if let Ok(peer) = std::str::from_utf8(data) {
                                        if pairing::valid_name(peer) {
                                            notify.send(Event::PeerName(peer.to_owned()));
                                            if id == 0 {
                                                send(socket, crypto, &packet(DEVICE_NAME, 1, name)).await?;
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => send_ws(socket, Message::Pong(payload)).await?,
                    Some(Ok(Message::Pong(_))) => {}
                    _ => return Ok(()),
                }
            }
            _ = heartbeat.tick() => {
                if last.elapsed() > Duration::from_secs(50) { return Ok(()); }
                send_ws(socket, Message::Ping(Bytes::new())).await?;
            }
        }
    }
}

fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

enum Reader {
    Image(std::io::Cursor<Vec<u8>>),
    File(File),
}

impl Read for Reader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Image(reader) => reader.read(output),
            Self::File(reader) => reader.read(output),
        }
    }
}

struct Upload {
    id: u64,
    remaining: u64,
    reader: Reader,
    hasher: Sha256,
}

struct FileOffer {
    id: u64,
    name: String,
    remaining: u64,
}

struct PartialFile {
    file: Option<File>,
    temp: PathBuf,
    target: PathBuf,
}

impl PartialFile {
    fn new(target: PathBuf, id: u64) -> io::Result<Self> {
        let temp = target.with_extension(format!("clipbridge-{id:016x}.part"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        Ok(Self {
            file: Some(file),
            temp,
            target,
        })
    }

    fn finish(mut self) -> io::Result<String> {
        if let Some(file) = self.file.take() {
            file.sync_all()?;
        }
        let source: Vec<u16> = self.temp.as_os_str().encode_wide().chain([0]).collect();
        let target: Vec<u16> = self.target.as_os_str().encode_wide().chain([0]).collect();
        if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(self.target.to_string_lossy().into_owned())
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.temp);
    }
}

enum Download {
    Image {
        id: u64,
        size: usize,
        sequence: u32,
        data: Vec<u8>,
    },
    File {
        id: u64,
        remaining: u64,
        partial: PartialFile,
        hasher: Sha256,
    },
}

struct BulkSession {
    outgoing: Option<Upload>,
    pending: Option<(Upload, Instant)>,
    offer: Option<FileOffer>,
    incoming: Option<Download>,
    awaiting_receipt: Option<u64>,
    last_activity: Instant,
}

async fn run_bulk(settings: Arc<Settings>, mut commands: mpsc::Receiver<Bulk>) {
    let crypto = Crypto::new(&settings.key, settings.slot, true);
    loop {
        let socket = connect(&settings, "bulk").await;
        while commands.try_recv().is_ok() {
            settings
                .notify
                .send(Event::Status("传输连接未就绪，请重试"));
        }
        if let Some(mut socket) = socket {
            let result = bulk_session(&mut socket, &crypto, &mut commands, &settings.notify).await;
            if result.is_err() {
                settings
                    .notify
                    .send(Event::Status("图片或文件传输连接已断开"));
            }
        }
        time::sleep(Duration::from_secs(3)).await;
    }
}

async fn bulk_session(
    socket: &mut Socket,
    crypto: &Crypto,
    commands: &mut mpsc::Receiver<Bulk>,
    notify: &Notify,
) -> io::Result<()> {
    let mut state = BulkSession {
        outgoing: None,
        pending: None,
        offer: None,
        incoming: None,
        awaiting_receipt: None,
        last_activity: Instant::now(),
    };
    let mut heartbeat = time::interval(Duration::from_secs(20));
    let mut tick = time::interval(Duration::from_millis(5));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            message = socket.next() => {
                state.last_activity = Instant::now();
                match message {
                    Some(Ok(Message::Binary(frame))) => {
                        if let Some(plain) = crypto.open(&frame) {
                            if let Some((kind, id, data)) = unpack(&plain) {
                                if let Some(reply) = state.receive(kind, id, data, notify)? {
                                    send(socket, crypto, &reply).await?;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => send_ws(socket, Message::Pong(payload)).await?,
                    Some(Ok(Message::Pong(_))) => {}
                    _ => return Ok(()),
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return Ok(()) };
                if let Some(frame) = state.command(command, notify) {
                    send(socket, crypto, &frame).await?;
                }
            }
            _ = tick.tick(), if state.outgoing.is_some() => {
                if let Some(upload) = &mut state.outgoing {
                    if upload.remaining == 0 {
                        let hash = upload.hasher.clone().finalize();
                        send(socket, crypto, &packet(FINISH, upload.id, &hash)).await?;
                        if matches!(upload.reader, Reader::File(_)) {
                            state.awaiting_receipt = Some(upload.id);
                            notify.send(Event::Status("等待文件写盘回执"));
                        }
                        state.outgoing = None;
                    } else {
                        let size = upload.remaining.min(CHUNK as u64) as usize;
                        let mut data = vec![0; size];
                        upload.reader.read_exact(&mut data)?;
                        upload.hasher.update(&data);
                        upload.remaining -= size as u64;
                        send(socket, crypto, &packet(CHUNK_DATA, upload.id, &data)).await?;
                    }
                }
            }
            _ = heartbeat.tick() => {
                if state.last_activity.elapsed() > Duration::from_secs(50) { return Ok(()); }
                if state.pending.as_ref().is_some_and(|(_, start)| start.elapsed().as_secs() > 120) {
                    state.pending = None;
                    notify.send(Event::Status("文件等待接收超时"));
                }
                send_ws(socket, Message::Ping(Bytes::new())).await?;
            }
        }
    }
}

impl BulkSession {
    fn command(&mut self, command: Bulk, notify: &Notify) -> Option<Vec<u8>> {
        match command {
            Bulk::Image(data) if self.outgoing.is_none() && self.pending.is_none() => {
                let id = OsRng.next_u64();
                let size = data.len() as u64;
                if size == 0 || size > IMAGE_MAX {
                    return None;
                }
                self.outgoing = Some(Upload {
                    id,
                    remaining: size,
                    reader: Reader::Image(std::io::Cursor::new(data)),
                    hasher: Sha256::new(),
                });
                Some(packet(IMAGE_BEGIN, id, &size.to_le_bytes()))
            }
            Bulk::File(path) if self.outgoing.is_none() && self.pending.is_none() => {
                let (file, size, name) = match open_file(&path) {
                    Ok(parts) => parts,
                    Err(_) => {
                        notify.send(Event::Status("无法读取该文件，或文件大于 4 GiB"));
                        return None;
                    }
                };
                let id = OsRng.next_u64();
                let mut data = size.to_le_bytes().to_vec();
                data.extend_from_slice(name.as_bytes());
                self.pending = Some((
                    Upload {
                        id,
                        remaining: size,
                        reader: Reader::File(file),
                        hasher: Sha256::new(),
                    },
                    Instant::now(),
                ));
                notify.send(Event::Status("文件已发出邀请，等待接受"));
                Some(packet(FILE_BEGIN, id, &data))
            }
            Bulk::Accept(id, path) => {
                if self.offer.as_ref().is_none_or(|offer| offer.id != id) {
                    return None;
                }
                let offer = self.offer.take()?;
                let partial = match PartialFile::new(path, id) {
                    Ok(partial) => partial,
                    Err(_) => {
                        notify.send(Event::Status("无法创建接收文件"));
                        return Some(packet(REJECT, id, &[]));
                    }
                };
                self.incoming = Some(Download::File {
                    id,
                    remaining: offer.remaining,
                    partial,
                    hasher: Sha256::new(),
                });
                Some(packet(ACCEPT, id, &[]))
            }
            Bulk::Reject(id) => {
                if self.offer.as_ref().is_some_and(|offer| offer.id == id) {
                    self.offer = None;
                }
                Some(packet(REJECT, id, &[]))
            }
            Bulk::Image(_) | Bulk::File(_) => {
                notify.send(Event::Status("图片或文件正在传输，请稍后重试"));
                None
            }
        }
    }

    fn receive(
        &mut self,
        kind: u8,
        id: u64,
        data: &[u8],
        notify: &Notify,
    ) -> io::Result<Option<Vec<u8>>> {
        match kind {
            IMAGE_BEGIN if self.incoming.is_none() && self.offer.is_none() => {
                if let Ok(bytes) = data.try_into() {
                    let size = u64::from_le_bytes(bytes);
                    if (1..=IMAGE_MAX).contains(&size) {
                        self.incoming = Some(Download::Image {
                            id,
                            size: size as usize,
                            sequence: clipboard_sequence(),
                            data: Vec::new(),
                        });
                    }
                }
            }
            FILE_BEGIN => {
                let Some((size, name)) = parse_offer(data) else {
                    return Ok(Some(packet(REJECT, id, &[])));
                };
                if self.incoming.is_some() || self.offer.is_some() {
                    return Ok(Some(packet(REJECT, id, &[])));
                }
                self.offer = Some(FileOffer {
                    id,
                    name,
                    remaining: size,
                });
                let offer = self.offer.as_ref().unwrap();
                notify.send(Event::Offer {
                    id,
                    name: offer.name.clone(),
                    size,
                });
            }
            ACCEPT
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|(upload, _)| upload.id == id) =>
            {
                self.outgoing = self.pending.take().map(|(upload, _)| upload);
                notify.send(Event::Status("正在发送文件"));
            }
            REJECT
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|(upload, _)| upload.id == id) =>
            {
                self.pending = None;
                notify.send(Event::Status("文件未被接收"));
            }
            CHUNK_DATA if !data.is_empty() && data.len() <= CHUNK => match &mut self.incoming {
                Some(Download::Image {
                    id: expected,
                    size,
                    data: buffer,
                    ..
                }) if *expected == id => {
                    if buffer.len() + data.len() > *size {
                        self.incoming = None;
                    } else {
                        buffer.extend_from_slice(data);
                    }
                }
                Some(Download::File {
                    id: expected,
                    remaining,
                    partial,
                    hasher,
                }) if *expected == id => {
                    if data.len() as u64 > *remaining {
                        self.incoming = None;
                    } else {
                        partial
                            .file
                            .as_mut()
                            .expect("open partial")
                            .write_all(data)?;
                        hasher.update(data);
                        *remaining -= data.len() as u64;
                        if *remaining % (512 * 1024) == 0 && *remaining != 0 {
                            notify.send(Event::Status("正在接收文件"));
                        }
                    }
                }
                _ => {}
            },
            FINISH => {
                let matches = match &self.incoming {
                    Some(
                        Download::Image { id: expected, .. } | Download::File { id: expected, .. },
                    ) => *expected == id,
                    None => false,
                };
                if matches {
                    match self.incoming.take().unwrap() {
                        Download::Image {
                            size,
                            sequence,
                            data: image,
                            ..
                        } if size == image.len() => {
                            if Sha256::digest(&image).as_slice() == data {
                                if let Ok(data) = decompress(&image) {
                                    notify.send(Event::Image { sequence, data });
                                }
                            }
                        }
                        Download::File {
                            remaining: 0,
                            partial,
                            hasher,
                            ..
                        } if hasher.clone().finalize().as_slice() == data => {
                            match partial.finish() {
                                Ok(path) => {
                                    notify.send(Event::Received(path));
                                    return Ok(Some(packet(FILE_DONE, id, &[])));
                                }
                                Err(_) => notify
                                    .send(Event::Status("保存失败，请选择一个尚不存在的文件名")),
                            }
                        }
                        _ => {}
                    }
                }
            }
            FILE_DONE if self.awaiting_receipt == Some(id) => {
                self.awaiting_receipt = None;
                notify.send(Event::Status("对方已收到文件"));
            }
            _ => {}
        }
        Ok(None)
    }
}

pub const RAW_IMAGE_MAX: usize = 40 * 1024 * 1024;

pub fn compress(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut writer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    writer.write_all(data)?;
    writer.finish()
}

pub fn decompress(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(RAW_IMAGE_MAX as u64 + 1)
        .read_to_end(&mut raw)?;
    if raw.len() > RAW_IMAGE_MAX {
        return Err(io::Error::other("image is too large"));
    }
    Ok(raw)
}

fn open_file(path: &Path) -> io::Result<(File, u64, String)> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_name(name))
        .ok_or_else(|| io::Error::other("invalid filename"))?;
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > FILE_MAX {
        return Err(io::Error::other("file is too large"));
    }
    Ok((file, metadata.len(), name.to_owned()))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 480
        && name != "."
        && name != ".."
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

fn parse_offer(data: &[u8]) -> Option<(u64, String)> {
    let size = u64::from_le_bytes(data.get(..8)?.try_into().ok()?);
    let name = std::str::from_utf8(data.get(8..)?).ok()?;
    (size <= FILE_MAX && valid_name(name)).then(|| (size, name.to_owned()))
}
