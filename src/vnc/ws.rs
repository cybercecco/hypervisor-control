//! Proxmox VE console transport: RFB carried in binary WebSocket messages
//! (`vncwebsocket`), as noVNC does.
//!
//! 1. `POST <path>/vncproxy` (`/nodes/<n>/vncshell` for a node) with
//!    `websocket=1` starts a VNC proxy on the node and returns `port` and a
//!    one-time `ticket`.
//! 2. `GET <path>/vncwebsocket?port=..&vncticket=..` upgrades to a websocket
//!    (subprotocol `binary`), authenticated like any API call.
//! 3. The RFB server asks for VNC authentication: the password is the ticket.

use super::ReadWriteStream;
use crate::pve::api::{enc, Api};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::{client::IntoClientRequest, Message, WebSocket};

type Tls = native_tls::TlsStream<TcpStream>;

/// Read/Write adapter over the websocket: each binary message is a chunk of the RFB stream.
pub struct WsStream {
    ws: WebSocket<Tls>,
    buf: Vec<u8>,
    pos: usize,
}

fn io_err(e: tungstenite::Error) -> io::Error {
    match e {
        tungstenite::Error::Io(e) => e,
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => io::Error::new(io::ErrorKind::UnexpectedEof, "console closed"),
        other => io::Error::other(other.to_string()),
    }
}

impl Read for WsStream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.ws.read() {
                Ok(Message::Binary(b)) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Ok(Message::Close(_)) => return Ok(0),
                // Ping/Pong are answered by tungstenite; Text is not used by the binary protocol
                Ok(_) => {}
                Err(tungstenite::Error::ConnectionClosed) | Err(tungstenite::Error::AlreadyClosed) => return Ok(0),
                Err(e) => return Err(io_err(e)),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Write for WsStream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.ws.send(Message::Binary(data.to_vec())).map_err(io_err)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.ws.flush().map_err(io_err)
    }
}

/// Open the console of `path` (guest or node). Returns the stream and the VNC password.
pub fn connect_pve(api: &Api, path: &str) -> Result<(Box<dyn ReadWriteStream>, String), String> {
    // "/nodes/<n>#upgrade": node shell running the package upgrade
    let (path, upgrade) = match path.strip_suffix(crate::pve::UPGRADE_MARK) {
        Some(p) => (p, true),
        None => (path, false),
    };
    let is_node = path.matches('/').count() == 2; // "/nodes/<n>"
    let proxy = if is_node { format!("{}/vncshell", path) } else { format!("{}/vncproxy", path) };
    let mut params: Vec<(&str, &str)> = vec![("websocket", "1")];
    if upgrade && is_node {
        params.push(("cmd", "upgrade"));
    }
    let data = api.post(&proxy, &params).map_err(|e| format!("Proxmox console: {}", e))?;
    let port = data.get("port").map(|p| p.as_u64().map(|n| n.to_string()).unwrap_or_else(|| p.as_str().unwrap_or("").to_string())).unwrap_or_default();
    let ticket = data.get("ticket").and_then(|t| t.as_str()).ok_or("Proxmox console: no ticket in vncproxy answer")?.to_string();
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return Err("Proxmox console: no port in vncproxy answer".into());
    }

    let u = crate::net::parse_url(api.base())?;
    let tcp = crate::net::tcp_connect(&u.host, u.port, Duration::from_secs(10))?;
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(Duration::from_secs(15))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let tls = crate::net::tls_wrap(&u.host, u.port, tcp)?;

    let url = api.ws_url(&format!("{}/vncwebsocket?port={}&vncticket={}", path, port, enc(&ticket)));
    let mut req = url.as_str().into_client_request().map_err(|e| format!("Proxmox console: {}", e))?;
    let h = req.headers_mut();
    h.insert("Sec-WebSocket-Protocol", "binary".parse().map_err(|_| "header")?);
    for (k, v) in api.auth_headers() {
        let name: tungstenite::http::HeaderName = k.parse().map_err(|_| "invalid header name")?;
        h.insert(name, v.parse().map_err(|_| "invalid header value")?);
    }
    let (ws, _) = tungstenite::client(req, tls).map_err(|e| format!("Proxmox console websocket: {}", e))?;
    // Short reads from now on, so the RFB loop can also send input
    ws.get_ref().get_ref().set_read_timeout(Some(Duration::from_millis(50))).ok();
    Ok((Box::new(WsStream { ws, buf: Vec::new(), pos: 0 }), ticket))
}
