// One short email from the person's own account to that same account (email-send.js): the Settings test, and nothing
// else. No tool of the assistant reaches this, and there is no way to name another address.
//
// Port 465 speaks TLS from the start; port 587 starts plain and must switch to TLS (STARTTLS) before anything is said
// about the account. TLS 1.2 or newer, the certificate checked against Mozilla's roots and the server's name. Tests
// pass made-up servers (`Ways`), never a real one.

use crate::agent::mail_read::Conn;
use crate::js;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// The ways to a mail server.
pub trait Ways {
    fn plain(&self, host: &str, port: u16) -> Result<Box<dyn Conn>, String>;
    /// The same connection, private from here on.
    fn secure(&self, conn: Box<dyn Conn>, host: &str) -> Result<Box<dyn Conn>, String>;
}

pub struct Real;

impl Ways for Real {
    fn plain(&self, host: &str, port: u16) -> Result<Box<dyn Conn>, String> {
        use std::net::{TcpStream, ToSocketAddrs};
        let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|_| format!("the mail server {host} couldn't be found"))?.collect();
        let tcp = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, WAIT).ok()).ok_or("the mail server didn't answer")?;
        tcp.set_read_timeout(Some(WAIT)).map_err(|e| e.to_string())?;
        tcp.set_write_timeout(Some(WAIT)).map_err(|e| e.to_string())?;
        Ok(Box::new(tcp))
    }
    fn secure(&self, conn: Box<dyn Conn>, host: &str) -> Result<Box<dyn Conn>, String> {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider)).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.with_root_certificates(roots).with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| format!("{host} isn't a server name"))?;
        let c = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
        Ok(Box::new(rustls::StreamOwned::new(c, conn)))
    }
}

/// The talk with the server. Replies are read a byte at a time, so nothing sent before the switch to TLS is ever taken
/// for an answer after it.
struct Talk(Box<dyn Conn>);

impl Talk {
    fn line(&mut self) -> Result<String, String> {
        let mut out = Vec::new();
        let mut b = [0u8; 1];
        while out.len() < 4096 {
            match self.0.read(&mut b) {
                Ok(0) => return Err("the mail server hung up".into()),
                Ok(_) if b[0] == b'\n' => return Ok(String::from_utf8_lossy(&out).trim_end_matches('\r').to_string()),
                Ok(_) => out.push(b[0]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err("the mail server took too long".into()),
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Err("the mail server's certificate or private (TLS) line isn't right, so nothing was sent".into()),
                Err(_) => return Err("the mail server hung up".into()),
            }
        }
        Err("the mail server's answer makes no sense".into())
    }

    /// A whole reply: every line until "250 " instead of "250-". An error never repeats what was sent.
    fn want(&mut self, codes: &[u16]) -> Result<String, String> {
        let mut all = Vec::new();
        for _ in 0..200 {
            let l = self.line()?;
            let code: Option<u16> = l.get(..3).and_then(|c| c.parse().ok());
            let last = code.is_some() && l.as_bytes().get(3) != Some(&b'-');
            all.push(l.clone());
            if last {
                return if codes.contains(&code.unwrap_or(0)) { Ok(all.join("\n")) } else { Err(format!("the mail server said no ({})", js::slice(&l, 120))) };
            }
        }
        Err("the mail server's answer makes no sense".into())
    }

    fn say(&mut self, line: &str, codes: &[u16]) -> Result<String, String> {
        self.0.write_all(format!("{line}\r\n").as_bytes()).and_then(|()| self.0.flush()).map_err(|_| "the mail server hung up".to_string())?;
        self.want(codes)
    }
}

/// A plain address, with nothing in it that could end the line or add another address.
pub fn address_ok(a: &str) -> bool {
    let Some((user, host)) = a.split_once('@') else { return false };
    let bad = |c: char| c.is_whitespace() || c.is_control() || "@<>\"',;:()\\[]".contains(c);
    let Some((name, end)) = host.rsplit_once('.') else { return false };
    !user.is_empty() && !user.contains(bad) && !name.is_empty() && !name.contains(bad) && end.len() >= 2 && end.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// The date as mail writes it: "Tue, 22 Dec 2026 09:05:00 +0000".
fn mail_date(ms: i64) -> String {
    let iso = js::iso_time(ms as f64);
    let day = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][ms.div_euclid(86_400_000).rem_euclid(7) as usize];
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][iso[5..7].parse::<usize>().unwrap_or(1).clamp(1, 12) - 1];
    format!("{day}, {} {month} {} {} +0000", &iso[8..10], &iso[..4], &iso[11..19])
}

/// Sends `text` from `user` to `user`.
pub fn to_self(w: &dyn Ways, host: &str, port: u16, user: &str, password: &str, subject: &str, text: &str, now: i64) -> Result<(), String> {
    if host.is_empty() || !host.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')) {
        return Err("there's no sending server for this email account".into());
    }
    if !address_ok(user) {
        return Err("the account's address doesn't look like an email address".into());
    }
    if password.is_empty() {
        return Err("no app password is saved for this account".into());
    }
    let later = matches!(port, 587 | 25);
    let mut conn = w.plain(host, port)?;
    if !later {
        conn = w.secure(conn, host)?;
    }
    let mut t = Talk(conn);
    t.want(&[220])?;
    let hello = t.say("EHLO localhost", &[250])?;
    if later {
        if !hello.to_uppercase().contains("STARTTLS") {
            return Err("the mail server won't switch to a private (TLS) line, so nothing was sent".into());
        }
        t.say("STARTTLS", &[220])?;
        t = Talk(w.secure(t.0, host)?);
        t.say("EHLO localhost", &[250])?;
    }
    t.say(&format!("AUTH PLAIN {}", crate::refs::base64(format!("\0{user}\0{password}").as_bytes())), &[235])?;
    t.say(&format!("MAIL FROM:<{user}>"), &[250])?;
    t.say(&format!("RCPT TO:<{user}>"), &[250, 251])?;
    t.say("DATA", &[354])?;
    let id: String = crate::agent::live::random_bytes(12).iter().map(|b| format!("{b:02x}")).collect();
    let subject = subject.replace(['\r', '\n'], " ");
    // A line that starts with a dot gets a second one (SMTP's rule).
    let body = text.lines().map(|l| if l.starts_with('.') { format!(".{l}") } else { l.to_string() }).collect::<Vec<_>>().join("\r\n");
    let head = [
        format!("From: Lightsmith <{user}>"),
        format!("To: <{user}>"),
        format!("Subject: {subject}"),
        format!("Date: {}", mail_date(now)),
        format!("Message-ID: <{id}@localhost>"),
        "MIME-Version: 1.0".into(),
        "Content-Type: text/plain; charset=utf-8".into(),
        "Content-Transfer-Encoding: 8bit".into(),
    ];
    t.say(&format!("{}\r\n\r\n{body}\r\n.", head.join("\r\n")), &[250])?;
    let _ = t.0.write_all(b"QUIT\r\n");
    Ok(())
}

/// "s...@example.com": enough to know one's own address by.
pub fn mask(a: &str) -> String {
    a.split_once('@').map_or(String::new(), |(u, d)| format!("{}...@{d}", u.chars().next().map(String::from).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// A made-up server: its lines in order, and what it heard.
    #[derive(Clone, Default)]
    struct Server(Arc<Mutex<(VecDeque<u8>, String)>>);
    impl Read for Server {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            Ok(self.0.lock().unwrap().0.pop_front().map_or(0, |c| {
                b[0] = c;
                1
            }))
        }
    }
    impl Write for Server {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().1.push_str(&String::from_utf8_lossy(b));
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    struct Fake(Server);
    impl Ways for Fake {
        fn plain(&self, _: &str, _: u16) -> Result<Box<dyn Conn>, String> {
            Ok(Box::new(self.0.clone()))
        }
        fn secure(&self, conn: Box<dyn Conn>, _: &str) -> Result<Box<dyn Conn>, String> {
            self.0 .0.lock().unwrap().1.push_str("[tls]\r\n");
            Ok(conn)
        }
    }
    fn send(port: u16, says: &str) -> (Result<(), String>, String) {
        let s = Server::default();
        s.0.lock().unwrap().0.extend(says.replace('\n', "\r\n").bytes());
        let r = to_self(&Fake(s.clone()), "smtp.example.com", port, "me@example.com", "pw", "Hi\r\nBcc: x@y.zz", "one\n.two", 0);
        let heard = s.0.lock().unwrap().1.clone();
        (r, heard)
    }

    #[test]
    fn a_test_email_goes_to_its_own_account_over_tls() {
        let (r, heard) = send(465, "220 hi\n250-a\n250 b\n235 ok\n250 ok\n250 ok\n354 go\n250 taken\n");
        r.unwrap();
        assert!(heard.starts_with("[tls]\r\nEHLO"), "private from the start");
        assert!(heard.contains("RCPT TO:<me@example.com>\r\n") && heard.contains("\r\none\r\n..two\r\n.\r\n"), "{heard}");
        assert!(heard.contains("Subject: Hi  Bcc: x@y.zz\r\n"), "no line of its own");
        assert!(heard.contains("Date: Thu, 01 Jan 1970 00:00:00 +0000"));
        let (r, heard) = send(587, "220 hi\n250-a\n250 STARTTLS\n220 go\n250 b\n235 ok\n250 ok\n250 ok\n354 go\n250 taken\n");
        r.unwrap();
        assert!(heard.find("[tls]").unwrap() < heard.find("AUTH").unwrap());
    }

    #[test]
    fn nothing_private_is_said_on_an_open_line_and_a_no_is_plain() {
        let (r, heard) = send(587, "220 hi\n250 plain only\n");
        assert!(r.unwrap_err().contains("TLS") && !heard.contains("AUTH"));
        let (r, _) = send(465, "220 hi\n250 b\n535 bad password\n");
        assert_eq!(r.unwrap_err(), "the mail server said no (535 bad password)");
        assert!(address_ok("a.b@c.example") && !address_ok("a@b") && !address_ok("a@b.cc>\r\nX") && !address_ok("a b@c.dd"));
        assert_eq!(mask("someone@example.com"), "s...@example.com");
    }
}
