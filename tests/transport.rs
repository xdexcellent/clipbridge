#![cfg(windows)]
#![allow(dead_code)]

#[path = "../src/client_net.rs"]
mod client_net;

use client_net::{Bulk, Connection, Event, Notify};
use clipbridge::{
    direct::{self, RelayIdentity},
    encode_key, new_pairing, packet,
    pairing::{self, Failure, Request, Response},
    pairing_key, relay_token, socket_config, ACK, TEXT,
};
use std::{
    fs,
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use tokio_rustls::rustls::ClientConfig;
use tokio_tungstenite::{client_async_tls_with_config, Connector, MaybeTlsStream, WebSocketStream};

struct Relay(Child);
impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct TestFiles(PathBuf);
impl Drop for TestFiles {
    fn drop(&mut self) {
        for name in ["source.bin", "received.bin", "identity.json", "other.json"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn wait<T>(
    rx: &Receiver<Event>,
    duration: Duration,
    match_event: impl Fn(Event) -> Option<T>,
) -> T {
    let deadline = Instant::now() + duration;
    loop {
        let event = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("expected network event");
        if let Some(event) = match_event(event) {
            return event;
        }
    }
}

#[test]
fn transfers_picture_and_file_while_text_uses_its_own_connection() {
    check_transfer(false);
}

#[test]
fn direct_relay_authenticates_identity_and_transfers_over_ip() {
    check_transfer(true);
}

#[test]
fn numeric_pairing_is_single_use_and_reconnects_after_relay_restart() {
    let root = std::env::var_os("CLIPBRIDGE_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let root = TestFiles(root.join(format!("clipbridge-test-{}-pair", std::process::id())));
    fs::create_dir(&root.0).unwrap();
    let identity_path = root.0.join("identity.json");
    RelayIdentity::create(&identity_path).unwrap();
    let certificate = RelayIdentity::read(&identity_path)
        .unwrap()
        .public_certificate();
    let address = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_clipbridge-relay"));
    command
        .env(
            "CLIPBRIDGE_TOKEN",
            relay_token(&pairing_key(&new_pairing()).unwrap()),
        )
        .env("CLIPBRIDGE_LISTEN", "127.0.0.1:0")
        .env("CLIPBRIDGE_DIRECT_LISTEN", address.to_string())
        .env("CLIPBRIDGE_DIRECT_IDENTITY", &identity_path)
        .stdout(Stdio::null());
    let mut relay = Relay(command.spawn().unwrap());
    wait_for_relay(address);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (key, ticket_a, ticket_b) = runtime.block_on(async {
        let discovered =
            tokio::time::timeout(Duration::from_secs(3), direct::probe_certificate(address))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(discovered, certificate);
        assert_eq!(
            direct::fingerprint(&discovered).unwrap(),
            RelayIdentity::read(&identity_path).unwrap().fingerprint()
        );
        let identity = direct::certificate_config(&discovered).unwrap();
        let mut host = pairing_socket(address, identity.clone()).await;
        let mut joiner = pairing_socket(address, identity.clone()).await;
        let (private_a, public_a) = pairing::keypair().unwrap();
        let (private_b, public_b) = pairing::keypair().unwrap();
        pairing::send(&mut host, &Request::Create { public: public_a })
            .await
            .unwrap();
        let Response::Pin(pin) = pairing_response(&mut host).await else {
            panic!("expected numeric pin");
        };
        assert!(pairing::valid_pin(&pin));
        pairing::send(
            &mut joiner,
            &Request::Join {
                pin: pin.clone(),
                public: public_b,
            },
        )
        .await
        .unwrap();
        let Response::Paired {
            peer: peer_b,
            ticket: ticket_a,
        } = pairing_response(&mut host).await
        else {
            panic!("expected host ticket");
        };
        let Response::Paired {
            peer: peer_a,
            ticket: ticket_b,
        } = pairing_response(&mut joiner).await
        else {
            panic!("expected guest ticket");
        };
        let key = pairing::shared_key(private_a, peer_b).unwrap();
        assert_eq!(key, pairing::shared_key(private_b, peer_a).unwrap());
        assert_ne!(ticket_a, ticket_b);
        let mut replay = pairing_socket(address, identity).await;
        pairing::send(
            &mut replay,
            &Request::Join {
                pin,
                public: public_b,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            pairing_response(&mut replay).await,
            Response::Failed(Failure::Expired)
        ));
        (encode_key(&key), ticket_a, ticket_b)
    });

    let check_session = || {
        let connect = |slot, name: &str, ticket: &str| {
            let connection = Connection {
                certificate: certificate.clone(),
                ticket: ticket.to_owned(),
            };
            let (target, key) =
                client_net::endpoint(&address.to_string(), &key, Some(&connection)).unwrap();
            let (tx, rx) = mpsc::sync_channel(32);
            let network =
                client_net::start(target, key, slot, name.to_owned(), Notify { tx, window: 0 });
            (network, rx)
        };
        let (a, in_a) = connect(0, "家里的电脑", &ticket_a);
        let (_b, in_b) = connect(1, "工作电脑", &ticket_b);
        for (rx, name) in [(&in_a, "工作电脑"), (&in_b, "家里的电脑")] {
            wait(rx, Duration::from_secs(5), |event| match event {
                Event::PeerName(peer) if peer == name => Some(()),
                _ => None,
            });
        }
        a.control
            .try_send(packet(TEXT, 19, b"paired clipboard"))
            .unwrap();
        wait(&in_b, Duration::from_secs(3), |event| match event {
            Event::Text { id: 19, data, .. } => {
                assert_eq!(data, b"paired clipboard");
                Some(())
            }
            _ => None,
        });
    };
    check_session();
    drop(relay);
    relay = Relay(command.spawn().unwrap());
    wait_for_relay(address);
    check_session();
    drop(relay);
}

type PairSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn pairing_socket(address: SocketAddr, identity: std::sync::Arc<ClientConfig>) -> PairSocket {
    let stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let url = format!("wss://{}{}", direct::TLS_NAME, pairing::PATH);
    client_async_tls_with_config(
        url,
        stream,
        Some(socket_config()),
        Some(Connector::Rustls(identity)),
    )
    .await
    .unwrap()
    .0
}

async fn pairing_response(socket: &mut PairSocket) -> Response {
    tokio::time::timeout(Duration::from_secs(4), pairing::receive(socket))
        .await
        .unwrap()
        .unwrap()
}

fn wait_for_relay(address: SocketAddr) {
    let start = Instant::now();
    while TcpStream::connect(address).is_err() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(25));
    }
}

fn check_transfer(direct: bool) {
    let root = std::env::var_os("CLIPBRIDGE_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let root = TestFiles(root.join(format!("clipbridge-test-{}-{direct}", std::process::id())));
    fs::create_dir(&root.0).unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let code = new_pairing();
    let key = pairing_key(&code).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_clipbridge-relay"));
    command
        .env("CLIPBRIDGE_TOKEN", relay_token(&key))
        .env("CLIPBRIDGE_BULK_BPS", "3000000")
        .stdout(Stdio::null());
    let (endpoint, code) = if direct {
        let identity_path = root.0.join("identity.json");
        RelayIdentity::create(&identity_path).unwrap();
        let identity = RelayIdentity::read(&identity_path).unwrap();
        command
            .env("CLIPBRIDGE_LISTEN", "127.0.0.1:0")
            .env("CLIPBRIDGE_DIRECT_LISTEN", address.to_string())
            .env("CLIPBRIDGE_DIRECT_IDENTITY", &identity_path);
        (address.to_string(), identity.pairing_code(&code).unwrap())
    } else {
        command.env("CLIPBRIDGE_LISTEN", address.to_string());
        (format!("ws://{address}"), code)
    };
    let _relay = Relay(command.spawn().unwrap());
    wait_for_relay(address);
    if direct {
        let wrong_path = root.0.join("other.json");
        RelayIdentity::create(&wrong_path).unwrap();
        let wrong = RelayIdentity::read(&wrong_path)
            .unwrap()
            .pairing_code(&new_pairing())
            .unwrap();
        let (_, config) = clipbridge::direct::client_config(&wrong).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let connector = tokio_rustls::TlsConnector::from(config);
            let name =
                tokio_rustls::rustls::pki_types::ServerName::try_from(clipbridge::direct::TLS_NAME)
                    .unwrap();
            let stream = tokio::net::TcpStream::connect(address).await.unwrap();
            let result = connector.connect(name, stream).await;
            assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        });
    }
    let (out_a, in_a) = mpsc::sync_channel(64);
    let (out_b, in_b) = mpsc::sync_channel(64);
    let a = client_net::start(
        client_net::endpoint(&endpoint, &code, None).unwrap().0,
        client_net::endpoint(&endpoint, &code, None).unwrap().1,
        0,
        "Device A".into(),
        Notify {
            tx: out_a,
            window: 0,
        },
    );
    let b = client_net::start(
        client_net::endpoint(&endpoint, &code, None).unwrap().0,
        key,
        1,
        "Device B".into(),
        Notify {
            tx: out_b,
            window: 0,
        },
    );
    for rx in [&in_a, &in_b] {
        wait(rx, Duration::from_secs(5), |event| match event {
            Event::ControlState(client_net::ControlState::Connected) => Some(()),
            _ => None,
        });
    }
    thread::sleep(Duration::from_millis(200));
    let image = vec![42; 128 * 1024];
    a.bulk
        .try_send(Bulk::Image(client_net::compress(&image).unwrap()))
        .ok()
        .unwrap();
    let received = wait(&in_b, Duration::from_secs(5), |event| match event {
        Event::Image { data, .. } => Some(data),
        _ => None,
    });
    assert_eq!(received, image);

    let source = root.0.join("source.bin");
    let target = root.0.join("received.bin");
    let file: Vec<u8> = (0..1_048_576).map(|i| (i % 253) as u8).collect();
    fs::write(&source, &file).unwrap();
    a.bulk.try_send(Bulk::File(source)).ok().unwrap();
    let id = wait(&in_b, Duration::from_secs(5), |event| match event {
        Event::Offer { id, name, size } => {
            assert_eq!(name, "source.bin");
            assert_eq!(size, 1_048_576);
            Some(id)
        }
        _ => None,
    });
    b.bulk
        .try_send(Bulk::Accept(id, target.clone()))
        .ok()
        .unwrap();
    wait(&in_a, Duration::from_secs(5), |event| match event {
        Event::Status("正在发送文件") => Some(()),
        _ => None,
    });
    let started = Instant::now();
    let text = "剪贴板往返测试".as_bytes();
    a.control.try_send(packet(TEXT, 51, text)).unwrap();
    wait(&in_b, Duration::from_secs(2), |event| match event {
        Event::Text { id: 51, data, .. } => {
            assert_eq!(data, text);
            Some(())
        }
        Event::Received(_) => panic!("file should still be in progress"),
        _ => None,
    });
    b.control.try_send(packet(ACK, 51, &[])).unwrap();
    wait(&in_a, Duration::from_secs(2), |event| match event {
        Event::Delivered { id: 51 } => Some(()),
        _ => None,
    });
    println!(
        "Local encrypted text round trip with bulk transfer: {:.1?}",
        started.elapsed()
    );
    wait(&in_b, Duration::from_secs(9), |event| match event {
        Event::Received(_) => Some(()),
        _ => None,
    });
    assert_eq!(fs::read(target).unwrap(), file);
    wait(&in_a, Duration::from_secs(2), |event| match event {
        Event::Status("对方已收到文件") => Some(()),
        _ => None,
    });
}
