//! The HTTP side of the node (`listenNew` and friends in `Transient.Move.Internals`): a node listens for other nodes and for
//! HTTP clients on the same port. The first line tells them apart: `CLOS ...` is a node; anything else is a request.
//!
//! A request to `/<closure>/<params>` is a message to the continuation point (endpoint) with that name; the params are
//! the rest of the log that the continuation reads (`logged` reads the values from the path). The response is chunked
//! JSON that stays open: each `minput`/`moutput` reached by the continuation adds a chunk.

use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use crate::Stream;

/// The request line and the headers of the HTTP request being served (`HTTPHeaders`)
#[derive(Clone, Debug, Default)]
pub struct HttpHeaders {
    pub method: String,
    pub uri: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
}

impl HttpHeaders {
    /// A header by name, ignoring case
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The longest line and the most headers of a request that are accepted
const MAX_LINE: u64 = 8 << 10;
const MAX_HEADERS: usize = 100;

/// A request: its headers and the body
#[derive(Clone)]
pub struct HttpRequest {
    pub head: HttpHeaders,
    pub body: Vec<u8>,
}

/// Reads one request. `first_line` is the request line if it was already read (to tell nodes from clients).
pub(crate) fn read_request(reader: &mut BufReader<Stream>, first_line: Option<String>) -> Option<HttpRequest> {
    let line = match first_line {
        Some(l) => l,
        None => {
            let mut l = String::new();
            if reader.by_ref().take(MAX_LINE).read_line(&mut l).ok()? == 0 {
                return None;
            }
            l
        }
    };
    let mut parts = line.trim_end().splitn(3, ' ');
    let (method, uri, version) = (parts.next()?.to_string(), parts.next()?.to_string(), parts.next().unwrap_or("HTTP/1.1").to_string());
    let mut headers = Vec::new();
    loop {
        let mut l = String::new();
        reader.by_ref().take(MAX_LINE).read_line(&mut l).ok()?;
        if headers.len() >= MAX_HEADERS {
            return None;
        }
        let l = l.trim_end();
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':')?;
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let head = HttpHeaders { method, uri, version, headers };
    let mut body = Vec::new();
    if head.method == "POST" {
        if let Some(len) = head.get("Content-Length").and_then(|l| l.parse::<usize>().ok()) {
            if len > crate::net::MAX_MESSAGE {
                return None;
            }
            body = vec![0; len];
            reader.read_exact(&mut body).ok()?;
        }
    }
    Some(HttpRequest { head, body })
}

/// Decodes `%XX` escapes (`unEscapeString`)
pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The value of a cookie in the `Cookie` header (`getCookie`)
pub fn cookie_of(head: &HttpHeaders, name: &str) -> Option<String> {
    let all = head.get("Cookie")?;
    all.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
}

/// The addressing of a request: the session and closure of the receiver, the session and closure to respond to, and what
/// remains of the path, which is the rest of the log. There are several formats (`listenNew`):
///
/// * `/<closure>/<session>/<this closure>/<session>/...`: everything is given
/// * `/<closure>/T<session>/...`: the session of the receiver
/// * `/<closure>/S<session>/...`: the endpoint of another session; with the cookie of the caller it is a jump (`#`)
/// * `/<closure>/...` with the `state` cookie: the session of the cookie
/// * `/<closure>/...` without a cookie: session 0
///
/// A parameter that starts with `T` or `S` is taken as a session, as in the original.
pub(crate) fn route(path: &str, cookie: Option<&str>) -> (String, String, String, String, String) {
    // the closure is up to the first '/'
    let (closure, params) = match path.split_once('/') {
        Some((c, p)) => (c.to_string(), p),
        None => (path.to_string(), ""),
    };
    // everything given: <session>/<closure>/<session>/
    let seg: Vec<&str> = params.splitn(4, '/').collect();
    if seg.len() == 4 {
        return (closure, seg[0].into(), seg[1].into(), seg[2].into(), seg[3].into());
    }
    if let Some(rest) = params.strip_prefix('T') {
        let (s1, tail) = rest.split_once('/').map_or((rest, ""), |(a, b)| (a, b));
        let rest_of = if rest.contains('/') { format!("/{tail}") } else { String::new() };
        return (closure, s1.into(), "0".into(), "0".into(), rest_of);
    }
    if let Some(rest) = params.strip_prefix('S') {
        let (s1, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let s1 = format!("#{s1}-{}", cookie.unwrap_or("0"));
        return (closure, s1, "0".into(), "0".into(), tail.into());
    }
    if let Some(c) = cookie {
        return (closure, c.into(), "0".into(), "0".into(), params.into());
    }
    (closure, "0".into(), "0".into(), "0".into(), params.into())
}

/// The type of a file by its extension (`defaultMimeLookup`, the usual ones)
fn mime_of(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or("") {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "application/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "txt" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Serves a file of the directory `./static` of the node (`servePage`): `/` and `/index.html` are `index.html`, and
/// `/file/<name>` is `<name>`. The response is HTTP/1.0 and closes the connection. A path with `..` is not served (the
/// original only dropped the dots at the start of the path).
///
/// The original also sets a `state` cookie when the request has none, so that the browser has a session from the page.
/// Here it does not: the session is created by the first endpoint that the page calls (`init_session`), and a cookie
/// that the node did not create names a session whose endpoints do not exist, so the first call would fail.
pub(crate) fn serve_page(stream: &HttpSock, path: &str) {
    let file = match path.split_once('/') {
        Some(("file", rest)) if !rest.is_empty() => rest,
        _ if path.is_empty() => "index.html",
        _ => path,
    };
    let file = file.trim_start_matches('.');
    let content = (!file.split('/').any(|c| c == "..")).then(|| std::fs::read(format!("./static/{file}")).ok()).flatten();
    let Some(content) = content else {
        stream.write(b"HTTP/1.0 404 Not Found\r\nContent-Length: 13\r\nConnection: close\r\n\r\nNot Found 404");
        return;
    };
    let response = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        mime_of(file),
        content.len()
    );
    stream.write(response.as_bytes());
    stream.write(&content);
    stream.shutdown();
}

/// A chunk of the response with one JSON value (`jsonChunk`). The value ends with a line feed: a client that reads the
/// response as a stream (the browser does) does not see where a chunk ends, so two numbers sent one after the other would
/// be read as one.
pub(crate) fn chunk(body: &str) -> String {
    format!("{:X}\r\n{body}\n\r\n", body.len() + 1)
}

/// The head of the response of a request that is routed to its continuation point: the response is chunked JSON. The
/// headers are left open, without the blank line that ends them, so that the cookies that the program sets go inside them
/// (`HttpSock`).
fn response_head(status: u16) -> String {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "Status",
    };
    format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n")
}

/// The response that is open in a connection
struct Response {
    /// the identifier of the `Connection` of its request
    request: usize,
    /// the status line and the fixed headers are not written until the first byte of the response: until then the program
    /// can change the status (`set_status`)
    status: Option<u16>,
    /// the headers are not ended yet: the cookies still fit in them
    head_open: bool,
    /// the client asked to close the connection after the response (`Connection: close`, HTTP/1.0)
    close: bool,
}

/// The socket of an HTTP client and the response that is open in it, if any
pub struct HttpSock {
    stream: Mutex<Stream>,
    /// it is held while writing, so that nothing is written after the end of a response
    response: Mutex<Option<Response>>,
}

impl std::fmt::Debug for HttpSock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HttpSock")
    }
}

impl HttpSock {
    pub(crate) fn new(stream: Stream) -> HttpSock {
        HttpSock { stream: Mutex::new(stream), response: Mutex::new(None) }
    }

    /// Writes bytes as they are
    pub(crate) fn write(&self, bytes: &[u8]) {
        let _ = self.stream.lock().unwrap().write_all(bytes);
    }

    /// Sends the start of the response of a request and leaves its headers open
    pub(crate) fn start_response(&self, request: usize, close: bool) {
        *self.response.lock().unwrap() = Some(Response { request, status: Some(200), head_open: true, close });
    }

    /// Writes the status line and the fixed headers of the response, if they are not written yet
    fn write_head(&self, r: &mut Response) {
        if let Some(status) = r.status.take() {
            self.write(response_head(status).as_bytes());
        }
    }

    /// Changes the status of the response of that request. It counts until the first byte of the response is written
    pub(crate) fn set_status(&self, request: usize, code: u16) {
        if let Some(r) = self.response.lock().unwrap().as_mut().filter(|r| r.request == request && r.status.is_some()) {
            r.status = Some(code);
        }
    }

    /// Writes the head of the response now, with the status that it has: a stream must not make the client wait for the
    /// first message to know that the response has started
    pub(crate) fn flush_head(&self, request: usize) {
        if let Some(r) = self.response.lock().unwrap().as_mut().filter(|r| r.request == request) {
            self.write_head(r);
        }
    }

    /// Whether the response of that request is still open
    pub(crate) fn is_open(&self, request: usize) -> bool {
        self.response.lock().unwrap().as_ref().is_some_and(|r| r.request == request)
    }

    /// Ends the response of that request, if it is open: the headers, if they are still open, and the last chunk
    /// (`endResponse`). The connection stays open for the next request, unless the client asked to close it.
    pub(crate) fn end_response(&self, request: usize) {
        let mut response = self.response.lock().unwrap();
        if let Some(mut r) = response.take_if(|r| r.request == request) {
            self.write_head(&mut r);
            self.write(if r.head_open { b"\r\n0\r\n\r\n" } else { b"0\r\n\r\n" });
            if r.close {
                self.shutdown();
            }
        }
    }

    pub(crate) fn shutdown(&self) {
        let _ = self.stream.lock().unwrap().shutdown(std::net::Shutdown::Both);
    }

    /// The headers of the response of that request are still open, so that a `Set-Cookie` can go in them
    pub(crate) fn headers_open(&self, request: usize) -> bool {
        self.response.lock().unwrap().as_ref().is_some_and(|r| r.request == request && r.head_open)
    }

    /// Ends the headers of the response of that request (the blank line) if they are open
    pub(crate) fn close_headers(&self, request: usize) {
        let mut response = self.response.lock().unwrap();
        if let Some(r) = response.as_mut().filter(|r| r.request == request && r.head_open) {
            r.head_open = false;
            self.write_head(r);
            self.write(b"\r\n");
        }
    }

    /// Sends data of the response of a request: the first thing that is not a header ends the headers (`msend` of an
    /// `HTTP2Node`). What comes after the end of the response is dropped: it would be taken as part of the next one.
    pub(crate) fn send(&self, request: usize, bytes: &str) {
        let mut response = self.response.lock().unwrap();
        if let Some(r) = response.as_mut().filter(|r| r.request == request) {
            self.write_head(r);
            if !bytes.starts_with("Set-Cookie:") && std::mem::take(&mut r.head_open) {
                self.write(b"\r\n");
            }
            self.write(bytes.as_bytes());
        }
    }
}
