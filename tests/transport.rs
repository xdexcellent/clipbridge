#![cfg(windows)]
#![allow(dead_code)]

#[path = "../src/client_net.rs"]
mod client_net;

use client_net::{Bulk, Event, Notify};
use clipbridge::{new_pairing, packet, pairing_key, relay_token, ACK, TEXT};
use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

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
        for name in ["source.bin", "received.bin"] {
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
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let key = pairing_key(&new_pairing()).unwrap();
    let _relay = Relay(
        Command::new(env!("CARGO_BIN_EXE_clipbridge-relay"))
            .env("CLIPBRIDGE_LISTEN", address.to_string())
            .env("CLIPBRIDGE_TOKEN", relay_token(&key))
            .env("CLIPBRIDGE_BULK_BPS", "3000000")
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while TcpStream::connect(address).is_err() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(25));
    }
    let (out_a, in_a) = mpsc::sync_channel(64);
    let (out_b, in_b) = mpsc::sync_channel(64);
    let a = client_net::start(
        format!("ws://{address}"),
        key,
        0,
        Notify {
            tx: out_a,
            window: 0,
        },
    );
    let b = client_net::start(
        format!("ws://{address}"),
        key,
        1,
        Notify {
            tx: out_b,
            window: 0,
        },
    );
    for rx in [&in_a, &in_b] {
        wait(rx, Duration::from_secs(5), |event| match event {
            Event::Status("已连接中转") => Some(()),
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

    let root = std::env::var_os("CLIPBRIDGE_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let root = TestFiles(root.join(format!("clipbridge-test-{}", std::process::id())));
    fs::create_dir(&root.0).unwrap();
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
