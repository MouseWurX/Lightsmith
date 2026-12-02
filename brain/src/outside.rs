// What a few routes ask outside the brain: a program on the computer (nvidia-smi, PowerShell) and a page on the web
// (GitHub's release list). Both go through `Outside`, so tests pass a fake and never reach the real computer or the
// network; the brain itself uses `Real`.
//
// Web calls have a connect timeout only, never a whole-request timeout (Lightsmith's rule for every call it makes;
// Node gives GitHub 30 seconds in all). Lightsmith has no TLS library of its own, so `Real` asks curl, which ships
// with Windows 10 and newer, macOS and nearly every Linux, and keeps the computer's own proxy settings.

use std::time::Duration;

/// A web answer: its status and body text.
#[derive(Debug, Clone, PartialEq)]
pub struct WebReply {
    pub status: u16,
    pub body: String,
}

pub trait Outside: Send + Sync {
    /// Runs a program and gives its standard output when it ends well, or None when it is missing, fails or takes
    /// longer than `timeout` (Node's execFile with a timeout, null on any error).
    fn run(&self, file: &str, args: &[String], timeout: Duration) -> Option<String>;
    /// GETs a web address with these headers. Err(why) when no answer came back at all (Node's fetch throwing).
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<WebReply, String>;
}

/// The real computer and the real network.
pub struct Real;

/// How long a web call may take to connect. Once connected, an answer may take as long as it takes.
pub const CONNECT: Duration = Duration::from_secs(15);

impl Outside for Real {
    fn run(&self, file: &str, args: &[String], timeout: Duration) -> Option<String> {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        crate::host::run(file, &a, timeout)
    }

    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<WebReply, String> {
        if !url.starts_with("https://") {
            return Err("only https addresses are asked".into());
        }
        let mut c = std::process::Command::new("curl");
        c.args(["-sS", "-L", "--proto", "=https", "--connect-timeout", &CONNECT.as_secs().to_string(), "-w", "\n%{http_code}"]);
        for (k, v) in headers {
            c.arg("-H").arg(format!("{k}: {v}"));
        }
        c.arg("--").arg(url);
        let out = c.stdin(std::process::Stdio::null()).output().map_err(|_| "fetch failed".to_string())?;
        if !out.status.success() {
            return Err("fetch failed".into());
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let (body, code) = text.rsplit_once('\n').ok_or("fetch failed")?;
        let status = code.trim().parse::<u16>().map_err(|_| "fetch failed".to_string())?;
        Ok(WebReply { status, body: body.to_string() })
    }
}
