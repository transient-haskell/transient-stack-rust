//! The network between nodes (`Transient.Move.Internals`): TCP connection, messages and listening. The format of the
//! messages is Haskell's, byte by byte (captured between two Haskell nodes):
//!
//! ```text
//! client → server   CLOS <cookie> b \r\nHost: 127.0.0.1\r\nPort: 9000\r\n\r\n
//! server → client   OK
//! then, messages in both directions:   <length in bytes, in decimal><message>
//! message   SMore/<destination closure>/<destination session>/<origin closure>/<origin session>/["u//1//","e//"]
//! ```
//!
//! The fragments are JSON: a fragment is a JSON string (with the slashes doubled, like the whole log) and the list
//! is an array.

use super::*;
use node::{MyNode, Node};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

// ---------------------------------------------------------------------------------------------------------------
// messages (`NodeMSG` inside a `StreamData`)

#[derive(Clone, Debug, PartialEq)]
pub struct Wire {
    /// `SLast` (the last message of the connection of the closure) or `SMore`
    pub last: bool,
    pub clos_to: String,
    pub sess_to: String,
    pub clos_from: String,
    pub sess_from: String,
    pub logs: Vec<Fragment>,
}

pub fn encode(w: &Wire) -> String {
    let frags: Vec<serde_json::Value> = w.logs.iter().map(|f| match f {
        Fragment::Text(t) => serde_json::json!(t),
        Fragment::Collect(ts) => serde_json::json!(ts),
    }).collect();
    format!(
        "{}/{}/{}/{}/{}/{}",
        if w.last { "SLast" } else { "SMore" },
        w.clos_to,
        w.sess_to,
        w.clos_from,
        w.sess_from,
        to_log(&frags)
    )
}

pub fn decode(s: &str) -> Option<Wire> {
    let (kind, s) = s.split_once('/')?;
    let last = match kind {
        "SMore" => false,
        "SLast" => true,
        _ => return None,
    };
    let mut parts = s.splitn(5, '/');
    let (clos_to, sess_to, clos_from, sess_from) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let (frags, _) = from_log::<Vec<serde_json::Value>>(parts.next()?)?;
    let logs = frags
        .into_iter()
        .map(|v| match v {
            serde_json::Value::Array(ts) => Some(Fragment::Collect(ts.iter().map(|t| t.as_str().map(String::from)).collect::<Option<_>>()?)),
            v => Some(Fragment::Text(v.as_str()?.to_string())),
        })
        .collect::<Option<_>>()?;
    Some(Wire { last, clos_to: clos_to.into(), sess_to: sess_to.into(), clos_from: clos_from.into(), sess_from: sess_from.into(), logs })
}

// ---------------------------------------------------------------------------------------------------------------
// the socket

/// Sends a message: its length in decimal and the message (`msend`)
pub fn msend(conn: &Connection, body: &str) {
    let kind = conn.kind.lock().unwrap().clone();
    match kind {
        Some(ConnKind::Net(s)) => {
            let mut s = s.lock().unwrap();
            s.write_all(format!("{}{}", body.len(), body).as_bytes()).unwrap_or_else(|e| broken(conn, e));
        }
        Some(ConnKind::Http(s)) => s.send(conn.id, body),
        Some(ConnKind::WebSocket(s)) => ws::write_text(&mut *s.lock().unwrap(), body).unwrap_or_else(|e| broken(conn, e)),
        Some(ConnKind::Web2Node(id)) => browser_send(id, body),
        Some(ConnKind::Self_) => {}
        None => panic!("msend out of connection context: use wormhole to connect"),
    }
}

/// Sends a message of the program (`msend`). If the write fails (the other end is gone), the connection is opened again
/// and the message is sent once more. Only if that fails too it is a `ConnectionError`: `job` takes the first one as the
/// failure of the node and waits for its `Ping`, so it is not thrown before trying to recover.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn msend_reconnecting(ctx: &mut Ctx, conn: &Connection, body: &str) {
    let kind = conn.kind.lock().unwrap().clone();
    let Some(ConnKind::Net(s)) = kind else { return msend(conn, body) };
    if s.lock().unwrap().write_all(format!("{}{}", body.len(), body).as_bytes()).is_ok() {
        return;
    }
    *conn.kind.lock().unwrap() = None;
    reconnect_if_closed(ctx, conn);
    msend(conn, body)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn msend_reconnecting(_: &mut Ctx, conn: &Connection, body: &str) {
    msend(conn, body)
}

/// A send on a connection that is broken is a `ConnectionError`, which the program handles with `on_exception`
fn broken(conn: &Connection, e: std::io::Error) -> ! {
    let node = conn.remote_node.lock().unwrap().clone().unwrap_or(Node { host: String::new(), port: 0 });
    throw(ConnectionError { msg: format!("connection broken: {e}"), node })
}

#[cfg(target_arch = "wasm32")]
use crate::browser::send as browser_send;
#[cfg(not(target_arch = "wasm32"))]
fn browser_send(_: usize, _: &str) {
    unreachable!("a connection from the browser to its server exists only in the browser")
}

/// How long a read can wait for the rest of a message once the socket has data (`SO_RCVTIMEO`). Whoever sends half a message
/// and stops loses the connection, and does not hold a worker for ever.
pub(crate) const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Runs a read that follows a wait on the socket: the data is there, so the read does not wait (and the timeout bounds the rest
/// of the message). An encrypted stream is not watched and its reads can wait: they run where they can block.
fn read_ready<A>(stream: &Stream, read: impl FnOnce() -> A) -> A {
    match stream.plain_socket() {
        Some(tcp) => {
            let _ = tcp.set_read_timeout(Some(READ_TIMEOUT));
            read()
        }
        None => crate::sched::blocking(read),
    }
}

/// The largest message, body or frame that is read from a connection: what a peer announces is not trusted to allocate memory
pub(crate) const MAX_MESSAGE: usize = 16 << 20;

type Reader = Arc<Mutex<BufReader<Stream>>>;

/// The next message, or `None` if the connection was closed
fn read_frame(r: &Reader) -> Option<String> {
    let mut r = r.lock().unwrap();
    let mut len = String::new();
    loop {
        let buf = r.fill_buf().ok()?;
        if buf.is_empty() {
            return None;
        }
        let n = buf.iter().take_while(|b| b.is_ascii_digit()).count();
        if len.len() + n > 10 {
            return None;
        }
        len.push_str(std::str::from_utf8(&buf[..n]).unwrap());
        let all = n == buf.len();
        r.consume(n);
        if !all {
            break;
        }
    }
    let mut body = vec![0u8; len.parse().ok().filter(|n| *n <= MAX_MESSAGE)?];
    r.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

/// The cookie that the nodes of a cluster share to accept each other's connections (`rcookie`). It is set with the console
/// command `cookie`; the default is the one of the original.
fn cluster_cookie() -> &'static Mutex<String> {
    static C: std::sync::OnceLock<Mutex<String>> = std::sync::OnceLock::new();
    C.get_or_init(|| Mutex::new("cookie1".into()))
}

pub fn set_cluster_cookie(cookie: &str) {
    *cluster_cookie().lock().unwrap() = cookie.to_string();
}

#[cfg(not(target_arch = "wasm32"))]
fn handshake_line(my: &Node) -> String {
    format!("CLOS {} b \r\nHost: {}\r\nPort: {}\r\n\r\n", cluster_cookie().lock().unwrap(), my.host, my.port)
}

/// The nodes that already have an open connection (the pool of `mconnect`)
#[derive(Default)]
pub(crate) struct Pool(pub(crate) Mutex<HashMap<Node, Connection>>);

/// What is done with each message that arrives through a connection (`processMessage`): it is handed to the
/// continuation point it is addressed to
pub(crate) fn process_message(ctx: &mut Ctx, w: Wire) {
    let table = closures(ctx);
    let conn = (*ctx.get::<Connection>().expect("Listen: myNode not set, use init_node")).clone();
    let http = matches!(*conn.kind.lock().unwrap(), Some(ConnKind::Http(_)));
    // a session `#<source>-<new>` is a jump: the closure of the source session is copied under the new session, and the
    // message goes to the source one (it is the endpoint of another user). The same happens to a message for such a copy
    // whose source is alive and the copy is not (the node was restarted): the session goes on in the execution that the
    // source belongs to, which may hold state shared with the others (a `collectc`).
    let jump = match w.sess_to.strip_prefix('#').and_then(|r| r.split_once('-')) {
        Some((source, new_session)) => Some((source.to_string(), new_session.to_string())),
        None => match table.read(&k_local_clos(&w.sess_to, &w.clos_to)) {
            Some(c) => Some(c).filter(|c| !c.live).and_then(|c| c.source).and_then(|src| {
                let alive = table.read(&src).is_some_and(|s| s.live);
                alive.then(|| (get_sess_closure(&src).0, w.sess_to.clone()))
            }),
            // a browser that already has a session asks for an input of session 0 (the start of the flow): the user
            // starts the flow again, in its session
            None if http && table.read(&k_local_clos("0", &w.clos_to)).is_some() => Some(("0".to_string(), w.sess_to.clone())),
            None => None,
        },
    };
    let w = match jump {
        Some((source, new_session)) => {
            let source_key = k_local_clos(&source, &w.clos_to);
            let Some(cl) = table.read(&source_key) else { return not_found(&conn, &source_key) };
            table.write(k_local_clos(&new_session, &w.clos_to), LocalClosure { session: new_session.clone(), source: Some(source_key), ..cl.clone() });
            if let Some(p) = ctx.get::<PrevClos>() {
                ctx.set(PrevClos { prev: cl.prev.clone(), ..(*p).clone() });
            }
            Wire { sess_to: source, ..w }
        }
        None => w,
    };
    let key = k_local_clos(&w.sess_to, &w.clos_to);
    // the order of the caller to kill what hangs from this endpoint: the computation that the call started
    if w.clos_from == KILL_CLOSURE {
        if let Some(cont) = table.read(&key).and_then(|c| c.cont) {
            cont.kill_children();
        }
        return;
    }
    // a call of an idempotent session (`idempotent`) that starts here: if it has already arrived, it is being executed or it
    // will be resumed, and the repetition is dropped
    if w.clos_to == get_sess_closure(CLOS0).1 && is_idempotent(&w.sess_from) && table.is_repeated_call(&k_local_clos(&w.sess_from, &w.clos_from)) {
        return;
    }
    // the other node answers: the job that sent its call from this closure is done
    table.confirm_job(&key);
    // a message for a closure that does not exist (it was consumed, or the name is invented) is dropped: no computation
    // serves the request, so its response ends here
    let Some(lc) = table.read(&key) else { return not_found(&conn, &key) };
    // a closure that is not alive (the node was restarted) is reached from the nearest one that is, replaying the
    // log of the closures in between
    let (mut logs, target) = if lc.live { (Vec::new(), lc) } else { get_closure_log(&table, &w.sess_to, &w.clos_to) };
    logs.extend(w.logs);
    let Some(ev) = target.evar else { return end_unserved(&conn) };
    ev.write(Message {
        last: w.last,
        logs,
        session: w.sess_from.clone(),
        clos: w.clos_from.clone(),
        from_remote: true,
        conn: Some(conn),
        to_respond: Some(ClosToRespond(k_local_clos(&w.sess_from, &w.clos_from))),
        headers: ctx.get::<HttpHeaders>().map(|h| (*h).clone()),
    });
}

/// A message for a closure that does not exist. From another node it is reported: it is how two nodes that run
/// different versions of the program find out. By HTTP it is the usual end of an endpoint already consumed.
fn not_found(conn: &Connection, key: &str) {
    if matches!(*conn.kind.lock().unwrap(), Some(ConnKind::Net(_))) {
        let caller = conn.remote_node.lock().unwrap().as_ref().map_or_else(|| "?".to_string(), |n| format!("{}:{}", n.host, n.port));
        eprintln!("closure not found: {key}, called by {caller}. It was already consumed, or that node runs a version of the program with different steps");
    }
    end_unserved(conn)
}

/// A request that no computation serves: if it came by HTTP, its response ends empty
fn end_unserved(conn: &Connection) {
    let http = match &*conn.kind.lock().unwrap() {
        Some(ConnKind::Http(s)) => Some(s.clone()),
        _ => None,
    };
    if let Some(s) = http {
        s.end_response(conn.id)
    }
}

/// Reads the messages of a connection; each one goes on in its own thread (`parallelReadHandler`). When the other
/// end closes it, the connection is marked closed and leaves the pool: the next send opens a new one.
fn read_messages(reader: Reader, conn: Connection, pool: Option<Arc<Pool>>) -> Trans<()> {
    Trans::new(move |ctx| {
        let (reader, conn, pool, table, state) = (reader.clone(), conn.clone(), pool.clone(), closures(ctx), ctx.clone());
        let watched = reader.lock().unwrap().get_ref().try_clone().unwrap();
        let pending = reader.clone();
        let frames = parallel_socket(watched, move || !pending.lock().unwrap().buffer().is_empty(), move || match read_frame(&reader) {
            Some(m) => StreamData::More(m),
            None => {
                *conn.kind.lock().unwrap() = None;
                let node = conn.remote_node.lock().unwrap().clone();
                if let (Some(pool), Some(node)) = (&pool, &node) {
                    pool.0.lock().unwrap().remove(node);
                }
                // the calls sent to that node that were not answered may be lost
                if let Some(node) = &node {
                    connection_lost(&table, node, state.clone());
                }
                StreamData::Done
            }
        });
        tdo! {
            let sd = frames;
            process_frame(sd)
        }
        .run(ctx)
    })
}

/// Decodes a message and hands it to the continuation point it addresses
fn process_frame(sd: StreamData<String>) -> Trans<()> {
    Trans::new(move |ctx| {
        let (StreamData::More(body) | StreamData::Last(body)) = &sd else { return None };
        let w = decode(body)?;
        process_message(ctx, w);
        None
    })
}

/// Number of times that a connection is tried before giving up
#[cfg(not(target_arch = "wasm32"))]
const CONNECT_ATTEMPTS: u32 = 3;

/// A few attempts, with a pause, and then the error: not for ever
#[cfg(not(target_arch = "wasm32"))]
fn connect_tcp(node: &Node) -> std::io::Result<TcpStream> {
    let mut attempt = 1;
    loop {
        match TcpStream::connect((node.host.as_str(), node.port)) {
            Err(_) if attempt < CONNECT_ATTEMPTS => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

/// Announces that a connection with `node` has been established, in either direction: the node is alive, and the jobs
/// of this node waiting for it can run (`Ping`). It is a local mailbox write: no network traffic.
fn node_connected(node: Node) {
    // aside: the readers of a mailbox go on in the thread that writes it, and the jobs must not run inside the send that
    // opened the connection
    crate::sched::spawn_after(std::time::Duration::ZERO, Box::new(move || put_mailbox(Ping(node))));
}

/// Opens a TCP connection to `node` and does the handshake
#[cfg(not(target_arch = "wasm32"))]
fn open_socket(my: &Node, node: &Node) -> Stream {
    crate::sched::blocking(|| {
    let tcp = connect_tcp(node).unwrap_or_else(|e| throw(ConnectionError { msg: format!("no connection: {e}"), node: node.clone() }));
    let mut stream = Stream::connect(tcp, &node.host)
        .unwrap_or_else(|e| throw(ConnectionError { msg: format!("no secure connection: {e}"), node: node.clone() }));
    let refused = |msg: String| -> ! { throw(ConnectionError { msg, node: node.clone() }) };
    stream.write_all(handshake_line(my).as_bytes()).unwrap_or_else(|e| refused(format!("handshake: {e}")));
    let mut ok = [0u8; 2];
    stream.read_exact(&mut ok).unwrap_or_else(|e| refused(format!("handshake: {e}")));
    if &ok != b"OK" {
        refused("connection refused".into());
    }
    stream
    })
}

/// Starts the thread that reads the responses of a connection, with that connection in its state
#[cfg(not(target_arch = "wasm32"))]
fn watch_connection(ctx: &mut Ctx, conn: &Connection, stream: Stream, pool: Arc<Pool>) {
    let old = ctx.get::<Connection>();
    ctx.set(conn.clone());
    // the reader belongs to the connection, which is shared by all the calls to that node: if it hung from the tree of the first
    // call, that tree could never become quiet (and a `collect` around the call would never end)
    free_threads(fork(read_messages(Arc::new(Mutex::new(BufReader::new(stream))), conn.clone(), Some(pool)))).run(ctx);
    match old {
        Some(o) => ctx.set((*o).clone()),
        None => ctx.del::<Connection>(),
    }
}

/// Connects to `node`, or reuses the open connection (`mconnect`)
#[cfg(not(target_arch = "wasm32"))]
pub fn mconnect(node: Node) -> Trans<Connection> {
    Trans::new(move |ctx| {
        let pool = (*ctx.get::<Arc<Pool>>().expect("mconnect: use init_node")).clone();
        if let Some(c) = pool.0.lock().unwrap().get(&node) {
            return Some(c.clone());
        }
        let my = ctx.get::<MyNode>().expect("mconnect: use init_node").0.clone();
        let stream = open_socket(&my, &node);
        let conn = Connection {
            id: gen_new_id(),
            my_node: Arc::new(Mutex::new(my)),
            remote_node: Arc::new(Mutex::new(Some(node.clone()))),
            kind: Arc::new(Mutex::new(Some(ConnKind::Net(Arc::new(Mutex::new(stream.try_clone().unwrap())))))),
            calling: true,
            synchronous: false,
        };
        pool.0.lock().unwrap().insert(node.clone(), conn.clone());
        // the responses arrive through the same connection: a thread reads them
        watch_connection(ctx, &conn, stream, pool);
        node_connected(node.clone());
        Some(conn)
    })
}

/// If the other end closed the connection, opens it again (the node may have been restarted). The connection keeps its
/// identity, so what is indexed by it (the last closure reached) is still valid.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn reconnect_if_closed(ctx: &mut Ctx, conn: &Connection) {
    if conn.kind.lock().unwrap().is_some() {
        return;
    }
    let node = conn.remote_node.lock().unwrap().clone().expect("reconnect: no remote node");
    let pool = (*ctx.get::<Arc<Pool>>().expect("reconnect: use init_node")).clone();
    let my = ctx.get::<MyNode>().expect("reconnect: use init_node").0.clone();
    let stream = open_socket(&my, &node);
    *conn.kind.lock().unwrap() = Some(ConnKind::Net(Arc::new(Mutex::new(stream.try_clone().unwrap()))));
    pool.0.lock().unwrap().insert(node.clone(), conn.clone());
    watch_connection(ctx, conn, stream, pool);
    node_connected(node);
}

/// Accepts connections from other nodes and reads their messages (`listen`). It never returns a result.
pub fn listen(node: Node) -> Trans<()> {
    // all the interfaces, whatever the host name of the node (`listenOn` of the original): a node called `localhost` that
    // listened only at the first address of that name would be unreachable for a client that tries the other one
    let listener = Arc::new(TcpListener::bind(("0.0.0.0", node.port)).unwrap_or_else(|e| panic!("resource busy: {node:?}: {e}")));
    println!("Connected to port: \"{}\"", node.port);
    let accepted = wait_events(move || {
        let stream = listener.accept().expect("accept").0;
        // a response is sent in several small writes (headers, chunks, the last chunk): without this the ones that follow
        // the first wait for its ACK, which a client that reuses the connection delays (40 ms)
        let _ = stream.set_nodelay(true);
        Arc::new(Mutex::new(Some(stream)))
    });
    tdo! {
        let stream = accepted;
        when_readable(stream.clone());
        serve_connection(stream)
    }
}

/// Whether this node has started TLS (`init_tls`)
fn tls_on() -> bool {
    #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
    return tls_enabled();
    #[cfg(not(all(feature = "tls", not(target_arch = "wasm32"))))]
    false
}

/// Whether this node has started TLS with certificates in both ends (`init_tls_mutual`)
fn mutual_tls() -> bool {
    #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
    return tls_mutual_enabled();
    #[cfg(not(all(feature = "tls", not(target_arch = "wasm32"))))]
    false
}

/// Whether the other end of `conn` can be the node of `host`: with mutual TLS, only if its certificate says so
pub(crate) fn peer_may_be(conn: &Connection, host: &str) -> bool {
    if !mutual_tls() {
        return true;
    }
    let kind = conn.kind.lock().unwrap().clone();
    match kind {
        Some(ConnKind::Net(s)) => s.lock().unwrap().peer_is(host),
        Some(ConnKind::Self_) => true,
        _ => false,
    }
}

/// The host of the node at the other end of the current connection, as its certificate proves it. With mutual TLS
/// (`init_tls_mutual`) only: it gives no result without it, or if the connection is not with a node. It is what a program
/// uses to decide what each node can ask for:
///
/// ```ignore
/// let peer = local(get_peer());
/// if peer == "admin.example.com" { shutdown() } else { cempty() }
/// ```
pub fn get_peer() -> Trans<String> {
    Trans::new(|ctx| {
        if !mutual_tls() {
            return None;
        }
        let conn = ctx.get::<Connection>()?;
        let host = conn.remote_node.lock().unwrap().as_ref()?.host.clone();
        let kind = conn.kind.lock().unwrap().clone();
        match kind {
            Some(ConnKind::Net(s)) if s.lock().unwrap().peer_is(&host) => Some(host),
            _ => None,
        }
    })
}

/// The first line of a connection tells what it is: a node (`CLOS <cookie> b`) or an HTTP client
fn serve_connection(stream: Arc<Mutex<Option<TcpStream>>>) -> Trans<()> {
    Trans::new(move |ctx| {
        // a client that does not complete the handshake only loses its own connection
        let tcp = stream.lock().unwrap().take()?;
        let stream = if tls_on() { crate::sched::blocking(|| Stream::accept(tcp)) } else { Stream::accept(tcp) }.ok()?;
        // with mutual TLS nothing is served in plain, to nodes or to browsers
        if mutual_tls() && !stream.is_encrypted() {
            return None;
        }
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        read_ready(&stream, || reader.read_line(&mut line)).ok()?;
        if !line.starts_with("CLOS") {
            return serve_http(ctx, stream, reader, line);
        }
        // with TLS on, the connections of other nodes must be encrypted: the cookie does not hide anything on the network
        if !stream.is_encrypted() && tls_on() {
            let _ = (&stream).write_all(b"NOK");
            return None;
        }
        // CLOS <cookie> b \r\nHost: h\r\nPort: p\r\n\r\n
        let (mut host, mut port) = (String::new(), 0u16);
        let their_cookie = line.split_whitespace().nth(1).unwrap_or("").to_string();
        if their_cookie != *cluster_cookie().lock().unwrap() {
            let _ = (&stream).write_all(b"NOK");
            return None;
        }
        loop {
            line.clear();
            read_ready(&stream, || reader.read_line(&mut line)).ok()?;
            match line.trim_end().split_once(": ") {
                Some(("Host", h)) => host = h.into(),
                Some(("Port", p)) => port = p.parse().ok()?,
                _ if line.trim().is_empty() => break,
                _ => {}
            }
        }
        // the cookie says that it is of the cluster; the certificate, that it is the node that it says
        if mutual_tls() && !stream.peer_is(&host) {
            let _ = (&stream).write_all(b"NOK");
            return None;
        }
        (&stream).write_all(b"OK").ok()?;
        let my = ctx.get::<MyNode>().expect("listen: use init_node").0.clone();
        let conn = Connection {
            id: gen_new_id(),
            my_node: Arc::new(Mutex::new(my)),
            remote_node: Arc::new(Mutex::new(Some(Node { host, port }))),
            kind: Arc::new(Mutex::new(Some(ConnKind::Net(Arc::new(Mutex::new(stream)))))),
            calling: false,
            synchronous: false,
        };
        ctx.set(conn.clone());
        let caller = conn.remote_node.lock().unwrap().clone();
        if let Some(caller) = caller {
            node_connected(caller);
        }
        read_messages(Arc::new(Mutex::new(reader)), conn, None).run(ctx)
    })
}

/// Serves the requests of an HTTP client: each one goes on in its own thread (`parMany cutHTTPRequest`)
fn serve_http(ctx: &mut Ctx, stream: Stream, mut reader: BufReader<Stream>, first_line: String) -> Option<()> {
    // the first request tells whether it is a browser that opens a WebSocket (`isWebSocketsReq`)
    let first_request = read_ready(&stream, || read_request(&mut reader, Some(first_line)))?;
    if let Some(key) = ws::upgrade_key(&first_request.head) {
        return serve_websocket(ctx, stream, reader, key);
    }
    let watched = stream.try_clone().unwrap();
    let reader = Arc::new(Mutex::new(reader));
    let first = Arc::new(Mutex::new(Some(first_request)));
    let (pending_first, pending) = (first.clone(), reader.clone());
    let ready = move || pending_first.lock().unwrap().is_some() || !pending.lock().unwrap().buffer().is_empty();
    let requests = parallel_socket(watched, ready, move || match first.lock().unwrap().take().or_else(|| read_request(&mut reader.lock().unwrap(), None)) {
        Some(r) => StreamData::More(r),
        None => StreamData::Done,
    });
    let stream = Arc::new(HttpSock::new(stream));
    // when the reader has ended (the client closed its side) and no request is left, the connection is closed
    let closer = stream.clone();
    let close_when_idle = on_finish_with(false, move |_| {
        let closer = closer.clone();
        lift(move || closer.shutdown())
    });
    let serve = tdo! {
        [stream]
        let sd = requests.clone();
        serve_request(stream, sd)
    };
    tdo! {
        [serve]
        close_when_idle.clone();
        serve
    }
    .run(ctx)
}

/// A browser opened a WebSocket: the messages of the nodes go in text frames (`Node2Web`). The browser is a node of its own,
/// `webnode`, that this one knows only while the connection lives.
fn serve_websocket(ctx: &mut Ctx, stream: Stream, reader: BufReader<Stream>, key: String) -> Option<()> {
    (&stream).write_all(ws::handshake_response(&key).as_bytes()).ok()?;
    let my = ctx.get::<MyNode>().expect("listen: use init_node").0.clone();
    let id = gen_new_id();
    let watched = stream.try_clone().unwrap();
    let writer = Arc::new(Mutex::new(stream));
    let conn = Connection {
        id,
        my_node: Arc::new(Mutex::new(my)),
        remote_node: Arc::new(Mutex::new(Some(Node { host: "webnode".into(), port: id as u16 }))),
        kind: Arc::new(Mutex::new(Some(ConnKind::WebSocket(writer.clone())))),
        calling: false,
        synchronous: false,
    };
    ctx.set(conn.clone());
    let reader = Arc::new(Mutex::new(reader));
    let pending = reader.clone();
    let frames = parallel_socket(watched, move || !pending.lock().unwrap().buffer().is_empty(), move || match ws::read_text(&mut *reader.lock().unwrap(), &mut ws::SharedWriter(writer.clone())) {
        Some(m) => StreamData::More(m),
        None => {
            *conn.kind.lock().unwrap() = None;
            StreamData::Done
        }
    });
    tdo! {
        let sd = frames;
        process_frame(sd)
    }
    .run(ctx)
}

/// Serves one request of the connection, in its own thread
fn serve_request(stream: Arc<HttpSock>, sd: StreamData<HttpRequest>) -> Trans<()> {
    Trans::new(move |ctx| {
        let (StreamData::More(req) | StreamData::Last(req)) = &sd else { return None };
        handle_request(ctx, stream.clone(), req.clone());
        None
    })
}

/// Routes a request to the continuation point it addresses (`listenNew`, the HTTP branch)
fn handle_request(ctx: &mut Ctx, stream: Arc<HttpSock>, req: HttpRequest) {
    let my = ctx.get::<MyNode>().expect("listen: use init_node").0.clone();
    let head = req.head;
    let path = unescape(head.uri.trim_start_matches('/'));
    let first = path.split('/').next().unwrap_or("");
    // the browser asks for the icon of every page: it is served if `./static` has it, and it is a 404 if not (it is not a closure)
    if matches!(first, "" | "file" | "index.html" | "favicon.ico") {
        serve_page(&stream, &path);
        return;
    }
    if matches!(first, "api" | "relay") {
        // the REST api and the relay are not served by this node
        stream.write(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        return;
    }
    let body = if head.method == "POST" { format!("/{}", String::from_utf8_lossy(&req.body)) } else { String::new() };
    let cookie = cookie_of(&head, "state");
    let target = format!("{path}{body}");
    let mut routed = route(&target, cookie.as_deref());
    // a cookie that names a session that this node does not know at all (from another run, or from another node of the same
    // host: the cookies do not depend on the port) is ignored, as if the request had none. The original answers with an error.
    // A known session where the closure does not exist is a consumed endpoint: that one gets no answer.
    if cookie.is_some() && cookie.as_deref() == Some(routed.1.as_str()) && !closures(ctx).knows_session(&routed.1) {
        routed = route(&target, None);
    }
    let (clos_to, sess_to, clos_from, sess_from, rest) = routed;
    let closing = head.version == "HTTP/1.0" || head.get("Connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
    let name = format!("httpnode-{}", sess_to.trim_start_matches('#').split('-').next_back().unwrap_or(""));
    let conn = Connection {
        id: gen_new_id(),
        my_node: Arc::new(Mutex::new(my)),
        remote_node: Arc::new(Mutex::new(Some(Node { host: name, port: 0 }))),
        kind: Arc::new(Mutex::new(Some(ConnKind::Http(stream.clone())))),
        calling: false,
        synchronous: false,
    };
    let request = conn.id;
    ctx.set(conn);
    ctx.set(head);
    stream.start_response(request, closing);
    // the response is open until the computation that serves the request ends it (see `end_with_response`)
    process_message(ctx, Wire { last: false, clos_to, sess_to, clos_from, sess_from, logs: vec![Fragment::text(rest)] });
}
