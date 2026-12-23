// A WebSocket over TLS for Discord's gateway (the Browser Hand's tungstenite and the mail reader's rustls, nothing new).
// It connects straight to the server: a proxy set for the computer isn't used here (unproven in our lab, as we have
// yet to test one).

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::{protocol::CloseFrame, Message};

/// What one look at the socket found.
#[derive(Debug, PartialEq)]
pub enum Got {
    Text(String),
    /// Nothing came for a moment.
    Quiet,
    /// The other side closed it, with its code when it gave one.
    Closed(Option<u16>),
}

pub trait Socket: Send {
    fn send(&mut self, text: &str) -> bool;
    /// Waits a moment at most, so the caller can keep its heartbeat and see a stop.
    fn read(&mut self) -> Got;
    fn close(&mut self, code: u16);
}

const CONNECT: Duration = Duration::from_secs(15);
const LOOK: Duration = Duration::from_millis(250);

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

struct Real(tungstenite::WebSocket<Tls>);

/// Opens wss://host/path: TLS 1.2 or newer, the certificate checked against Mozilla's roots and the server's name.
pub fn open(url: &str) -> Result<Box<dyn Socket>, String> {
    let rest = url.strip_prefix("wss://").ok_or("only wss addresses are opened")?;
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let addrs: Vec<_> = (host, 443).to_socket_addrs().map_err(|e| format!("{host} couldn't be found ({})", e.kind()))?.collect();
    let tcp = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, CONNECT).ok()).ok_or("the server didn't answer")?;
    tcp.set_read_timeout(Some(CONNECT)).map_err(|e| e.to_string())?;
    tcp.set_write_timeout(Some(CONNECT)).map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| "not a server name".to_string())?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let (ws, _) = tungstenite::client::client(url, rustls::StreamOwned::new(conn, tcp)).map_err(|e| format!("the connection was refused ({e})"))?;
    ws.get_ref().sock.set_read_timeout(Some(LOOK)).map_err(|e| e.to_string())?;
    Ok(Box::new(Real(ws)))
}

impl Socket for Real {
    fn send(&mut self, text: &str) -> bool {
        self.0.send(Message::text(text.to_string())).is_ok()
    }

    fn read(&mut self) -> Got {
        match self.0.read() {
            Ok(Message::Text(t)) => Got::Text(t.as_str().to_string()),
            Ok(Message::Close(f)) => Got::Closed(f.map(|f| u16::from(f.code))),
            Ok(_) => Got::Quiet,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => Got::Quiet,
            Err(_) => Got::Closed(None),
        }
    }

    fn close(&mut self, code: u16) {
        let _ = self.0.close(Some(CloseFrame { code: code.into(), reason: "".into() }));
        let _ = self.0.flush();
    }
}
