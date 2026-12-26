// bob-core (Dec 2 2026, off by default; README.md): Bob's front door in Rust, step 3 of moving Bob to Rust.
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

mod door;
mod plugins;
mod proxy;
mod quick_check;
mod relay;
mod routes;
mod starter;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;

pub type Body = BoxBody<Bytes, hyper::Error>;

#[derive(Debug, PartialEq)]
pub struct Options {
    pub listen: u16,
    /// The Node brain's port, or None: no Node at all, and a request no Rust route answers gets a plain 501.
    pub brain: Option<u16>,
    /// Started by Lightsmith's window as the whole brain (starter.rs): finds the home folder, asks the window what it
    /// must ask (the first-run question), and takes config.json's port. Implies no Node and, unless --rust names
    /// groups, every group in Rust.
    pub window: bool,
    pub home: Option<PathBuf>,
    pub plugins: bool,
    /// Route groups answered by the Rust brain (lightsmith-brain) instead of Node. Empty by default.
    pub rust: Vec<String>,
    /// The brain listens on its own port and trusts only that one as this computer's (proxy.rs with_own_port).
    pub own_port: bool,
    /// With the "agent" group on: an engine already listening on this port answers the chat instead of Lamplight
    /// started by the Rust brain. None by default.
    pub agent_engine: Option<u16>,
}

const HELP: &str = "bob-core: Bob's front door (off by default; README.md)
  --listen PORT   Bob's address, 127.0.0.1:PORT (BOB_CORE_LISTEN, default 7777; 0 = any free port)
  --brain PORT    the Node brain's port on 127.0.0.1 (BOB_CORE_BRAIN, default 7778), or \"none\" for no Node: a
                  request no Rust route answers gets a plain 501 that names it
  --window        started by Lightsmith's window as the whole brain: no Node, every group in Rust, the home folder
                  found as Bob's window found it, the first-run question asked through the window (stdin/stdout)
  --wake          alone: opens Lightsmith minimized if a schedule is due and it isn't open, then ends (what the
                  Windows task \"Lightsmith schedules\" runs)
  --quick-check   checks that this copy starts, in a temporary home that touches nothing of yours, then exits
                  (0 when it passes, 1 when it fails); an installer runs it after copying the files
  --home DIR      Bob's home folder, for plugins (BOB_AGENT_DIR)
  --plugins       list plugins at /api/core/plugins (BOB_CORE_PLUGINS=1; off by default)
  --rust GROUPS   answer these route groups in Rust, comma-separated, or \"all\" (BOB_CORE_RUST; none by default)
  --brain-own-port  the brain trusts its own port only: pass this computer's Host and Origin on with the brain's port
                  (BOB_CORE_BRAIN_OWN_PORT=1; off by default; Lightsmith's window sets it when it starts both)
  --agent-engine PORT  with --rust agent: a model server already on 127.0.0.1:PORT answers the chat, instead of the
                  Rust brain starting Lamplight (BOB_CORE_AGENT_ENGINE; none by default)";

/// Flags win over environment keys. `env` is passed in so tests never read the real computer's.
pub fn parse(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Options, String> {
    let port = |what: &str, v: &str| v.trim().parse::<u16>().map_err(|_| format!("{what} must be a port number, not \"{v}\""));
    let mut o = Options {
        listen: env("BOB_CORE_LISTEN").map(|v| port("BOB_CORE_LISTEN", &v)).transpose()?.unwrap_or(7777),
        brain: match env("BOB_CORE_BRAIN") {
            Some(v) if v.trim() == "none" => None,
            Some(v) => Some(port("BOB_CORE_BRAIN", &v)?),
            None => Some(7778),
        },
        window: false,
        home: env("BOB_AGENT_DIR").filter(|s| !s.is_empty()).map(PathBuf::from),
        plugins: env("BOB_CORE_PLUGINS").as_deref() == Some("1"),
        rust: vec![],
        own_port: env("BOB_CORE_BRAIN_OWN_PORT").as_deref() == Some("1"),
        agent_engine: env("BOB_CORE_AGENT_ENGINE").filter(|v| !v.trim().is_empty()).map(|v| port("BOB_CORE_AGENT_ENGINE", &v)).transpose()?,
    };
    let mut rust = env("BOB_CORE_RUST").unwrap_or_default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--listen" => o.listen = port("--listen", &value("--listen")?)?,
            "--brain" => {
                let v = value("--brain")?;
                o.brain = if v.trim() == "none" { None } else { Some(port("--brain", &v)?) };
            }
            "--window" => o.window = true,
            "--home" => o.home = Some(PathBuf::from(value("--home")?)),
            "--plugins" => o.plugins = true,
            "--brain-own-port" => o.own_port = true,
            "--rust" => rust = value("--rust")?,
            "--agent-engine" => o.agent_engine = Some(port("--agent-engine", &value("--agent-engine")?)?),
            "--help" | "-h" => return Err(HELP.into()),
            other => return Err(format!("unknown option \"{other}\"\n{HELP}")),
        }
    }
    if o.window {
        o.brain = None;
        if rust.trim().is_empty() {
            rust = "all".into();
        }
    }
    o.rust = rust_groups(&rust)?;
    if o.brain == Some(0) {
        return Err("--brain must be the brain's real port".into());
    }
    if o.listen != 0 && Some(o.listen) == o.brain {
        return Err("--listen and --brain must be different ports".into());
    }
    if o.brain.is_none() && o.rust.is_empty() {
        return Err("--brain none needs --rust: with no Node, the Rust brain answers everything".into());
    }
    Ok(o)
}

/// "history,chats" or "all" into the group list, refusing a group lightsmith-brain doesn't have.
fn rust_groups(s: &str) -> Result<Vec<String>, String> {
    let known = lightsmith_brain::groups();
    let mut out = Vec::new();
    for g in s.split(',').map(str::trim).filter(|g| !g.is_empty()) {
        if g == "all" {
            out.extend(known.iter().map(|k| k.to_string()));
        } else if known.contains(&g) {
            out.push(g.to_string());
        } else {
            return Err(format!("--rust: no route group \"{g}\" (there are: {})", if known.is_empty() { "none yet".to_string() } else { known.join(", ") }));
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Windows' scheduled task (lightsmith_brain::wake_task): a look at the schedules, and nothing else.
    if args == ["--wake"] {
        println!("{}", starter::wake());
        return;
    }
    // The self-improvement run the desktop's job queue starts at the time the person picked (lightsmith_brain::improve_run).
    if args.first().is_some_and(|a| a == "--improve") {
        std::process::exit(lightsmith_brain::improve_run::main(&args[1..]));
    }
    if args.iter().any(|a| a == "--quick-check") {
        let ok = std::env::current_exe().is_ok_and(|exe| quick_check::run(&exe));
        std::process::exit(if ok { 0 } else { 1 });
    }
    let mut opts = match parse(&args, &|k| std::env::var(k).ok()) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(if args.iter().any(|a| a == "--help" || a == "-h") { 0 } else { 2 });
        }
    };
    // Started by the window: find the home (asking the window on a fresh computer) before anything listens.
    let bridge = opts.window.then(starter::Bridge::on_stdio);
    if let Some(b) = &bridge {
        if let Err(e) = starter::prepare(&mut opts, b) {
            b.problem(&e);
            std::process::exit(1);
        }
    }
    // One thread is plenty for a front door on one computer, and the lightest.
    let rt = tokio::runtime::Builder::new_current_thread().enable_io().build().expect("tokio runtime");
    if let Err(e) = rt.block_on(serve(opts, bridge)) {
        eprintln!("bob-core: {e}");
        std::process::exit(1);
    }
}

/// The longest closing may take. The window waits 10 seconds before it ends this program by force (crates/app host.rs).
const CLOSE_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);

/// `window`: the line to Lightsmith's window, when it started this program (--window): told "ready" once listening, and
/// the brain's engines stop when the window goes.
async fn serve(opts: Options, window: Option<Arc<starter::Bridge>>) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, opts.listen)).await?;
    let port = listener.local_addr()?.port();
    let brain = opts.brain.map(|b| SocketAddr::from((Ipv4Addr::LOCALHOST, b)));
    println!(
        "bob-core {} listening on 127.0.0.1:{port}, brain {}, plugins {}, rust {}",
        routes::VERSION,
        brain.map_or("none (Rust only)".to_string(), |b| format!("on {b}")),
        if opts.plugins { "listed" } else { "off" },
        if opts.rust.is_empty() { "none".to_string() } else { opts.rust.join(",") }
    );
    let _ = std::io::stdout().flush();
    // The Rust brain reads the same home as Node (BOB_CONFIG, BOB_AGENT_DIR, as start-core.mjs passes them on).
    // Built whenever the home is known: the always-on groups (lightsmith_brain::ALWAYS) need it even with --rust empty.
    let rust_brain = {
        let env = |k: &str| match k {
            "BOB_AGENT_DIR" => opts.home.as_ref().map(|h| h.to_string_lossy().into_owned()).or_else(|| std::env::var(k).ok()),
            _ => std::env::var(k).ok(),
        };
        match lightsmith_brain::Home::from_env(&env) {
            Ok(home) => {
                let mut b = lightsmith_brain::Brain::new(home);
                // With no Node behind it, the passcode lock and the people on this computer are answered here, and a
                // restore that waits goes in before anything reads a setting.
                if brain.is_none() {
                    lightsmith_brain::people::own_the_door(&b);
                    b.make_box();
                    lightsmith_brain::backup::apply_waiting(&b, lightsmith_brain::js::now_ms());
                }
                b.agent_engine = opts.agent_engine;
                // The background work of the groups named in --rust (the routines' minute look, ...): none by default.
                b.start_groups(&opts.rust);
                // Instant file search keeps its index in the background while its setting is on.
                lightsmith_brain::file_index::start_if_on(&b);
                Some(b)
            }
            Err(e) if !opts.rust.is_empty() => return Err(std::io::Error::other(format!("--rust needs Bob's home: {e}"))),
            Err(_) => None,
        }
    };
    // The Lab's job queue looks every 20 seconds while Rust runs the Lab's jobs (server.js lab.queue.start()); its
    // timer holds the Lab weakly and ends with the brain.
    if opts.rust.iter().any(|g| g == "lab-jobs") {
        if let Some(b) = &rust_brain {
            lightsmith_brain::lab_queue::start_timer(b);
        }
    }
    // While the Rust agent answers /api/events, Node's reminders reach the window through it (relay.rs).
    if opts.rust.iter().any(|g| g == "agent") {
        if let (Some(b), Some(node)) = (&rust_brain, brain) {
            relay::start(b, node);
        }
    }
    let own_port = opts.own_port;
    let ctx = Arc::new(routes::Ctx { port, home: opts.home, plugins: opts.plugins, rust: opts.rust, brain: rust_brain });
    if let Some(w) = &window {
        let c = ctx.clone();
        w.at_end(move || {
            if let Some(b) = &c.brain {
                // Work that can't be interrupted must not keep the program (and its port) alive.
                std::thread::spawn(|| {
                    std::thread::sleep(CLOSE_LIMIT);
                    std::process::exit(0);
                });
                b.close();
            }
        });
        w.tell(serde_json::json!({ "do": "ready", "port": port }));
    }
    // The door for phones and paired devices (door.rs): only while the Rust brain answers its settings (group safety).
    if ctx.rust.iter().any(|g| g == "safety") {
        let c = ctx.clone();
        let slot: Arc<std::sync::OnceLock<Arc<door::Keeper>>> = Arc::default();
        let keeper = slot.clone();
        let serve: door::Serve = Arc::new(move |stream, peer| {
            if let Some(k) = keeper.get() {
                spawn_conn(stream, c.clone(), None, Some((k.clone(), peer)));
            }
        });
        if let Some(k) = door::Keeper::start(ctx.clone(), tokio::runtime::Handle::current(), serve) {
            let _ = slot.set(k);
        }
    }
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                eprintln!("bob-core: accept failed ({e})");
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let link = brain.map(proxy::BrainLink::new).map(|l| if own_port { l.with_own_port(port) } else { l });
        spawn_conn(stream, ctx.clone(), link, None);
    }
}

/// Serves one connection: from this computer (`door` None), or through the door for phones and paired devices, with
/// the caller's address (never local, never passed to a Node brain).
fn spawn_conn(stream: tokio::net::TcpStream, ctx: Arc<routes::Ctx>, link: Option<proxy::BrainLink>, door: Option<(Arc<door::Keeper>, IpAddr)>) {
    // Both ends of the connection, for the routes other devices call.
    let here = IpAddr::from(Ipv4Addr::LOCALHOST);
    let ends = (door.as_ref().map_or(here, |d| d.1), stream.local_addr().map_or(here, |a| a.ip()));
    tokio::spawn(async move {
        let svc = service_fn(move |req| {
            let ctx = ctx.clone();
            let link = link.clone();
            let door = door.clone();
            async move {
                let req = match &door {
                    Some((k, peer)) => match door::gate(k, req, *peer).await {
                        Ok(r) => r,
                        Err(answer) => return Ok::<_, hyper::Error>(answer),
                    },
                    None => req,
                };
                let local = door.is_none();
                if let Some(answer) = routes::lock_door(&ctx, &req, local) {
                    return Ok(answer);
                }
                if local && routes::unlocks(&ctx, &req) {
                    return Ok(routes::unlock(&ctx, req).await);
                }
                if local {
                    if let Some(r) = routes::find(&ctx, req.method().as_str(), req.uri().path()) {
                        if !routes::host_ok(&ctx, &req) {
                            return Ok(routes::json(hyper::StatusCode::FORBIDDEN, &serde_json::json!({ "error": "bad host" })));
                        }
                        return Ok((r.handle)(&ctx, &req));
                    }
                }
                if routes::events_route(&ctx, req.method().as_str(), req.uri().path()) {
                    return Ok(routes::events(&ctx, &req, local));
                }
                if let Some(r) = routes::rust_route(&ctx, req.method().as_str(), req.uri().path()) {
                    return Ok(routes::rust_answer(&ctx, r, req, local, ends).await);
                }
                match (&link, local) {
                    (Some(l), true) => Ok(l.forward(req).await),
                    _ => Ok(routes::not_here(&ctx, req.method().as_str(), req.uri().path())),
                }
            }
        });
        let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).with_upgrades().await;
    });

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
        assert_eq!(parse(&[], &env(&[])).unwrap(), Options { listen: 7777, brain: Some(7778), window: false, home: None, plugins: false, rust: vec![], own_port: false, agent_engine: None });
    }

    #[test]
    fn flags_win_over_environment_keys() {
        let e = env(&[("BOB_CORE_LISTEN", "8000"), ("BOB_CORE_BRAIN", "8001"), ("BOB_AGENT_DIR", "home-a"), ("BOB_CORE_PLUGINS", "1")]);
        let o = parse(&[], &e).unwrap();
        assert_eq!((o.listen, o.brain, o.home.as_deref(), o.plugins), (8000, Some(8001), Some(std::path::Path::new("home-a")), true));
        let o = parse(&args("--listen 7777 --brain 7778 --home home-b"), &e).unwrap();
        assert_eq!((o.listen, o.brain, o.home.as_deref()), (7777, Some(7778), Some(std::path::Path::new("home-b"))));
        assert!(!parse(&[], &env(&[("BOB_CORE_PLUGINS", "true")])).unwrap().plugins, "only 1 turns plugins on");
        assert!(parse(&args("--plugins"), &env(&[])).unwrap().plugins);
    }

    #[test]
    fn rust_groups_are_off_unless_named_and_unknown_ones_are_refused() {
        assert!(parse(&[], &env(&[])).unwrap().rust.is_empty());
        assert!(parse(&args("--rust no-such-group"), &env(&[])).is_err());
        assert!(parse(&[], &env(&[("BOB_CORE_RUST", "no-such-group")])).is_err());
        let all = parse(&args("--rust all"), &env(&[])).unwrap().rust;
        assert_eq!(all, lightsmith_brain::groups().iter().map(|g| g.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn bad_options_are_refused() {
        for a in ["--listen", "--listen x", "--listen 70000", "--brain 0", "--listen 7000 --brain 7000", "--what"] {
            assert!(parse(&args(a), &env(&[])).is_err(), "{a}");
        }
        assert!(parse(&[], &env(&[("BOB_CORE_BRAIN", "nope")])).is_err());
        assert!(parse(&args("--brain none"), &env(&[])).is_err(), "no Node and nothing in Rust answers nothing");
    }

    #[test]
    fn the_window_starts_it_with_no_node_and_every_group_in_rust() {
        let o = parse(&args("--window"), &env(&[])).unwrap();
        assert_eq!((o.window, o.brain), (true, None));
        assert_eq!(o.rust, lightsmith_brain::groups().iter().map(|g| g.to_string()).collect::<Vec<_>>());
        let o = parse(&args("--brain none --rust knowledge"), &env(&[])).unwrap();
        assert_eq!((o.brain, o.rust), (None, vec!["knowledge".to_string()]));
    }
}
