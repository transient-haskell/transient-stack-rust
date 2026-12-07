//! The node in the browser (`isBrowserInstance`): it has no listening socket. It connects to its web server through a WebSocket
//! (`Web2Node`), and the messages of the nodes go in text frames, like in the server (`ws.rs`).
//!
//! The browser is a node of its own, `webnode`. The program is the same as the one of the server: `on_browser` and `on_server` tell
//! which part runs where, and `at_remote` goes from the browser to the server and comes back.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, WebSocket};

/// A socket of the page: what is sent before it is open waits for it
struct Socket {
    ws: WebSocket,
    open: bool,
    waiting: Vec<String>,
}

thread_local! {
    static SOCKETS: RefCell<HashMap<usize, Socket>> = RefCell::new(HashMap::new());
}

/// Sends a message through the socket: if it is not open yet it goes when it is
pub(crate) fn send(id: usize, body: &str) {
    SOCKETS.with(|s| {
        let mut sockets = s.borrow_mut();
        let socket = sockets.get_mut(&id).expect("msend: the socket is closed");
        if socket.open {
            socket.ws.send_with_str(body).expect("msend: the socket failed");
        } else {
            socket.waiting.push(body.to_string());
        }
    });
}

/// The node that serves the page (`getWebServerNode`)
pub fn web_server_node() -> Node {
    let location = web_sys::window().expect("window").location();
    let host = location.hostname().expect("hostname");
    let port = location.port().ok().and_then(|p| p.parse().ok()).unwrap_or(80);
    Node { host, port }
}

/// The node of the browser (`createWebNode`)
pub fn web_node() -> Node {
    Node { host: "webnode".into(), port: 0 }
}

/// Connects to the server or reuses the connection (`mconnect`). The socket is opened here and the messages that are sent
/// wait until it is open.
pub fn mconnect(node: Node) -> Trans<Connection> {
    Trans::new(move |ctx| {
        let pool = (*ctx.get::<Arc<Pool>>().expect("mconnect: use init_browser_app")).clone();
        if let Some(c) = pool.0.lock().unwrap().get(&node).filter(|c| c.kind.lock().unwrap().is_some()) {
            return Some(c.clone());
        }
        let conn = open(ctx, &node, &pool);
        Some(conn)
    })
}

/// The connection was closed and a message has to be sent: it is opened again (`reconnect`)
pub(crate) fn reconnect_if_closed(ctx: &mut Ctx, conn: &Connection) {
    if conn.kind.lock().unwrap().is_some() {
        return;
    }
    let node = conn.remote_node.lock().unwrap().clone().expect("reconnect: no remote node");
    let pool = (*ctx.get::<Arc<Pool>>().expect("reconnect: use init_browser_app")).clone();
    let reopened = open(ctx, &node, &pool);
    *conn.kind.lock().unwrap() = reopened.kind.lock().unwrap().clone();
    pool.0.lock().unwrap().insert(node, conn.clone());
}

fn open(ctx: &mut Ctx, node: &Node, pool: &Arc<Pool>) -> Connection {
    let location = web_sys::window().expect("window").location();
    let scheme = if location.protocol().ok().as_deref() == Some("https:") { "wss" } else { "ws" };
    let url = format!("{scheme}://{}:{}{}", node.host, node.port, location.pathname().unwrap_or_else(|_| "/".into()));
    let ws = WebSocket::new(&url).unwrap_or_else(|e| panic!("mconnect: can not open {url}: {e:?}"));
    let id = gen_new_id();
    let my = ctx.get::<MyNode>().expect("mconnect: use init_browser_app").0.clone();
    let conn = Connection {
        id,
        my_node: Arc::new(Mutex::new(my)),
        remote_node: Arc::new(Mutex::new(Some(node.clone()))),
        kind: Arc::new(Mutex::new(Some(ConnKind::Web2Node(id)))),
        calling: true,
        synchronous: false,
    };
    SOCKETS.with(|s| s.borrow_mut().insert(id, Socket { ws: ws.clone(), open: false, waiting: Vec::new() }));
    pool.0.lock().unwrap().insert(node.clone(), conn.clone());

    // the messages of the server go to the continuation points that they name, with the connection in the state
    let mut reader = ctx.clone();
    reader.set(conn.clone());
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        let Some(body) = e.data().as_string() else { return };
        let w = decode(&body).unwrap_or_else(|| panic!("mread: BAD MESSAGE: error deserializing {body}"));
        let mut ctx = reader.clone();
        sched::spawn_after(std::time::Duration::ZERO, Box::new(move || process_message(&mut ctx, w)));
    });
    ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();

    let opened = ws.clone();
    let on_open = Closure::<dyn FnMut()>::new(move || {
        SOCKETS.with(|s| {
            if let Some(socket) = s.borrow_mut().get_mut(&id) {
                socket.open = true;
                for body in std::mem::take(&mut socket.waiting) {
                    opened.send_with_str(&body).expect("msend: the socket failed");
                }
            }
        })
    });
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    on_open.forget();

    // when the server closes it the connection leaves the pool: the next send opens another
    let (closed, pool, node) = (conn.clone(), pool.clone(), node.clone());
    let on_close = Closure::<dyn FnMut()>::new(move || {
        *closed.kind.lock().unwrap() = None;
        pool.0.lock().unwrap().remove(&node);
        SOCKETS.with(|s| s.borrow_mut().remove(&id));
    });
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    on_close.forget();
    conn
}

/// Starts the program in the browser (`initNode` in the browser): the node is `webnode`, the closures are kept in memory, and the
/// program runs inside a wormhole to the server that serves the page.
pub fn init_browser_app<A: Loggable + Send + Sync + 'static>(app: Cloud<A>) -> Trans<A> {
    init_browser_app_to(web_server_node(), app)
}

/// Like `init_browser_app`, to a server that is not the one of the page
pub fn init_browser_app_to<A: Loggable + Send + Sync + 'static>(server: Node, app: Cloud<A>) -> Trans<A> {
    let node = web_node();
    let app = wormhole(server, app).un_cloud();
    tdo! {
        [app]
        init_state(node.clone(), Arc::new(Closures::default()));
        first_cont() | once(());
        abduce();
        app
    }
}
