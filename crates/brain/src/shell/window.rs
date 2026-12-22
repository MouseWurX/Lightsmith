// The brain's line to Lightsmith's window, and the routes that ask the window something: bring it to the front
// (POST /api/window-front), its bar colours (POST /api/window-bar), restart after a freeze (POST /api/watchdog/restart),
// close for an update (POST /api/quit) and load the chat brain while you type (POST /api/wake).
//
// The line is the one Bob Light's window program spoke (Bob's light/start-core.mjs, Lightsmith's crates/app/src/host.rs): one
// JSON object per line on the brain's standard output, after the tag "\u{1}bob ", and answers ({ id, value }) on its
// standard input. Nothing is attached until bob-core, started by the window (--window, crates/core/src/starter.rs), calls
// `attach_stdout` and passes each line it reads from standard input to `Line::answer` (one reader of standard input,
// shared with the first-run questions); until then every `tell` answers false, as Node finds no bobWindow or bobShell when
// it runs without Bob's own window, and the routes answer as Node does there.

use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// What marks one of our lines among the brain's own log lines (host.rs TAG).
pub const TAG: &str = "\u{1}bob ";

/// One line to the window and the questions still waiting for its answer.
pub struct Line {
    out: Mutex<Box<dyn Write + Send>>,
    waiting: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    next: AtomicU64,
}

impl Line {
    pub fn new(out: Box<dyn Write + Send>) -> Line {
        Line { out: Mutex::new(out), waiting: Mutex::new(HashMap::new()), next: AtomicU64::new(1) }
    }

    /// Writes one message. false when the window has gone (the pipe is closed).
    pub fn tell(&self, msg: &Value) -> bool {
        let mut o = self.out.lock().unwrap();
        writeln!(o, "{TAG}{msg}").and_then(|_| o.flush()).is_ok()
    }

    /// Writes a question with a fresh id and waits up to `wait` for the answer with that id.
    pub fn ask(&self, msg: &Value, wait: Duration) -> Option<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        let mut m = msg.clone();
        m["id"] = json!(id);
        let sent = self.tell(&m);
        let got = if sent { rx.recv_timeout(wait).ok() } else { None };
        self.waiting.lock().unwrap().remove(&id);
        got
    }

    /// One line from the window: an answer ({ id, value }) goes to the question waiting for it; anything else is
    /// dropped (start-core.mjs answer).
    pub fn answer(&self, line: &str) {
        let Ok(m) = serde_json::from_str::<Value>(line.trim()) else { return };
        let Some(id) = m.get("id").and_then(Value::as_u64) else { return };
        if let Some(tx) = self.waiting.lock().unwrap().remove(&id) {
            let _ = tx.send(m.get("value").cloned().filter(|v| !v.is_null()).unwrap_or(json!("")));
        }
    }

    /// Reads answers from `input` until it ends (on its own thread).
    pub fn listen(&'static self, input: Box<dyn BufRead + Send>) {
        std::thread::spawn(move || {
            for l in input.lines() {
                let Ok(l) = l else { break };
                self.answer(&l);
            }
        });
    }
}

static LINE: OnceLock<Line> = OnceLock::new();

/// Attaches the window on this program's standard output and input. Called once, by the program that runs the brain
/// for Lightsmith's window; later calls change nothing.
pub fn attach_stdio() {
    if LINE.set(Line::new(Box::new(std::io::stdout()))).is_ok() {
        if let Some(l) = LINE.get() {
            l.listen(Box::new(std::io::BufReader::new(std::io::stdin())));
        }
    }
}

/// Attaches the window on this program's standard output only, for a program that reads standard input itself and
/// passes the window's lines to `Line::answer` (bob-core's starter.rs). Later calls give the line already attached.
pub fn attach_stdout() -> &'static Line {
    let _ = LINE.set(Line::new(Box::new(std::io::stdout())));
    LINE.get().expect("set above")
}

/// outside::Real's window: false when none is attached.
pub fn tell(msg: &Value) -> bool {
    LINE.get().is_some_and(|l| l.tell(msg))
}

/// outside::Real's window question: None when none is attached or it didn't answer in time.
pub fn ask(msg: &Value, wait: Duration) -> Option<Value> {
    LINE.get().and_then(|l| l.ask(msg, wait))
}

/// outside::Real's launch: starts a program with no window of ours and lets it run on (Node's spawn with detached
/// and unref). Its end is waited for on a thread, so it never stays behind as a zombie.
pub fn launch(exe: &str, args: &[String]) -> bool {
    use std::process::{Command, Stdio};
    match Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut c) => {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
            true
        }
        Err(_) => false,
    }
}

fn announce(b: &Brain, text: &str) {
    if let Some(d) = b.agent.get() {
        d.broadcast(json!({ "type": "announce", "text": text }));
    }
}

/// POST /api/window-front { which }: bring Lightsmith's window to the front (a reminder, a finished job). Only from this
/// computer; `shown` says whether a window took it.
pub fn post_window_front(b: &Brain, c: &Call) -> Reply {
    let which = crate::js::string_or_empty(c.body.as_ref().and_then(|v| v.get("which")));
    let shown = c.local && b.outside.window(&json!({ "do": "show", "which": which }));
    Reply::ok(json!({ "ok": true, "shown": shown }))
}

/// POST /api/window-bar: the page's bar colours for a window that paints its own bar. Lightsmith's window keeps the
/// system's title bar, as Bob Light's did, so there is nothing to paint.
pub fn post_window_bar(_b: &Brain, _c: &Call) -> Reply {
    Reply::ok(json!({ "ok": true }))
}

/// POST /api/watchdog/restart: the Restart button under "the app froze for a while". Only on this computer and only
/// with Lightsmith's window, which starts the app again; otherwise the person is asked to.
pub fn post_watchdog_restart(b: &Brain, c: &Call) -> Reply {
    if !c.local || !b.outside.window(&json!({ "do": "restart" })) {
        return Reply::ok(json!({ "ok": false, "error": "Close Lightsmith and open it again." }));
    }
    crate::logbook::log(&b.cfg(), "watchdog", "restarting (your click)");
    Reply::ok(json!({ "ok": true }))
}

/// POST /api/quit: close for an update. Only on this computer. The window closes, and with it the brain it started.
pub fn post_quit(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    crate::logbook::log(&b.cfg(), "settings", "closing for an update");
    announce(b, "Closing to switch to the new version. Lightsmith opens again in a few seconds.");
    b.outside.window(&json!({ "do": "quit" }));
    Reply::ok(json!({ "ok": true }))
}

/// POST /api/wake: someone started typing, so the chat brain loads ahead of the message (brain-loading.js wake), unless
/// a job runs. Answers at once; the load goes on by itself.
pub fn post_wake(b: &Brain, _c: &Call) -> Reply {
    b.desk().wake_for_typing();
    Reply::ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[derive(Clone, Default)]
    struct Pipe(Arc<Mutex<Vec<u8>>>);
    impl Write for Pipe {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_message_is_one_tagged_line() {
        let p = Pipe::default();
        let l = Line::new(Box::new(p.clone()));
        assert!(l.tell(&json!({ "do": "show", "which": "chat" })));
        assert_eq!(String::from_utf8(p.0.lock().unwrap().clone()).unwrap(), "\u{1}bob {\"do\":\"show\",\"which\":\"chat\"}\n");
    }

    #[test]
    fn a_question_gets_the_answer_with_its_id() {
        let p = Pipe::default();
        let l: &'static Line = Box::leak(Box::new(Line::new(Box::new(p.clone()))));
        let asker = std::thread::spawn(move || l.ask(&json!({ "do": "pick", "folder": true }), Duration::from_secs(5)));
        // Wait for the question, then answer another id first (dropped) and then its own.
        let id = loop {
            let text = String::from_utf8(p.0.lock().unwrap().clone()).unwrap();
            if let Some(j) = text.strip_prefix(TAG) {
                break serde_json::from_str::<Value>(j.trim()).unwrap()["id"].as_u64().unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        l.answer(&format!("{{\"id\":{},\"value\":\"wrong\"}}", id + 100));
        l.answer("not json");
        l.answer(&format!("{{\"id\":{id},\"value\":\"/work/bundles\"}}"));
        assert_eq!(asker.join().unwrap(), Some(json!("/work/bundles")));
    }

    #[test]
    fn a_question_nobody_answers_gives_up() {
        let l = Line::new(Box::new(Pipe::default()));
        assert_eq!(l.ask(&json!({ "do": "pick" }), Duration::from_millis(20)), None);
        assert!(l.waiting.lock().unwrap().is_empty());
    }
}
