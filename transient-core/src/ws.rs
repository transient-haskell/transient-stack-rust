//! WebSockets (RFC 6455): the handshake and the frames. The browser talks to its server node this way: each message of the nodes
//! (`SMore/clos/...`) goes in a text frame.
//!
//! SHA-1 and base64 are here because the handshake needs them and nothing else does.

use super::*;
use std::io::{Read, Write};

/// The SHA-1 of the data (RFC 3174)
pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// Base64 with padding (RFC 4648)
pub(crate) fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3)
        .flat_map(|c| {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            (0..4).map(move |i| if i <= c.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
        })
        .collect()
}

/// The answer of the server to the key of the client (`Sec-WebSocket-Accept`)
pub(crate) fn accept_key(key: &str) -> String {
    base64(&sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()))
}

/// The key of the client, if the request is the beginning of a WebSocket (`isWebSocketsReq`)
pub(crate) fn upgrade_key(head: &HttpHeaders) -> Option<String> {
    head.get("Upgrade").filter(|u| u.eq_ignore_ascii_case("websocket"))?;
    head.get("Sec-WebSocket-Key").map(String::from)
}

/// The response that accepts the WebSocket
pub(crate) fn handshake_response(key: &str) -> String {
    format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_key(key))
}

/// A socket shared by the thread that reads and the ones that send: it is locked only while it writes
pub(crate) struct SharedWriter(pub Arc<Mutex<crate::Stream>>);

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

const TEXT: u8 = 1;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// Writes a frame: the server does not mask what it sends
fn write_frame(w: &mut impl Write, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        n if n < 126 => frame.push(n as u8),
        n if n <= 0xFFFF => {
            frame.push(126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            frame.push(127);
            frame.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    w.write_all(&frame)
}

/// Sends a text message
pub(crate) fn write_text(w: &mut impl Write, text: &str) -> std::io::Result<()> {
    write_frame(w, TEXT, text.as_bytes())
}

/// Reads one frame: whether it is the last of its message, its opcode and its payload
fn read_frame(r: &mut impl Read) -> Option<(bool, u8, Vec<u8>)> {
    let mut head = [0u8; 2];
    r.read_exact(&mut head).ok()?;
    let (fin, opcode, masked) = (head[0] & 0x80 != 0, head[0] & 0x0F, head[1] & 0x80 != 0);
    let len = match head[1] & 0x7F {
        126 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b).ok()?;
            u16::from_be_bytes(b) as usize
        }
        127 => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b).ok()?;
            u64::from_be_bytes(b) as usize
        }
        n => n as usize,
    };
    let mut mask = [0u8; 4];
    if masked {
        r.read_exact(&mut mask).ok()?;
    }
    if len > crate::net::MAX_MESSAGE {
        return None;
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload).ok()?;
    if masked {
        payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= mask[i % 4]);
    }
    Some((fin, opcode, payload))
}

/// The next text message, or `None` if the connection is closed. The pings are answered and the messages in pieces are joined.
pub(crate) fn read_text(r: &mut impl Read, reply: &mut impl Write) -> Option<String> {
    let mut message = Vec::new();
    loop {
        let (fin, opcode, payload) = read_frame(r)?;
        match opcode {
            PING => write_frame(reply, PONG, &payload).ok()?,
            PONG => {}
            CLOSE => {
                let _ = write_frame(reply, CLOSE, &payload);
                return None;
            }
            // text, binary or a continuation
            _ => {
                message.extend_from_slice(&payload);
                if fin {
                    return String::from_utf8(message).ok();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_gives_the_digests_of_the_standard() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    /// The example of the RFC 6455 (section 1.3)
    #[test]
    fn the_accept_key_is_the_one_of_the_rfc() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    /// The example of the RFC 6455 (section 5.7): "Hello" masked, and the answer unmasked
    #[test]
    fn frames_are_read_masked_and_written_unmasked() {
        let masked = [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
        let mut sink = Vec::new();
        assert_eq!(read_text(&mut &masked[..], &mut sink), Some("Hello".to_string()));
        let mut out = Vec::new();
        write_text(&mut out, "Hello").unwrap();
        assert_eq!(out, [0x81, 0x05, b'H', b'e', b'l', b'l', b'o']);
    }

    #[test]
    fn long_messages_use_the_extended_lengths() {
        let text = "x".repeat(70_000);
        let mut out = Vec::new();
        write_text(&mut out, &text).unwrap();
        assert_eq!(&out[..4], [0x81, 127, 0, 0]);
        let mut sink = Vec::new();
        assert_eq!(read_text(&mut &out[..], &mut sink), Some(text));
    }

    #[test]
    fn a_ping_is_answered_and_the_pieces_of_a_message_are_joined() {
        // ping "hi", then "ab" without fin, then the continuation "cd" with fin
        let input = [0x89, 0x02, b'h', b'i', 0x01, 0x02, b'a', b'b', 0x80, 0x02, b'c', b'd'];
        let mut reply = Vec::new();
        assert_eq!(read_text(&mut &input[..], &mut reply), Some("abcd".to_string()));
        assert_eq!(reply, [0x8A, 0x02, b'h', b'i']);
    }
}
