//! A browser connects to a node through a WebSocket: the handshake, and the messages of the nodes in text frames.

mod common;
use common::*;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use transient_core::{encode, Fragment, Wire};

/// Opens a WebSocket: the request of a browser, and the response that accepts it
fn connect(port: u16) -> TcpStream {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(
        format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").as_bytes(),
    )
    .unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut response = Vec::new();
    let mut byte = [0u8; 1];
    while !response.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut byte).unwrap();
        response.push(byte[0]);
    }
    let response = String::from_utf8(response).unwrap();
    assert!(response.starts_with("HTTP/1.1 101"), "{response}");
    assert!(response.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{response}");
    s
}

/// A frame from the client: they are always masked
fn client_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mask = [0x12, 0x34, 0x56, 0x78];
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        n if n < 126 => frame.push(0x80 | n as u8),
        n => {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        }
    }
    frame.extend_from_slice(&mask);
    frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    frame
}

#[test]
fn a_ping_gets_a_pong() {
    let tmp = std::env::temp_dir().join(format!("transient-ws-ping-{}", std::process::id()));
    let port = free_port();
    let (_node, rx) = spawn(&tmp, "endpoint", &path(port, ""));
    wait_line(&rx, "READY");
    let mut s = connect(port);
    s.write_all(&client_frame(9, b"hi")).unwrap();
    let mut pong = [0u8; 4];
    s.read_exact(&mut pong).unwrap();
    assert_eq!(pong, [0x8A, 0x02, b'h', b'i']);
    let _ = std::fs::remove_dir_all(tmp);
}

/// The message of a node in a text frame reaches the continuation point that it names, like one that comes by TCP
#[test]
fn a_message_in_a_text_frame_resumes_an_endpoint() {
    let tmp = std::env::temp_dir().join(format!("transient-ws-message-{}", std::process::id()));
    let dir = tmp.join("node");
    let port = free_port();
    let (_node, rx) = spawn(&dir, "endpoint", &path(port, "/go"));
    assert_eq!(wait_line(&rx, "RESULT"), "RESULT 1 2");
    // the closures are written in the background, a few milliseconds after they are created
    let endpoint_file = || std::fs::read_dir(dir.join(".tcachedata")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).find(|n| n != "0-0" && n != "jobs" && !n.starts_with('.'));
    let t0 = std::time::Instant::now();
    while endpoint_file().is_none() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let key = endpoint_file().expect("an endpoint on disk");
    let (clos, _) = key.split_once('-').unwrap();

    let mut s = connect(port);
    let body = encode(&Wire { last: false, clos_to: clos.into(), sess_to: "0".into(), clos_from: "7".into(), sess_from: "0".into(), logs: vec![Fragment::text("20/")] });
    s.write_all(&client_frame(1, body.as_bytes())).unwrap();
    // `a` comes from the log, `b` from the message
    assert_eq!(wait_line(&rx, "RESULT"), "RESULT 1 20");
    let _ = std::fs::remove_dir_all(tmp);
}
