// The gate in front of a lent graphics card (Bob's share-card.js openGate and udpRelay). The card server has no passcode
// of its own, so it listens on 127.0.0.1 only; the gate listens on one address of this computer (home network or
// Tailscale, never 0.0.0.0) and passes one device through, over TCP and, for SCUT, over UDP on the same port. Everyone
// else is turned away.

use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// What to open.
#[derive(Clone)]
pub struct Ask {
    /// This computer's address to listen on.
    pub host: String,
    pub port: u16,
    /// The one device let in.
    pub allow: String,
    /// The card server's port on 127.0.0.1.
    pub inner: u16,
    /// Pass UDP too (SCUT).
    pub udp: bool,
}

/// An open gate. Dropping it closes it and every connection through it.
pub struct Gate {
    pub port: u16,
    /// Whether the UDP side opened.
    pub udp: bool,
    shut: Arc<AtomicBool>,
    socks: Arc<Mutex<Vec<TcpStream>>>,
}

fn plain(a: IpAddr) -> String {
    let a = a.to_string();
    a.strip_prefix("::ffff:").map(str::to_string).unwrap_or(a)
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.shut.store(true, Ordering::SeqCst);
        for s in self.socks.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

/// Copies one way until either end closes, then closes both.
fn pass(mut from: TcpStream, mut to: TcpStream) {
    let mut buf = vec![0u8; 256 * 1024];
    while let Ok(n @ 1..) = from.read(&mut buf) {
        if to.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

pub fn open(ask: &Ask, log: Log) -> std::io::Result<Gate> {
    let ip: IpAddr = ask.host.parse().map_err(|_| std::io::Error::other("not an address"))?;
    if ip.is_unspecified() || ask.allow.is_empty() {
        return Err(std::io::Error::other("the gate opens on one address, for one device"));
    }
    let srv = TcpListener::bind((ip, ask.port))?;
    srv.set_nonblocking(true)?;
    let port = srv.local_addr()?.port();
    let (shut, socks) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::<TcpStream>::new())));
    let udp = ask.udp
        && match relay(ip, port, ask, shut.clone(), log.clone()) {
            Ok(()) => true,
            Err(e) => {
                log(&format!("lent graphics card: SCUT's UDP side didn't open ({e}), so it stays on the usual link"));
                false
            }
        };
    let (shut2, socks2, allow, inner) = (shut.clone(), socks.clone(), ask.allow.clone(), ask.inner);
    std::thread::spawn(move || {
        while !shut2.load(Ordering::SeqCst) {
            let (sock, from) = match srv.accept() {
                Ok(x) => x,
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
            };
            if plain(from.ip()) != allow {
                log(&format!("lent graphics card: turned away {}", plain(from.ip())));
                continue;
            }
            let _ = sock.set_nonblocking(false);
            let Ok(up) = TcpStream::connect(("127.0.0.1", inner)) else { continue };
            let _ = (sock.set_nodelay(true), up.set_nodelay(true));
            let (Ok(a), Ok(b), Ok(c), Ok(d)) = (sock.try_clone(), up.try_clone(), sock.try_clone(), up.try_clone()) else { continue };
            {
                let mut all = socks2.lock().unwrap();
                all.retain(|s| s.peer_addr().is_ok());
                all.extend([a, b]);
                if shut2.load(Ordering::SeqCst) {
                    all.drain(..).for_each(|s| drop(s.shutdown(Shutdown::Both)));
                    return;
                }
            }
            std::thread::spawn(move || pass(sock, up));
            std::thread::spawn(move || pass(d, c));
        }
    });
    Ok(Gate { port, udp, shut, socks })
}

/// The UDP half: only `allow`'s packets go in, and the card server's answers go back to where they came from.
fn relay(ip: IpAddr, port: u16, ask: &Ask, shut: Arc<AtomicBool>, log: Log) -> std::io::Result<()> {
    let outer = Arc::new(UdpSocket::bind((ip, port))?);
    let back = Arc::new(UdpSocket::bind("127.0.0.1:0")?);
    // Only the card server can answer on the inside.
    back.connect(("127.0.0.1", ask.inner))?;
    for s in [&outer, &back] {
        s.set_read_timeout(Some(Duration::from_millis(250)))?;
    }
    let peer: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
    let (o, b, p, s, allow) = (outer.clone(), back.clone(), peer.clone(), shut.clone(), ask.allow.clone());
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 65536];
        let mut turned = false;
        while !s.load(Ordering::SeqCst) {
            let Ok((n, from)) = o.recv_from(&mut buf) else { continue };
            if plain(from.ip()) != allow {
                if !turned {
                    turned = true;
                    log(&format!("lent graphics card: turned away UDP from {}", plain(from.ip())));
                }
                continue;
            }
            *p.lock().unwrap() = Some(from);
            let _ = b.send(&buf[..n]);
        }
    });
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 65536];
        while !shut.load(Ordering::SeqCst) {
            let Ok(n) = back.recv(&mut buf) else { continue };
            let to = *peer.lock().unwrap();
            if let Some(to) = to {
                let _ = outer.send_to(&buf[..n], to);
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Log {
        Arc::new(|_| {})
    }

    /// An echo on 127.0.0.1, TCP and UDP on one port, as the card server would be.
    fn echo() -> u16 {
        let t = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = t.local_addr().unwrap().port();
        let u = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            for s in t.incoming().flatten() {
                let r = s.try_clone().unwrap();
                std::thread::spawn(move || pass(r, s));
            }
        });
        std::thread::spawn(move || {
            let mut b = [0u8; 2048];
            while let Ok((n, a)) = u.recv_from(&mut b) {
                let _ = u.send_to(&b[..n], a);
            }
        });
        port
    }
    fn ask(allow: &str, inner: u16) -> Ask {
        Ask { host: "127.0.0.1".into(), port: 0, allow: allow.into(), inner, udp: true }
    }
    fn wait() -> Option<Duration> {
        Some(Duration::from_secs(3))
    }

    #[test]
    fn the_one_device_goes_through_both_ways_until_the_gate_closes() {
        let g = open(&ask("127.0.0.1", echo()), quiet()).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", g.port)).unwrap();
        c.set_read_timeout(wait()).unwrap();
        c.write_all(b"numbers").unwrap();
        let mut b = [0u8; 7];
        c.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"numbers");
        let u = UdpSocket::bind("127.0.0.1:0").unwrap();
        u.set_read_timeout(wait()).unwrap();
        u.send_to(b"packet", ("127.0.0.1", g.port)).unwrap();
        let mut b = [0u8; 64];
        assert_eq!(u.recv(&mut b).unwrap(), 6);
        assert!(g.udp);
        let port = g.port;
        drop(g);
        assert!(matches!(c.read(&mut b), Ok(0) | Err(_)), "closed with the gate");
        std::thread::sleep(Duration::from_millis(400));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }

    #[test]
    fn anyone_else_is_turned_away() {
        let said: Arc<Mutex<Vec<String>>> = Arc::default();
        let s = said.clone();
        let g = open(&ask("192.168.1.9", echo()), Arc::new(move |t| s.lock().unwrap().push(t.into()))).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", g.port)).unwrap();
        c.set_read_timeout(wait()).unwrap();
        let _ = c.write_all(b"x");
        assert!(matches!(c.read(&mut [0u8; 4]), Ok(0) | Err(_)));
        let u = UdpSocket::bind("127.0.0.1:0").unwrap();
        u.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        u.send_to(b"packet", ("127.0.0.1", g.port)).unwrap();
        assert!(u.recv(&mut [0u8; 64]).is_err());
        let said = said.lock().unwrap().join("\n");
        assert!(said.contains("turned away 127.0.0.1") && said.contains("turned away UDP"), "{said}");
    }

    #[test]
    fn it_never_opens_on_every_address() {
        assert!(open(&Ask { host: "0.0.0.0".into(), ..ask("127.0.0.1", 1) }, quiet()).is_err());
        assert!(open(&ask("", 1), quiet()).is_err());
    }
}
