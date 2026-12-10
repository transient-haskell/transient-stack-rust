//! Secure communications (`Transient.TLS` of the Haskell version). After `init_tls` every connection between nodes is encrypted, and
//! the node also accepts `https` and `wss` from the browsers: the first byte of a connection (`0x16`, the start of a TLS handshake)
//! tells it from a plain one.
//!
//! ```ignore
//! init_tls("cert.pem", "key.pem")      // the certificate and the key of this node
//! ```
//!
//! What is different from the Haskell version:
//!
//! * Only TLS 1.3 and 1.2, with the suites of `ring`. Haskell offered TLS 1.0 to 1.2 with SHA-1 and CBC suites.
//! * The node does not accept a plain connection of another node once TLS is on (the connections of browsers, `http`, still can be
//!   plain). Haskell accepted both.
//! * `init_tls_verified` also checks the certificate of the node that is called against a certificate authority (or the certificate
//!   itself, if it is self-signed). Like Haskell, `init_tls` encrypts and does not verify who is at the other end, which stops
//!   whoever listens to the network and not whoever impersonates a node.
//! * `init_tls_mutual` also checks the certificate of the node that calls (it is new, Haskell does not have it). Each node has a
//!   certificate signed by the authority of the cluster, nothing is served in plain, and the host that a node says it is must be in its
//!   certificate.
//!
//! The certificates for `init_tls_mutual`. The authority is your own: whoever has `ca-key.pem` can admit nodes, so it is not in any
//! node. `ca.pem` is not secret and every node has it. Once:
//!
//! ```text
//! openssl req -x509 -newkey rsa:2048 -nodes -keyout ca-key.pem -out ca.pem -days 3650 -subj "/CN=cluster"
//! ```
//!
//! For each host:
//!
//! ```text
//! openssl req -newkey rsa:2048 -nodes -keyout node-key.pem -out node.csr -subj "/CN=host1"
//! openssl x509 -req -in node.csr -CA ca.pem -CAkey ca-key.pem -CAcreateserial -days 365 -out node-cert.pem \
//!         -extfile <(printf "subjectAltName=DNS:host1\nbasicConstraints=CA:FALSE\n")
//! ```
//!
//! A self-signed certificate for testing:
//!
//! ```text
//! openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 365 -subj "/CN=localhost" \
//!         -addext "subjectAltName=DNS:localhost,IP:127.0.0.1"
//! ```

use super::*;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::{ParsedCertificate, WebPkiClientVerifier};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, ServerConfig, ServerConnection, SignatureScheme};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::sync::RwLock;

/// What a node needs to speak TLS: the configuration of the two ends
struct Settings {
    server: Arc<ServerConfig>,
    client: Arc<ClientConfig>,
    /// both ends show a certificate (`init_tls_mutual`)
    mutual: bool,
}

static SETTINGS: RwLock<Option<Arc<Settings>>> = RwLock::new(None);

fn settings() -> Option<Arc<Settings>> {
    SETTINGS.read().unwrap().clone()
}

/// Whether `init_tls` has been called
pub fn tls_enabled() -> bool {
    settings().is_some()
}

/// Whether `init_tls_mutual` has been called
pub fn tls_mutual_enabled() -> bool {
    settings().is_some_and(|s| s.mutual)
}

/// Starts TLS with the files `cert.pem` and `key.pem` of the current directory (`initTLS`)
pub fn init_tls_default() -> Trans<()> {
    init_tls("cert.pem", "key.pem")
}

/// Starts TLS with a certificate and a key (`initTLS'`). From then on every connection to another node is encrypted, and the node accepts
/// `https` and `wss`. The certificate of the node that is called is not verified: see `init_tls_verified`
pub fn init_tls(cert: impl AsRef<Path> + Send + Sync + 'static, key: impl AsRef<Path> + Send + Sync + 'static) -> Trans<()> {
    Trans::new(move |_| {
        install(cert.as_ref(), key.as_ref(), None, false);
        Some(())
    })
}

/// Like `init_tls`, and the certificate of the node that is called must be signed by one of the certificates of `trusted` (a PEM file),
/// and be valid for the host that is called. A self-signed certificate is its own authority
pub fn init_tls_verified(
    cert: impl AsRef<Path> + Send + Sync + 'static,
    key: impl AsRef<Path> + Send + Sync + 'static,
    trusted: impl AsRef<Path> + Send + Sync + 'static,
) -> Trans<()> {
    Trans::new(move |_| {
        install(cert.as_ref(), key.as_ref(), Some(trusted.as_ref()), false);
        Some(())
    })
}

/// Like `init_tls_verified`, and it is checked in both directions: a node that calls this one must also show a certificate signed by
/// one of the certificates of `trusted`, valid for the host that it says it is. Nothing is served in plain: the browsers have to use
/// `https` and `wss` (they do not need a certificate). All the nodes of a cluster have to use it.
///
/// `trusted` is the authority of your own cluster. With the one of a public authority anybody could get a certificate.
pub fn init_tls_mutual(
    cert: impl AsRef<Path> + Send + Sync + 'static,
    key: impl AsRef<Path> + Send + Sync + 'static,
    trusted: impl AsRef<Path> + Send + Sync + 'static,
) -> Trans<()> {
    Trans::new(move |_| {
        install(cert.as_ref(), key.as_ref(), Some(trusted.as_ref()), true);
        Some(())
    })
}

/// The certificates of a PEM file, as the authorities that are trusted
fn authorities(ca: &Path) -> Arc<RootCertStore> {
    let mut roots = RootCertStore::empty();
    for c in CertificateDer::pem_file_iter(ca).unwrap_or_else(|e| panic!("TLS: the authority {ca:?}: {e}")) {
        roots.add(c.unwrap_or_else(|e| panic!("TLS: the authority {ca:?}: {e}"))).unwrap_or_else(|e| panic!("TLS: the authority {ca:?}: {e}"));
    }
    Arc::new(roots)
}

fn install(cert: &Path, key: &Path, trusted: Option<&Path>, mutual: bool) {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let versions = [&rustls::version::TLS13, &rustls::version::TLS12];
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .unwrap_or_else(|e| panic!("TLS: the certificate {cert:?}: {e}"))
        .collect::<Result<_, _>>()
        .unwrap_or_else(|e| panic!("TLS: the certificate {cert:?}: {e}"));
    let key = PrivateKeyDer::from_pem_file(key).unwrap_or_else(|e| panic!("TLS: the key {key:?}: {e}"));
    let roots = trusted.map(authorities);
    let mismatch = |e: rustls::Error| -> ! { panic!("TLS: the certificate and the key do not match: {e}") };
    let server = ServerConfig::builder_with_provider(provider.clone()).with_protocol_versions(&versions).expect("TLS: versions");
    let server = match &roots {
        // a client without a certificate completes the handshake, because it can be a browser: a node without it is refused later,
        // when it says that it is a node. A certificate that is not signed by the authority fails the handshake
        Some(roots) if mutual => server.with_client_cert_verifier(
            WebPkiClientVerifier::builder_with_provider(roots.clone(), provider.clone())
                .allow_unauthenticated()
                .build()
                .unwrap_or_else(|e| panic!("TLS: the authority: {e}")),
        ),
        _ => server.with_no_client_auth(),
    };
    let server = server.with_single_cert(certs.clone(), key.clone_key()).unwrap_or_else(|e| mismatch(e));
    let builder = ClientConfig::builder_with_provider(provider.clone()).with_protocol_versions(&versions).expect("TLS: versions");
    let client = match roots {
        Some(roots) if mutual => builder.with_root_certificates(roots).with_client_auth_cert(certs, key).unwrap_or_else(|e| mismatch(e)),
        Some(roots) => builder.with_root_certificates(roots).with_no_client_auth(),
        None => builder.dangerous().with_custom_certificate_verifier(Arc::new(Unverified(provider))).with_no_client_auth(),
    };
    *SETTINGS.write().unwrap() = Some(Arc::new(Settings { server: Arc::new(server), client: Arc::new(client), mutual }));
}

/// Accepts any certificate, but checks that the peer has the key of the one that it presents: what Haskell does (it encrypts and does
/// not verify who is there)
#[derive(Debug)]
struct Unverified(Arc<CryptoProvider>);

impl ServerCertVerifier for Unverified {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the connection

/// A TLS connection over a TCP socket. The raw socket is read and written through two handles, and `conn` (the state of the protocol)
/// is locked only while bytes are handed to it or taken from it: the thread that reads waits for the network **without** holding it,
/// so the threads that write are not blocked by it
pub(crate) struct Shared {
    conn: Mutex<rustls::Connection>,
    raw_read: Mutex<TcpStream>,
    raw_write: Mutex<TcpStream>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TLS connection")
    }
}

fn error(e: rustls::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e)
}

impl Shared {
    fn new(conn: rustls::Connection, tcp: TcpStream) -> io::Result<Shared> {
        Ok(Shared { conn: Mutex::new(conn), raw_read: Mutex::new(tcp.try_clone()?), raw_write: Mutex::new(tcp) })
    }

    /// Sends to the network what the protocol has ready
    fn flush(&self, conn: &mut rustls::Connection) -> io::Result<()> {
        while conn.wants_write() {
            conn.write_tls(&mut *self.raw_write.lock().unwrap())?;
        }
        Ok(())
    }

    pub(crate) fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            {
                let mut conn = self.conn.lock().unwrap();
                match conn.reader().read(buf) {
                    Ok(n) => return Ok(n), // 0: the other end closed it properly
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(0), // closed without the notification
                    Err(e) => return Err(e),
                }
            }
            // nothing to read yet: wait for the network without the lock
            let mut raw = [0u8; 16 * 1024];
            let n = self.raw_read.lock().unwrap().read(&mut raw)?;
            if n == 0 {
                return Ok(0);
            }
            let mut conn = self.conn.lock().unwrap();
            let mut pending = &raw[..n];
            while !pending.is_empty() {
                conn.read_tls(&mut pending)?;
                let processed = conn.process_new_packets();
                self.flush(&mut conn)?; // the answers of the protocol, and the alert if it failed
                processed.map_err(error)?;
            }
        }
    }

    pub(crate) fn write(&self, buf: &[u8]) -> io::Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        conn.writer().write_all(buf)?;
        self.flush(&mut conn)?;
        Ok(buf.len())
    }

    /// Whether the other end showed a certificate for `host`. The handshake has already checked that a trusted authority signed it and
    /// that the other end has its key
    pub(crate) fn peer_is(&self, host: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        let Some(cert) = conn.peer_certificates().and_then(|c| c.first()) else { return false };
        let (Ok(cert), Ok(name)) = (ParsedCertificate::try_from(cert), ServerName::try_from(host)) else { return false };
        rustls::client::verify_server_name(&cert, &name).is_ok()
    }

    pub(crate) fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        {
            let mut conn = self.conn.lock().unwrap();
            conn.send_close_notify();
            let _ = self.flush(&mut conn);
        }
        self.raw_write.lock().unwrap().shutdown(how)
    }
}

/// Does the handshake until the connection can carry data
fn handshake(conn: &mut rustls::Connection, tcp: &mut TcpStream) -> io::Result<()> {
    while conn.is_handshaking() {
        conn.complete_io(tcp)?;
    }
    Ok(())
}

/// The calling end: the node `host` is called over TLS (`maybeClientTLSHandshake`)
pub(crate) fn connect(mut tcp: TcpStream, host: &str) -> io::Result<Arc<Shared>> {
    let s = settings().expect("TLS is not started: init_tls");
    let name = ServerName::try_from(host.to_string()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut conn = rustls::Connection::Client(ClientConnection::new(s.client.clone(), name).map_err(error)?);
    handshake(&mut conn, &mut tcp)?;
    Ok(Arc::new(Shared::new(conn, tcp)?))
}

/// The called end: a client that sent a TLS handshake (`maybeTLSServerHandshake`)
pub(crate) fn accept(mut tcp: TcpStream) -> io::Result<Arc<Shared>> {
    let s = settings().expect("TLS is not started: init_tls");
    let mut conn = rustls::Connection::Server(ServerConnection::new(s.server.clone()).map_err(error)?);
    handshake(&mut conn, &mut tcp)?;
    Ok(Arc::new(Shared::new(conn, tcp)?))
}
