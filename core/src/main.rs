// bob-core (Dec 2 2026, off by default; app/light/README.md): Bob's front door in Rust, step 3 of moving Bob to Rust.
// It serves Bob's local address and passes every request it doesn't answer itself straight to the Node brain
// (src/server.js) on another port, streamed both ways (proxy.rs). Pieces move over one at a time as rows in the route
// table (routes.rs), each behind its own switch with a twin test; Node leaves last. The plugin host starts here too
// (plugins.rs): it reads and checks manifests, and installs and runs nothing yet.
//
//   bob-core --listen 7777 --brain 7778 [--home <Bob's home>] [--plugins]
//   env: BOB_CORE_LISTEN, BOB_CORE_BRAIN, BOB_AGENT_DIR (the home, as start-core.mjs sets it), BOB_CORE_PLUGINS=1
//
// It listens on 127.0.0.1 only, never another address: the brain trusts loopback callers as "this computer", and every
// request through here reaches it from 127.0.0.1. Phones and other Bobs keep using the brain's own doors.
// --listen 0 takes any free port; the first line on stdout says which ("bob-core 0.1.0 listening on 127.0.0.1:N ...").

mod plugins;
mod proxy;
mod routes;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;

pub type Body = BoxBody<Bytes, hyper::Error>;

#[derive(Debug, PartialEq)]
pub struct Options {
    pub listen: u16,
    pub brain: u16,
    pub home: Option<PathBuf>,
    pub plugins: bool,
}

const HELP: &str = "bob-core: Bob's front door (off by default; app/light/README.md)
  --listen PORT   Bob's address, 127.0.0.1:PORT (BOB_CORE_LISTEN, default 7777; 0 = any free port)
  --brain PORT    the Node brain's port on 127.0.0.1 (BOB_CORE_BRAIN, default 7778)
  --home DIR      Bob's home folder, for plugins (BOB_AGENT_DIR)
  --plugins       list plugins at /api/core/plugins (BOB_CORE_PLUGINS=1; off by default)";

/// Flags win over environment keys. `env` is passed in so tests never read the real computer's.
pub fn parse(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Options, String> {
    let port = |what: &str, v: &str| v.trim().parse::<u16>().map_err(|_| format!("{what} must be a port number, not \"{v}\""));
    let mut o = Options {
        listen: env("BOB_CORE_LISTEN").map(|v| port("BOB_CORE_LISTEN", &v)).transpose()?.unwrap_or(7777),
        brain: env("BOB_CORE_BRAIN").map(|v| port("BOB_CORE_BRAIN", &v)).transpose()?.unwrap_or(7778),
        home: env("BOB_AGENT_DIR").filter(|s| !s.is_empty()).map(PathBuf::from),
        plugins: env("BOB_CORE_PLUGINS").as_deref() == Some("1"),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--listen" => o.listen = port("--listen", &value("--listen")?)?,
            "--brain" => o.brain = port("--brain", &value("--brain")?)?,
            "--home" => o.home = Some(PathBuf::from(value("--home")?)),
            "--plugins" => o.plugins = true,
            "--help" | "-h" => return Err(HELP.into()),
            other => return Err(format!("unknown option \"{other}\"\n{HELP}")),
        }
    }
    if o.brain == 0 {
        return Err("--brain must be the brain's real port".into());
    }
    if o.listen != 0 && o.listen == o.brain {
        return Err("--listen and --brain must be different ports".into());
    }
    Ok(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match parse(&args, &|k| std::env::var(k).ok()) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(if args.iter().any(|a| a == "--help" || a == "-h") { 0 } else { 2 });
        }
    };
    // One thread is plenty for a front door on one computer, and the lightest.
    let rt = tokio::runtime::Builder::new_current_thread().enable_io().build().expect("tokio runtime");
    if let Err(e) = rt.block_on(serve(opts)) {
        eprintln!("bob-core: {e}");
        std::process::exit(1);
    }
}

async fn serve(opts: Options) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, opts.listen)).await?;
    let port = listener.local_addr()?.port();
    let brain = SocketAddr::from((Ipv4Addr::LOCALHOST, opts.brain));
    println!(
        "bob-core {} listening on 127.0.0.1:{port}, brain on {brain}, plugins {}",
        routes::VERSION,
        if opts.plugins { "listed" } else { "off" }
    );
    let _ = std::io::stdout().flush();
    let ctx = Arc::new(routes::Ctx { port, home: opts.home, plugins: opts.plugins });
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                eprintln!("bob-core: accept failed ({e})");
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let ctx = ctx.clone();
        let link = proxy::BrainLink::new(brain);
        tokio::spawn(async move {
            let svc = service_fn(move |req| {
                let ctx = ctx.clone();
                let link = link.clone();
                async move {
                    if let Some(r) = routes::find(&ctx, req.method().as_str(), req.uri().path()) {
                        if !routes::host_ok(&ctx, &req) {
                            return Ok::<_, hyper::Error>(routes::json(hyper::StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" })));
                        }
                        return Ok((r.handle)(&ctx, &req));
                    }
                    Ok(link.forward(req).await)
                }
            });
            let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).with_upgrades().await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }
    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn defaults_are_bobs_port_in_front_and_the_next_behind() {
        assert_eq!(parse(&[], &env(&[])).unwrap(), Options { listen: 7777, brain: 7778, home: None, plugins: false });
    }

    #[test]
    fn flags_win_over_environment_keys() {
        let e = env(&[("BOB_CORE_LISTEN", "8000"), ("BOB_CORE_BRAIN", "8001"), ("BOB_AGENT_DIR", "home-a"), ("BOB_CORE_PLUGINS", "1")]);
        let o = parse(&[], &e).unwrap();
        assert_eq!((o.listen, o.brain, o.home.as_deref(), o.plugins), (8000, 8001, Some(std::path::Path::new("home-a")), true));
        let o = parse(&args("--listen 7777 --brain 7778 --home home-b"), &e).unwrap();
        assert_eq!((o.listen, o.brain, o.home.as_deref()), (7777, 7778, Some(std::path::Path::new("home-b"))));
        assert!(!parse(&[], &env(&[("BOB_CORE_PLUGINS", "true")])).unwrap().plugins, "only 1 turns plugins on");
        assert!(parse(&args("--plugins"), &env(&[])).unwrap().plugins);
    }

    #[test]
    fn bad_options_are_refused() {
        for a in ["--listen", "--listen x", "--listen 70000", "--brain 0", "--listen 7000 --brain 7000", "--what"] {
            assert!(parse(&args(a), &env(&[])).is_err(), "{a}");
        }
        assert!(parse(&[], &env(&[("BOB_CORE_BRAIN", "nope")])).is_err());
    }
}
