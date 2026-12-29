//! A small WebSocket client (RFC 6455) over any `Read + Write` stream.
//!
//! Only what the connector needs: the client handshake, masked text frames
//! out, text/binary/ping/pong/close in (with fragmentation), automatic pong
//! and close replies, and a size cap. It reads into its own buffer, so a
//! read timeout on the socket (used to keep the loop responsive) never
//! loses part of a frame. Generic over the stream so tests run against an
//! in-memory pipe and the app runs it over rustls.

use sha1::{Digest, Sha1};
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// The largest message accepted from the relay.
pub const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsError {
    /// The server answered the upgrade with another HTTP status.
    Http(u16),
    Handshake(String),
    Protocol(String),
    TooLarge,
    /// The connection ended (EOF or a close frame was exchanged).
    Closed(Option<u16>),
    Io(String),
}

impl std::fmt::Display for WsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WsError::Http(code) => write!(f, "the relay answered HTTP {code}"),
            WsError::Handshake(e) => write!(f, "WebSocket handshake failed: {e}"),
            WsError::Protocol(e) => write!(f, "WebSocket protocol error: {e}"),
            WsError::TooLarge => f.write_str("message too large"),
            WsError::Closed(Some(code)) => write!(f, "connection closed ({code})"),
            WsError::Closed(None) => f.write_str("connection closed"),
            WsError::Io(e) => write!(f, "network error: {e}"),
        }
    }
}

fn io_err(e: std::io::Error) -> WsError {
    WsError::Io(e.to_string())
}

fn timed_out(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
}

pub fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `Sec-WebSocket-Accept` for a key (RFC 6455 §4.2.2).
pub fn accept_key(key: &str) -> String {
    base64(&Sha1::digest(format!("{key}{GUID}").as_bytes()))
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    // Masking keys only need to be unpredictable to a hostile intermediary;
    // if the OS has no randomness the handshake key below fails loudly.
    let _ = getrandom::fill(&mut b);
    b
}

pub struct WebSocket<S> {
    stream: S,
    buf: Vec<u8>,
    /// A fragmented message being put together: (opcode, payload).
    partial: Option<(u8, Vec<u8>)>,
    closed: bool,
}

/// Open a WebSocket on `stream`: send the upgrade for `path` on `host` with
/// `headers` (e.g. `Authorization`), and check the answer.
pub fn connect<S: Read + Write>(
    mut stream: S,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<WebSocket<S>, WsError> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| WsError::Handshake(format!("no randomness: {e}")))?;
    let key = base64(&nonce);
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
    );
    for (k, v) in headers {
        if k.contains(['\r', '\n']) || v.contains(['\r', '\n']) {
            return Err(WsError::Handshake("header with a line break".into()));
        }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(io_err)?;
    stream.flush().map_err(io_err)?;

    // Read the response head; anything after it is already frame data.
    let mut buf = Vec::new();
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > 16 * 1024 {
            return Err(WsError::Handshake("response headers too large".into()));
        }
        if Instant::now() > deadline {
            return Err(WsError::Handshake("no answer from the relay".into()));
        }
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk) {
            Ok(0) => return Err(WsError::Handshake("connection closed during the handshake".into())),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if timed_out(&e) => continue,
            Err(e) => return Err(io_err(e)),
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| WsError::Handshake("malformed status line".into()))?;
    if status != 101 {
        return Err(WsError::Http(status));
    }
    let mut upgrade = false;
    let mut connection = false;
    let mut accept = None;
    for line in lines {
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "upgrade" => upgrade = v.eq_ignore_ascii_case("websocket"),
            "connection" => connection = v.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")),
            "sec-websocket-accept" => accept = Some(v.to_owned()),
            _ => {}
        }
    }
    if !upgrade || !connection {
        return Err(WsError::Handshake("not a WebSocket upgrade".into()));
    }
    if accept.as_deref() != Some(accept_key(&key).as_str()) {
        return Err(WsError::Handshake("wrong Sec-WebSocket-Accept".into()));
    }
    buf.drain(..end);
    Ok(WebSocket { stream, buf, partial: None, closed: false })
}

impl<S: Read + Write> WebSocket<S> {
    /// Wrap a stream that has already been upgraded (tests, servers).
    pub fn from_upgraded(stream: S) -> Self {
        Self { stream, buf: Vec::new(), partial: None, closed: false }
    }

    pub fn get_ref(&self) -> &S {
        &self.stream
    }

    pub fn get_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), WsError> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= 0xFFFF {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask: [u8; 4] = random();
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame).map_err(io_err)?;
        self.stream.flush().map_err(io_err)
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), WsError> {
        if self.closed {
            return Err(WsError::Closed(None));
        }
        self.write_frame(0x1, text.as_bytes())
    }

    pub fn send_ping(&mut self) -> Result<(), WsError> {
        self.write_frame(0x9, b"")
    }

    /// Start a clean close (the server's close frame ends the connection).
    pub fn close(&mut self, code: u16) -> Result<(), WsError> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.write_frame(0x8, &code.to_be_bytes())
    }

    /// One frame from the buffer: `(fin, opcode, payload)`, if complete.
    fn take_frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, WsError> {
        let b = &self.buf;
        if b.len() < 2 {
            return Ok(None);
        }
        let fin = b[0] & 0x80 != 0;
        if b[0] & 0x70 != 0 {
            return Err(WsError::Protocol("reserved bits set".into()));
        }
        let opcode = b[0] & 0x0F;
        if b[1] & 0x80 != 0 {
            return Err(WsError::Protocol("server frames must not be masked".into()));
        }
        let (len, header) = match b[1] & 0x7F {
            126 => {
                if b.len() < 4 {
                    return Ok(None);
                }
                (usize::from(u16::from_be_bytes([b[2], b[3]])), 4)
            }
            127 => {
                if b.len() < 10 {
                    return Ok(None);
                }
                let n = u64::from_be_bytes([b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9]]);
                (usize::try_from(n).map_err(|_| WsError::TooLarge)?, 10)
            }
            n => (usize::from(n), 2),
        };
        if len > MAX_MESSAGE {
            return Err(WsError::TooLarge);
        }
        if b.len() < header + len {
            return Ok(None);
        }
        let payload = b[header..header + len].to_vec();
        self.buf.drain(..header + len);
        Ok(Some((fin, opcode, payload)))
    }

    /// The next whole message, `Ok(None)` if none has arrived yet (the read
    /// timed out). Pings are answered and closes acknowledged here.
    pub fn poll(&mut self) -> Result<Option<Message>, WsError> {
        loop {
            while let Some((fin, opcode, payload)) = self.take_frame()? {
                match opcode {
                    0x8 => {
                        let code = (payload.len() >= 2).then(|| u16::from_be_bytes([payload[0], payload[1]]));
                        if !self.closed {
                            self.closed = true;
                            let _ = self.write_frame(0x8, &payload[..payload.len().min(2)]);
                        }
                        return Err(WsError::Closed(code));
                    }
                    0x9 => {
                        if !fin || payload.len() > 125 {
                            return Err(WsError::Protocol("bad ping".into()));
                        }
                        self.write_frame(0xA, &payload)?;
                    }
                    0xA => {}
                    0x0 => {
                        let Some((_, data)) = self.partial.as_mut() else {
                            return Err(WsError::Protocol("continuation without a start".into()));
                        };
                        if data.len() + payload.len() > MAX_MESSAGE {
                            return Err(WsError::TooLarge);
                        }
                        data.extend_from_slice(&payload);
                        if fin {
                            let (op, data) = self.partial.take().unwrap_or_default();
                            return message(op, data).map(Some);
                        }
                    }
                    0x1 | 0x2 => {
                        if self.partial.is_some() {
                            return Err(WsError::Protocol("new message inside a fragmented one".into()));
                        }
                        if fin {
                            return message(opcode, payload).map(Some);
                        }
                        self.partial = Some((opcode, payload));
                    }
                    other => return Err(WsError::Protocol(format!("unknown opcode {other}"))),
                }
            }
            let mut chunk = [0u8; 16 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(WsError::Closed(None)),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if timed_out(&e) => return Ok(None),
                Err(e) => return Err(io_err(e)),
            }
        }
    }
}

fn message(opcode: u8, data: Vec<u8>) -> Result<Message, WsError> {
    if opcode == 0x1 {
        String::from_utf8(data).map(Message::Text).map_err(|_| WsError::Protocol("text frame is not UTF-8".into()))
    } else {
        Ok(Message::Binary(data))
    }
}

/// Test support: an in-memory socket. Reads come from `input` (with an
/// optional "timeout" whenever it is empty), writes go to `output`.
#[cfg(test)]
pub(crate) mod mock {
    use std::io::{ErrorKind, Read, Write};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    pub struct Pipe {
        pub input: Arc<Mutex<Vec<u8>>>,
        pub output: Arc<Mutex<Vec<u8>>>,
        pub eof: Arc<Mutex<bool>>,
    }

    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let mut input = self.input.lock().unwrap();
            if input.is_empty() {
                if *self.eof.lock().unwrap() {
                    return Ok(0);
                }
                return Err(std::io::Error::new(ErrorKind::WouldBlock, "no data"));
            }
            // Hand out at most 3 bytes at a time: frames must survive splits.
            let n = buf.len().min(input.len()).min(3);
            buf[..n].copy_from_slice(&input[..n]);
            input.drain(..n);
            Ok(n)
        }
    }

    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A server frame (unmasked).
    pub fn frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mut f = vec![if fin { 0x80 } else { 0 } | opcode];
        let len = payload.len();
        if len < 126 {
            f.push(len as u8);
        } else if len <= 0xFFFF {
            f.push(126);
            f.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            f.push(127);
            f.extend_from_slice(&(len as u64).to_be_bytes());
        }
        f.extend_from_slice(payload);
        f
    }

    /// Decode the client's masked frames: `(opcode, payload)`.
    pub fn client_frames(mut b: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut out = Vec::new();
        while b.len() >= 2 {
            assert!(b[1] & 0x80 != 0, "client frames are masked");
            let (len, mut i) = match b[1] & 0x7F {
                126 => (usize::from(u16::from_be_bytes([b[2], b[3]])), 4),
                127 => (u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize, 10),
                n => (usize::from(n), 2),
            };
            let mask = [b[i], b[i + 1], b[i + 2], b[i + 3]];
            i += 4;
            let payload = b[i..i + len].iter().enumerate().map(|(j, x)| x ^ mask[j % 4]).collect();
            out.push((b[0] & 0x0F, payload));
            b = &b[i + len..];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::mock::{Pipe, client_frames, frame};
    use super::*;

    #[test]
    fn accept_key_matches_rfc_6455_example() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        assert_eq!(base64(b"hello"), "aGVsbG8=");
    }

    fn upgraded_pipe(extra: &[u8]) -> (Pipe, std::thread::JoinHandle<Result<WebSocket<Pipe>, WsError>>) {
        let pipe = Pipe::default();
        let client = pipe.clone();
        let handle =
            std::thread::spawn(move || connect(client, "relay.test", "/device", &[("Authorization", "Bearer x")]));
        // Wait for the request, then answer it with the right accept key.
        let key = loop {
            let out = pipe.output.lock().unwrap().clone();
            let text = String::from_utf8_lossy(&out).into_owned();
            if text.ends_with("\r\n\r\n") {
                assert!(text.starts_with("GET /device HTTP/1.1\r\nHost: relay.test\r\n"), "{text}");
                assert!(text.contains("Authorization: Bearer x\r\n"));
                break text.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap().to_owned();
            }
            std::thread::yield_now();
        };
        pipe.output.lock().unwrap().clear();
        let mut answer = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_key(&key)
        )
        .into_bytes();
        answer.extend_from_slice(extra);
        pipe.input.lock().unwrap().extend_from_slice(&answer);
        (pipe, handle)
    }

    #[test]
    fn handshake_then_frames_split_across_reads() {
        // A text frame arrives in the same read as the 101 response.
        let (pipe, handle) = upgraded_pipe(&frame(true, 1, br#"{"t":"hello"}"#));
        let mut ws = handle.join().unwrap().unwrap();
        assert_eq!(ws.poll().unwrap(), Some(Message::Text(r#"{"t":"hello"}"#.into())));
        assert_eq!(ws.poll().unwrap(), None, "nothing more yet");
        // A large message in fragments, with a ping in between.
        let big = "x".repeat(70_000);
        let mut bytes = frame(false, 1, &big.as_bytes()[..40_000]);
        bytes.extend(frame(true, 9, b"hi"));
        bytes.extend(frame(true, 0, &big.as_bytes()[40_000..]));
        pipe.input.lock().unwrap().extend_from_slice(&bytes);
        let got = loop {
            if let Some(m) = ws.poll().unwrap() {
                break m;
            }
        };
        assert_eq!(got, Message::Text(big));
        // The ping was answered with a masked pong carrying its payload.
        let sent = client_frames(&pipe.output.lock().unwrap());
        assert_eq!(sent, vec![(0xA, b"hi".to_vec())]);
        pipe.output.lock().unwrap().clear();
        ws.send_text("héllo").unwrap();
        ws.send_text(&"y".repeat(300)).unwrap();
        let sent = client_frames(&pipe.output.lock().unwrap());
        assert_eq!(sent[0], (1, "héllo".as_bytes().to_vec()));
        assert_eq!(sent[1].1.len(), 300);
    }

    #[test]
    fn close_frames_are_acknowledged_and_end_the_connection() {
        let (pipe, handle) = upgraded_pipe(&frame(true, 8, &4001u16.to_be_bytes()));
        let mut ws = handle.join().unwrap().unwrap();
        assert_eq!(ws.poll(), Err(WsError::Closed(Some(4001))));
        assert_eq!(client_frames(&pipe.output.lock().unwrap()), vec![(8, 4001u16.to_be_bytes().to_vec())]);
        assert_eq!(ws.send_text("x"), Err(WsError::Closed(None)));
    }

    #[test]
    fn refuses_masked_server_frames_oversized_messages_and_bad_utf8() {
        let mut masked = frame(true, 1, b"abc");
        masked[1] |= 0x80;
        let pipe = Pipe::default();
        pipe.input.lock().unwrap().extend_from_slice(&masked);
        assert!(matches!(WebSocket::from_upgraded(pipe).poll(), Err(WsError::Protocol(_))));

        let pipe = Pipe::default();
        let mut huge = vec![0x81, 127];
        huge.extend_from_slice(&((MAX_MESSAGE as u64) + 1).to_be_bytes());
        pipe.input.lock().unwrap().extend_from_slice(&huge);
        assert_eq!(WebSocket::from_upgraded(pipe).poll(), Err(WsError::TooLarge));

        let pipe = Pipe::default();
        pipe.input.lock().unwrap().extend_from_slice(&frame(true, 1, &[0xff, 0xfe]));
        assert!(matches!(WebSocket::from_upgraded(pipe).poll(), Err(WsError::Protocol(_))));

        let pipe = Pipe::default();
        *pipe.eof.lock().unwrap() = true;
        assert_eq!(WebSocket::from_upgraded(pipe).poll(), Err(WsError::Closed(None)));
    }

    #[test]
    fn a_refused_upgrade_reports_the_http_status() {
        let pipe = Pipe::default();
        pipe.input.lock().unwrap().extend_from_slice(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(connect(pipe, "h", "/device", &[]).err(), Some(WsError::Http(401)));
        let pipe = Pipe::default();
        pipe.input.lock().unwrap().extend_from_slice(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: nope\r\n\r\n",
        );
        assert!(matches!(connect(pipe, "h", "/device", &[]), Err(WsError::Handshake(_))));
        assert!(matches!(
            connect(Pipe::default(), "h", "/device", &[("X", "a\r\nInjected: 1")]),
            Err(WsError::Handshake(_))
        ));
    }
}
