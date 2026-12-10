//! The socket of a connection between nodes, of a browser (HTTP, WebSocket) or of any client: plain TCP or, with the feature `tls`,
//! TCP under TLS. The rest of the network code reads and writes a `Stream` and does not know which one it is.
//!
//! A `Stream` can be cloned: the clones are handles of the same connection, one for the thread that reads and the others for the
//! ones that write (`try_clone` of `TcpStream`).

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};

#[derive(Debug)]
pub struct Stream(Inner);

#[derive(Debug)]
enum Inner {
    Plain(TcpStream),
    #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
    Tls(std::sync::Arc<crate::tls::Shared>),
}

impl Stream {
    /// A connection without encryption
    pub fn new(tcp: TcpStream) -> Stream {
        // a response is written in pieces (head, chunks): without this the second piece waits for the ACK of the first (40 ms)
        let _ = tcp.set_nodelay(true);
        Stream(Inner::Plain(tcp))
    }

    /// The socket of a call to `host`: encrypted if `init_tls` has been called, and then it fails if the other end does not speak TLS
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn connect(tcp: TcpStream, host: &str) -> io::Result<Stream> {
        #[cfg(feature = "tls")]
        if crate::tls::tls_enabled() {
            return Ok(Stream(Inner::Tls(crate::tls::connect(tcp, host)?)));
        }
        let _ = host;
        Ok(Stream::new(tcp))
    }

    /// The socket of a client that connected to this node: if it starts with a TLS handshake (the byte `0x16`) and TLS is on, the
    /// handshake is done (`maybeTLSServerHandshake`). Anything else is plain
    pub(crate) fn accept(tcp: TcpStream) -> io::Result<Stream> {
        #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
        if crate::tls::tls_enabled() {
            let mut first = [0u8; 1];
            if tcp.peek(&mut first)? == 1 && first[0] == 0x16 {
                return Ok(Stream(Inner::Tls(crate::tls::accept(tcp)?)));
            }
        }
        Ok(Stream::new(tcp))
    }

    /// The socket, if it is not encrypted
    pub(crate) fn plain_socket(&self) -> Option<&TcpStream> {
        match &self.0 {
            Inner::Plain(s) => Some(s),
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(_) => None,
        }
    }

    /// Whether what travels through it is encrypted
    pub fn is_encrypted(&self) -> bool {
        match &self.0 {
            Inner::Plain(_) => false,
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(_) => true,
        }
    }

    /// Whether the other end showed a certificate for `host`. Never in a plain connection
    pub(crate) fn peer_is(&self, host: &str) -> bool {
        match &self.0 {
            Inner::Plain(_) => {
                let _ = host;
                false
            }
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(s) => s.peer_is(host),
        }
    }

    /// Another handle of the same connection
    pub fn try_clone(&self) -> io::Result<Stream> {
        match &self.0 {
            Inner::Plain(s) => Ok(Stream(Inner::Plain(s.try_clone()?))),
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(s) => Ok(Stream(Inner::Tls(s.clone()))),
        }
    }

    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        match &self.0 {
            Inner::Plain(s) => s.shutdown(how),
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(s) => s.shutdown(how),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.0 {
            Inner::Plain(s) => s.read(buf),
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self).write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        (&*self).flush()
    }
}

/// `&Stream` writes too, like `&TcpStream`: the handshakes write while another handle reads
impl Write for &Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &self.0 {
            Inner::Plain(s) => (&*s).write(buf),
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match &self.0 {
            Inner::Plain(s) => (&*s).flush(),
            #[cfg(all(feature = "tls", not(target_arch = "wasm32")))]
            Inner::Tls(_) => Ok(()), // what is written goes out at once
        }
    }
}
