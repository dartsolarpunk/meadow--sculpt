//! The real dialer: TCP plus rustls (ring provider, Mozilla's root
//! certificates from `webpki-roots`), the same TLS stack as the updater and
//! the Claude panel. Plain TCP only for a relay on this machine.

use crate::config::RelayUrl;
use crate::run::Dialer;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// While handshaking, reads may wait; afterwards they time out quickly so the
/// loop can send pings and commands.
const HANDSHAKE_READ: Duration = Duration::from_secs(15);
const POLL_READ: Duration = Duration::from_millis(200);

pub enum NetStream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl NetStream {
    fn tcp(&self) -> &TcpStream {
        match self {
            NetStream::Plain(s) => s,
            NetStream::Tls(s) => s.get_ref(),
        }
    }
}

impl Read for NetStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            NetStream::Plain(s) => s.read(buf),
            NetStream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for NetStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            NetStream::Plain(s) => s.write(buf),
            NetStream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            NetStream::Plain(s) => s.flush(),
            NetStream::Tls(s) => s.flush(),
        }
    }
}

pub struct NetDialer {
    config: Arc<rustls::ClientConfig>,
}

impl NetDialer {
    pub fn new() -> Result<NetDialer, String> {
        Self::with_roots(rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() })
    }

    /// Trust one extra certificate authority (PEM file) besides the public
    /// roots. For testing against a relay with a locally made certificate;
    /// the app itself never calls this.
    pub fn with_extra_root_pem(path: &std::path::Path) -> Result<NetDialer, String> {
        use rustls::pki_types::{CertificateDer, pem::PemObject};
        let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let cert = CertificateDer::from_pem_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        roots.add(cert).map_err(|e| e.to_string())?;
        Self::with_roots(roots)
    }

    fn with_roots(roots: rustls::RootCertStore) -> Result<NetDialer, String> {
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(NetDialer { config: Arc::new(config) })
    }
}

impl Dialer for NetDialer {
    type Stream = NetStream;

    fn dial(&mut self, relay: &RelayUrl) -> Result<NetStream, String> {
        let host = relay.host.trim_start_matches('[').trim_end_matches(']');
        let addrs: Vec<_> =
            (host, relay.port).to_socket_addrs().map_err(|e| format!("Couldn't find {}: {e}", relay.host))?.collect();
        if !relay.tls && !addrs.iter().all(|a| a.ip().is_loopback()) {
            return Err("plain ws:// is only for a relay on this computer".into());
        }
        let mut last = format!("Couldn't reach {}", relay.host);
        let tcp = addrs
            .iter()
            .find_map(|a| match TcpStream::connect_timeout(a, CONNECT_TIMEOUT) {
                Ok(s) => Some(s),
                Err(e) => {
                    last = format!("Couldn't reach {}: {e}", relay.host);
                    None
                }
            })
            .ok_or(last)?;
        tcp.set_nodelay(true).ok();
        tcp.set_read_timeout(Some(HANDSHAKE_READ)).map_err(|e| e.to_string())?;
        tcp.set_write_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
        if !relay.tls {
            return Ok(NetStream::Plain(tcp));
        }
        let name = rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|e| e.to_string())?;
        let conn = rustls::ClientConnection::new(Arc::clone(&self.config), name).map_err(|e| e.to_string())?;
        Ok(NetStream::Tls(Box::new(rustls::StreamOwned::new(conn, tcp))))
    }

    fn ready(&mut self, stream: &mut NetStream) {
        let _ = stream.tcp().set_read_timeout(Some(POLL_READ));
    }
}
