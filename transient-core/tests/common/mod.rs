//! Helpers for the tests that run `examples/node_demo.rs` as separate processes.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub fn example(name: &str) -> PathBuf {
    // The example executables are in `<target>/examples/<name>[.exe]`, but where the test binary
    // itself sits depends on the layout of cargo (target/debug/deps/<test>-<hash> or
    // target/debug/build/<pkg>/<hash>/out/<test>-<hash>), so the `examples` directory is looked
    // for by walking up from the test binary instead of assuming a fixed number of parents
    let mut name = name.to_string();
    if !std::env::consts::EXE_SUFFIX.is_empty() {
        name.push_str(std::env::consts::EXE_SUFFIX);
    }
    let exe = std::env::current_exe().unwrap();
    let mut dir = exe.parent().unwrap().to_path_buf();
    while let Some(parent) = dir.parent() {
        let candidate = parent.join("examples").join(&name);
        if candidate.exists() {
            return candidate;
        }
        dir = parent.to_path_buf();
    }
    panic!("run `cargo build --examples` first: examples/{name} was not found from {exe:?}");
}

/// A child process that is killed when the test ends, also if it fails
pub struct Node(pub Child);

impl Node {
    /// Sends a signal to the process (`kill -<name> <pid>`).
    ///
    /// On Windows there are no POSIX signals and the SIGINT/SIGTERM handlers of the library do not exist either:
    /// `TERM` and `INT` are the console command `end`, which takes the same path as the handlers (`exit_left`,
    /// so the state is saved if it was asked to), and `KILL` terminates the process without running any handler.
    pub fn signal(&mut self, name: &str) {
        #[cfg(unix)]
        {
            let status = Command::new("kill").arg(format!("-{name}")).arg(self.0.id().to_string()).status().unwrap();
            assert!(status.success());
        }
        #[cfg(windows)]
        {
            match name {
                "TERM" | "INT" => self.type_line("end"),
                "KILL" => self.0.kill().unwrap(),
                other => panic!("signal {other} does not exist on Windows"),
            }
        }
    }

    /// Waits for the process to end, up to `secs` seconds; `None` if it is still alive
    pub fn wait_exit(&mut self, secs: u64) -> Option<std::process::ExitStatus> {
        let t0 = std::time::Instant::now();
        while t0.elapsed() < Duration::from_secs(secs) {
            if let Some(status) = self.0.try_wait().unwrap() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// Types a line in the console of the node
    pub fn type_line(&mut self, line: &str) {
        use std::io::Write;
        let stdin = self.0.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts an example of the library as a node, like the nodes of the Haskell battery are started:
/// `<example> <program> -p <path>`, with the directory of the node as the current directory (the closures are in
/// `.tcachedata` there). The output lines arrive through the channel.
pub fn start(example_name: &str, dir: &Path, program: &str, path: &str, env: &[(&str, &str)]) -> (Node, Receiver<String>) {
    std::fs::create_dir_all(dir).unwrap();
    let mut cmd = Command::new(example(example_name));
    // a short period of the writes, so that a process that is killed has written (the default is 10 s)
    cmd.env("TRANSIENT_SYNC_MS", "100").envs(env.iter().copied());
    let mut child = cmd
        .current_dir(dir)
        .arg(program)
        .arg("-p")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run `cargo build --examples` first");
    let (tx, rx) = channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| tx.send(l).unwrap()));
    (Node(child), rx)
}

/// `<example> <args...>` as it is, with the directory of the node as the current directory: the options of the command line
/// (`web_demo collect --start 127.0.0.1:9100`)
pub fn start_args(example_name: &str, dir: &Path, args: &[&str]) -> (Node, Receiver<String>) {
    std::fs::create_dir_all(dir).unwrap();
    let mut child = Command::new(example(example_name))
        .env("TRANSIENT_SYNC_MS", "100")
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run `cargo build --examples` first");
    let (tx, rx) = channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| tx.send(l).unwrap()));
    (Node(child), rx)
}

/// A port that nobody is listening on, different each time it is called in this process: the tests of a binary run in
/// parallel and the nodes of two of them must not share one
pub fn free_port() -> u16 {
    static GIVEN: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());
    loop {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let mut given = GIVEN.lock().unwrap();
        if !given.contains(&port) {
            given.push(port);
            return port;
        }
    }
}

/// `start/127.0.0.1/<port>` plus the rest of the command line (`/add/127.0.0.1/9001/n/go`...)
pub fn path(port: u16, rest: &str) -> String {
    format!("start/127.0.0.1/{port}{rest}")
}

/// `/add/127.0.0.1/<port>/n`: the node is added to the list of known nodes
pub fn add(port: u16) -> String {
    format!("/add/127.0.0.1/{port}/n")
}

/// A node of `node_demo`
pub fn spawn(dir: &Path, program: &str, path: &str) -> (Node, Receiver<String>) {
    start("node_demo", dir, program, path, &[])
}

/// A node of `node_demo` with environment variables
pub fn spawn_with(dir: &Path, program: &str, path: &str, env: &[(&str, &str)]) -> (Node, Receiver<String>) {
    start("node_demo", dir, program, path, env)
}

/// Another example (`web_demo`...) as a node
pub fn spawn_demo(example_name: &str, dir: &Path, port: u16, program: &str) -> (Node, Receiver<String>) {
    start(example_name, dir, program, &path(port, ""), &[])
}

/// Like `spawn_demo`, with more words in the path of the command line (`/jobs/exec`)
pub fn spawn_demo_args(example_name: &str, dir: &Path, port: u16, program: &str, rest: &str) -> (Node, Receiver<String>) {
    start(example_name, dir, program, &path(port, rest), &[])
}

pub fn wait_line(rx: &Receiver<String>, prefix: &str) -> String {
    loop {
        let l = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("timeout waiting for {prefix}"));
        if l.starts_with(prefix) {
            return l;
        }
    }
}


/// A GET request; the response is read for `wait` ms, since it is chunked and stays open (like `curl --raw -sN -m 2`)
pub fn get(port: u16, path: &str, cookie: Option<&str>, wait: u64) -> String {
    request(port, "GET", path, cookie, "", wait)
}

/// A request with a body (`POST`)
pub fn request(port: u16, method: &str, path: &str, cookie: Option<&str>, body: &str, wait: u64) -> String {
    request_until(port, method, path, cookie, body, wait, None)
}

/// Like `request`; with `end`, it stops reading some milliseconds after that text has arrived
pub fn request_until(port: u16, method: &str, path: &str, cookie: Option<&str>, body: &str, wait: u64, end: Option<(&str, u64)>) -> String {
    // the node prints READY after a fixed delay: under load it may not be listening yet
    let mut s = (0..30).find_map(|_| TcpStream::connect(("127.0.0.1", port)).ok().or_else(|| { std::thread::sleep(Duration::from_millis(100)); None })).expect("the node listens");
    let cookie = cookie.map(|c| format!("Cookie: state={c}\r\n")).unwrap_or_default();
    let body_headers = if body.is_empty() { String::new() } else { format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()) };
    write!(s, "{method} /{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{cookie}{body_headers}\r\n{body}").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let (mut out, t0) = (Vec::new(), Instant::now());
    let mut buf = [0u8; 4096];
    let mut ended = None;
    while t0.elapsed() < Duration::from_millis(wait) && ended.map_or(true, |t: Instant| Instant::now() < t) {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(_) => {}
        }
        if let Some((end, more)) = end {
            if ended.is_none() && String::from_utf8_lossy(&out).contains(end) {
                ended = Some(Instant::now() + Duration::from_millis(more));
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
