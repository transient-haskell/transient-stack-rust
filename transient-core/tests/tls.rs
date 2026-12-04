//! Secure communications (`Transient.TLS` of the Haskell version). They need the feature: `cargo test --features tls --test tls`.
//!
//! The configuration of TLS is global to the process (as the `IORef` of the Haskell version), so the tests of this file run one at a
//! time. The certificates are made with the command `openssl` in a temporary folder.
#![cfg(feature = "tls")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use transient_core::*;

#[path = "common/nodes4.rs"]
mod nodes4;
use nodes4::*;

/// the tests share the configuration of TLS: one at a time
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("transient-tls-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A self-signed certificate for `127.0.0.1` and `localhost`: (certificate, key)
fn certificate(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
    let (cert, key) = (dir.join(format!("{name}-cert.pem")), dir.join(format!("{name}-key.pem")));
    let st = Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", &format!("/CN={name}")])
        // not a certificate authority: the verification refuses a CA that is used as the certificate of a node
        .args(["-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1", "-addext", "basicConstraints=critical,CA:FALSE", "-keyout"])
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .output()
        .expect("the command openssl is needed to make the certificates of the tests");
    assert!(st.status.success(), "openssl: {}", String::from_utf8_lossy(&st.stderr));
    (cert, key)
}

fn start_tls(cert: &Path, key: &Path) {
    init_tls(cert.to_path_buf(), key.to_path_buf()).run(&mut Ctx::new());
}

/// a call to a node and back, and then to another: the program of the tests
fn calls(nodes: Vec<Node>, out: Arc<Mutex<Vec<(String, String)>>>) -> Cloud<()> {
    let (n1, n2) = (nodes[1].clone(), nodes[2].clone());
    cdo! {
        [n1, n2, out]
        let _go = go();
        let a = run_at(n1.clone(), local(lift(|| "HELLO".to_string())));
        let b = run_at(n2.clone(), local(lift(|| "WORLD".to_string())));
        on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push((a.clone(), b.clone())) }))
    }
}

/// The nodes talk over TLS: the calls go and come back as always (`initTLS` + `runAt`)
#[test]
fn nodes_talk_over_tls() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = dir("talk");
    let (cert, key) = certificate(&d, "node");
    start_tls(&cert, &key);
    assert!(tls_enabled());
    let out = run_in_four_nodes(10201, calls);
    assert_eq!(wait_for(&out, 1), vec![("HELLO".to_string(), "WORLD".to_string())]);
}

/// A relay between the caller and the called node sees only encrypted bytes: the handshake of TLS (`0x16`) and no text of the protocol
/// or of the values
#[test]
fn the_traffic_between_nodes_is_encrypted() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = dir("tap");
    let (cert, key) = certificate(&d, "node");
    start_tls(&cert, &key);
    let seen: Arc<Mutex<Vec<u8>>> = Arc::default();
    let (base, relay_port) = (10211u16, 10221u16);
    // the relay: what comes in by `relay_port` goes to the called node, and back
    let listener = TcpListener::bind(("127.0.0.1", relay_port)).unwrap();
    let s = seen.clone();
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let client = client.unwrap();
            let server = TcpStream::connect(("127.0.0.1", base + 1)).unwrap();
            for (mut from, mut to) in [(client.try_clone().unwrap(), server.try_clone().unwrap()), (server, client)] {
                let s = s.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = from.read(&mut buf) {
                        if n == 0 || to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                        s.lock().unwrap().extend_from_slice(&buf[..n]);
                    }
                });
            }
        }
    });
    let relay = create_node("127.0.0.1", relay_port);
    let out: Arc<Mutex<Vec<String>>> = Arc::default();
    let o = out.clone();
    let nodes: Vec<Node> = (0..4).map(|i| create_node("127.0.0.1", base + i)).collect();
    for n in nodes.iter().rev() {
        let (relay, o) = (relay.clone(), o.clone());
        init_web_app(n.clone(), cdo! {
            [relay, o]
            let _go = go();
            let r = run_at(relay.clone(), local(lift(|| "HELLOSECRETVALUE".to_string())));
            on_all(lift(move || o.lock().unwrap().push(r.clone())))
        })
        .run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("go-{base}"), "go".to_string());
    assert_eq!(wait_for(&out, 1), vec!["HELLOSECRETVALUE".to_string()]);
    let seen = seen.lock().unwrap().clone();
    assert!(seen.len() > 100 && seen[0] == 0x16, "the first byte of the connection must be the handshake of TLS: {:?}", &seen[..seen.len().min(8)]);
    let has = |needle: &[u8]| seen.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"HELLOSECRETVALUE") && !has(b"SMore") && !has(b"SLast") && !has(b"CLOS"), "plain text on the network");
}

/// With TLS on, a node that speaks without encryption is refused: the cookie of the cluster is not secret on the network
#[test]
fn a_plain_node_is_refused() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = dir("plain");
    let (cert, key) = certificate(&d, "node");
    start_tls(&cert, &key);
    let out = run_in_four_nodes(10231, calls);
    assert_eq!(wait_for(&out, 1).len(), 1);
    let mut plain = TcpStream::connect(("127.0.0.1", 10232)).unwrap();
    plain.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    plain.write_all(b"CLOS cookie1 b\r\nHost: 127.0.0.1\r\nPort: 9999\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer);
    assert!(!answer.starts_with(b"OK"), "a plain node was accepted: {:?}", String::from_utf8_lossy(&answer));
}

/// The node also serves `https` to the browsers (and `http` still works)
#[test]
fn the_node_serves_https_and_http() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = dir("https");
    let (cert, key) = certificate(&d, "node");
    start_tls(&cert, &key);
    let node = create_node("127.0.0.1", 10241);
    init_web_app(node, cpure(())).run(&mut Ctx::new());
    std::thread::sleep(Duration::from_millis(300));
    let get = |url: &str| {
        let o = Command::new("curl").args(["-sk", "-m", "5", "-o", "/dev/null", "-w", "%{http_code}", url]).output().expect("curl");
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    // the page of the console is not there in the folder of the tests: a 404 or a 200 means that the request arrived and was understood
    let https = get("https://127.0.0.1:10241/index.html");
    let http = get("http://127.0.0.1:10241/index.html");
    assert!(https == "200" || https == "404", "https: {https}");
    assert!(http == "200" || http == "404", "http: {http}");
    // and the WebSocket over TLS (`wss`): the browser opens it with this handshake
    let ws = |scheme: &str| {
        let o = Command::new("curl")
            .args(["-sk", "-i", "-m", "3", "-H", "Connection: Upgrade", "-H", "Upgrade: websocket", "-H", "Sec-WebSocket-Version: 13"])
            .args(["-H", "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ=="])
            .arg(format!("{scheme}://127.0.0.1:10241/"))
            .output()
            .expect("curl");
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    assert!(ws("https").contains("101 Switching Protocols"), "wss: {}", ws("https"));
    assert!(ws("http").contains("101 Switching Protocols"), "ws: {}", ws("http"));
}

/// `init_tls_verified`: the call works if the node that is called has a certificate that the caller trusts, and does not if it has another
#[test]
fn the_verified_mode_checks_the_certificate() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = dir("verified");
    let (cert, key) = certificate(&d, "good");
    let (other_cert, _) = certificate(&d, "other");

    // the certificate of the nodes is trusted: the calls work
    init_tls_verified(cert.clone(), key.clone(), cert.clone()).run(&mut Ctx::new());
    let out = run_in_four_nodes(10251, calls);
    assert_eq!(wait_for(&out, 1), vec![("HELLO".to_string(), "WORLD".to_string())]);

    // the caller trusts another certificate: the connection is refused and the call never answers
    init_tls_verified(cert, key, other_cert).run(&mut Ctx::new());
    let out = run_in_four_nodes(10261, calls);
    std::thread::sleep(Duration::from_secs(3));
    assert!(out.lock().unwrap().is_empty(), "the call was answered by a node with a certificate that is not trusted");
}
