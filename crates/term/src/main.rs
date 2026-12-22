// Terminal Bob (Dec 2 2026, off by default; README.md): Bob in a terminal, like the coding tools that
// live there. It talks to his brain over the same local API as his page and quick view (bob-talk), so the chats,
// tools, Effort levels, sessions and cards are the very same ones. No emoji of its own.
//
//   bob-term [--port 7777] [--session main] [--effort medium] [--plain]
//
// If no Bob is answering, it starts one with no window (bob-light --headless, found beside it) and closes it again
// when you leave. Typing a line sends it; while Bob works, Ctrl+C (or /stop) stops him, and Ctrl+C when he's idle
// leaves. A card is answered with y or n, or the number of a choice.
mod hush;
mod render;

use bob_talk::chat::Chat;
use bob_talk::lock;
use bob_talk::net::Bob;
use render::{Paint, Term};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const EFFORTS: [(&str, &str); 4] = [("low", "Minimus"), ("medium", "Medius"), ("high", "Magnus"), ("extreme", "Maximus")];

pub const HELP: &str = "Type to talk to Bob. Commands:
  /effort [minimus|medius|magnus|maximus]   how much work he puts in (alone: shows it)
  /session NAME   switch to another chat (main is his usual one)
  /stop           stop what he's doing (Ctrl+C does too)
  /full           open full Bob's window, for cards and pages the terminal can't show
  /clear          clear the screen
  /help           this list
  /quit           leave (Ctrl+C when he's idle does too)
A card: answer y or n, or the number of a choice.";

enum In { Line(String), Event(Value), CtrlC, Gone }

struct Opts { port: u16, session: String, effort: String, plain: bool }

fn opts() -> Result<Opts, String> {
    let mut o = Opts { port: std::env::var("BOB_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(7777), session: "main".into(), effort: "medium".into(), plain: std::env::var_os("NO_COLOR").is_some() };
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        match x.as_str() {
            "--port" => o.port = a.next().and_then(|p| p.parse().ok()).ok_or("--port needs a number")?,
            "--session" => o.session = a.next().ok_or("--session needs a name")?,
            "--effort" => o.effort = effort_of(&a.next().unwrap_or_default()).ok_or("--effort is one of minimus, medius, magnus, maximus")?.to_string(),
            "--plain" => o.plain = true,
            "-h" | "--help" => { println!("bob-term [--port 7777] [--session main] [--effort medius] [--plain]\n\n{}", HELP); std::process::exit(0); }
            other => return Err(format!("I don't know {}. Try bob-term --help.", other)),
        }
    }
    Ok(o)
}

// "magnus", "Magnus" or "high" all mean the same level.
pub fn effort_of(w: &str) -> Option<&'static str> {
    let w = w.trim().to_lowercase();
    EFFORTS.iter().find(|(k, n)| *k == w || n.to_lowercase() == w).map(|(k, _)| *k)
}
fn effort_name(k: &str) -> &'static str { EFFORTS.iter().find(|(x, _)| *x == k).map(|(_, n)| *n).unwrap_or("Medius") }

// The passcode lock, asked for here (Dec 22 2026): who is signing in when several people share the computer, then their
// passcode, which doesn't show while it is typed.
struct Door { people: Vec<lock::Person>, who: Option<usize> }

impl Door {
    fn new(people: Vec<lock::Person>) -> Self { let who = (people.len() == 1).then_some(0); Door { people, who } }

    fn ask(&self) -> String {
        match self.who {
            Some(i) if self.people.len() > 1 => format!("Passcode for {}: ", self.people[i].name),
            Some(_) => "Passcode: ".into(),
            None => format!("Who is signing in?\n{}Number: ", self.people.iter().enumerate().map(|(i, p)| format!("  {}  {}\n", i + 1, p.name)).collect::<String>()),
        }
    }

    /// Whether what is typed next is a passcode, so it must not show.
    fn hidden(&self) -> bool { self.who.is_some() }

    /// A line typed at the door: who and passcode to try, or None for "ask again".
    fn line(&mut self, line: &str) -> Option<(String, String)> {
        match self.who {
            Some(i) => (!line.is_empty()).then(|| (self.people[i].id.clone(), line.to_string())),
            None => {
                let i = line.trim().parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < self.people.len())?;
                if !self.people[i].passcode { return Some((self.people[i].id.clone(), String::new())); }
                self.who = Some(i);
                None
            }
        }
    }
}

fn answering(port: u16) -> bool { TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(400)).is_ok() }

// bob-light beside this program (the kit), else in Bob's files (light/shell/target/release); BOB_LIGHT_EXE wins.
fn bob_light() -> Option<PathBuf> {
    let name = if cfg!(windows) { "bob-light.exe" } else { "bob-light" };
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    std::env::var_os("BOB_LIGHT_EXE").map(PathBuf::from).into_iter()
        .chain([dir.join(name), dir.join("..").join("..").join("..").join("shell").join("target").join("release").join(name)])
        .find(|f| f.is_file())
}

// No Bob answering: start one with no window, and wait for him (the first start can take a while).
fn start_bob(port: u16, p: &Paint) -> Result<Option<Child>, String> {
    if answering(port) { return Ok(None); }
    let exe = bob_light().ok_or("Bob isn't running, and I can't find bob-light beside me to start him. Open Bob first, or put bob-term in the Bob Light kit's folder.")?;
    eprintln!("{}", p.dim("Starting Bob with no window..."));
    let mut child = Command::new(exe).arg("--headless").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().map_err(|e| format!("I couldn't start Bob ({}).", e))?;
    let t = Instant::now();
    while !answering(port) {
        if let Ok(Some(_)) = child.try_wait() { return Err("Bob stopped while starting (see above). On Linux he needs a desktop session for now.".into()); }
        if t.elapsed() > Duration::from_secs(180) { let _ = child.kill(); let _ = child.wait(); return Err("Bob didn't answer within 3 minutes.".into()); }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(Some(child))
}

fn main() {
    let o = match opts() { Ok(o) => o, Err(e) => { eprintln!("{}", e); std::process::exit(2); } };
    let p = Paint { on: !o.plain };
    let started = match start_bob(o.port, &p) { Ok(c) => Arc::new(Mutex::new(c)), Err(e) => { eprintln!("{}", e); std::process::exit(1); } };
    let bob = Bob::new(o.port);
    let (tx, rx) = channel::<In>();

    // Bob's events, on their own thread.
    let (etx, erx) = channel::<Value>();
    bob.clone().listen(etx, || {});
    let t2 = tx.clone();
    std::thread::spawn(move || { for v in erx { if t2.send(In::Event(v)).is_err() { return; } } });
    // What you type, on its own thread (so his words keep streaming while you type).
    let t3 = tx.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line { Ok(l) => { if t3.send(In::Line(l)).is_err() { return; } } Err(_) => break }
        }
        let _ = t3.send(In::Gone);
    });
    let t4: Sender<In> = tx.clone();
    let _ = ctrlc::set_handler(move || { let _ = t4.send(In::CtrlC); });

    let mut chat = Chat::new(&o.session);
    let mut term = Term::new(p.clone());
    let mut effort = o.effort.clone();
    let out = &mut std::io::stdout();
    let mut door: Option<Door> = None;
    let ask = |door: &Door| {
        hush::echo(!door.hidden());
        print!("{}", door.ask());
        let _ = std::io::stdout().flush();
    };
    // Closed: says so once, and asks. True while it is.
    let shut = |door: &mut Option<Door>| -> bool {
        if !lock::locked(&bob.base) { return false; }
        if door.is_none() {
            println!("\n{}\n{}", p.accent("Lightsmith is locked. Ctrl+C leaves."), p.dim(lock::FORGOT));
            ask(door.insert(Door::new(lock::people(&bob))));
        }
        true
    };
    if let Ok(h) = bob.get(&format!("/api/history?session={}", o.session)) { chat.load_history(&h); }
    if !shut(&mut door) {
        let _ = write!(out, "{}", term.history(&chat, 6));
        term.caught_up(&chat);
        println!("{}", p.dim(&format!("Bob in a terminal. Chat: {}. Effort: {}. /help for commands.", o.session, effort_name(&effort))));
        term.prompt(out, &chat);
    }

    let leave = |code: i32| -> ! {
        hush::echo(true);
        if let Some(mut c) = started.lock().unwrap().take() { let _ = c.kill(); let _ = c.wait(); }
        std::process::exit(code);
    };
    for msg in rx {
        let was = door.is_some();
        if shut(&mut door) {
            match &msg {
                In::CtrlC => { println!(); leave(0) }
                In::Gone => leave(0),
                // A line sent off just before the door closed isn't a passcode.
                In::Line(line) if was => {
                    let d = door.as_mut().expect("shut opened it");
                    let hidden = d.hidden();
                    let tried = d.line(line);
                    hush::echo(true);
                    if hidden { println!(); }
                    let Some((who, code)) = tried else { ask(d); continue };
                    if let Err(e) = lock::unlock(&bob, &who, &code) { println!("{}", p.problem(&e)); *d = Door::new(std::mem::take(&mut d.people)); ask(d); continue; }
                }
                _ => continue,
            }
        }
        // Open again, here or switched off somewhere else: the chat of whoever is in now.
        if door.take().is_some() {
            hush::echo(true);
            chat = Chat::new(&chat.session);
            if let Ok(h) = bob.get(&format!("/api/history?session={}", chat.session)) { chat.load_history(&h); }
            println!();
            let _ = write!(out, "{}", term.history(&chat, 6));
            term.caught_up(&chat);
            println!("{}", p.dim(&format!("Bob in a terminal. Chat: {}. Effort: {}. /help for commands.", chat.session, effort_name(&effort))));
            term.prompt(out, &chat);
            // It was typed at the prompt, so it is never sent to the chat.
            if let In::Line(_) = msg { continue; }
        }
        match msg {
            In::Event(ev) => {
                if chat.on_event(&ev) {
                    let _ = write!(out, "{}", term.update(&chat, ev.get("type").and_then(|t| t.as_str()).unwrap_or("")));
                    if ev.get("type").and_then(|t| t.as_str()) == Some("done") { term.prompt(out, &chat); }
                    let _ = out.flush();
                }
            }
            In::CtrlC => {
                if chat.busy { let _ = bob.post("/api/stop", &json!({})); println!("\n{}", p.dim("Stopping...")); } else { println!(); leave(0); }
            }
            In::Gone => leave(0),
            In::Line(line) => {
                let line = line.trim().to_string();
                if line.is_empty() { term.prompt(out, &chat); continue; }
                // A card waiting for an answer takes y / n / a number first.
                if let Some((id, body)) = term.card_answer(&chat, &line) {
                    match bob.post("/api/approve", &body) { Ok(_) => term.answered(&mut chat, &id, &body), Err(e) => println!("{}", p.problem(&e)) }
                    continue;
                }
                if let Some(cmd) = line.strip_prefix('/') {
                    let (c, arg) = cmd.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((cmd, ""));
                    match c {
                        "quit" | "exit" | "q" => leave(0),
                        "help" | "?" => println!("{}", HELP),
                        "stop" => { if let Err(e) = bob.post("/api/stop", &json!({})) { println!("{}", p.problem(&e)); } }
                        "full" => { match bob.post("/api/harness/show", &json!({})) { Ok(_) => println!("{}", p.dim("Opened full Bob.")), Err(e) => println!("{}", p.problem(&e)) } }
                        "clear" => { print!("\x1b[2J\x1b[H"); }
                        "effort" if arg.is_empty() => println!("Effort: {}", effort_name(&effort)),
                        "effort" => match effort_of(arg) { Some(k) => { effort = k.into(); println!("{}", p.dim(&format!("Effort: {}.", effort_name(&effort)))); } None => println!("{}", p.problem("Effort is one of Minimus, Medius, Magnus, Maximus.")) },
                        "session" if arg.is_empty() => println!("Chat: {}", chat.session),
                        "session" => {
                            chat = Chat::new(arg);
                            if let Ok(h) = bob.get(&format!("/api/history?session={}", arg)) { chat.load_history(&h); }
                            let _ = write!(out, "{}", term.history(&chat, 6));
                            term.caught_up(&chat);
                            println!("{}", p.dim(&format!("Chat: {}.", arg)));
                        }
                        _ => println!("{}", p.problem("I don't know that command. /help lists them.")),
                    }
                    term.prompt(out, &chat);
                    continue;
                }
                chat.said(&line);
                term.caught_up(&chat); // you see what you typed already
                match bob.post("/api/chat", &json!({ "sessionId": chat.session, "text": line, "effort": effort })) {
                    Ok(v) => { if let Some(n) = v.get("ahead").and_then(|a| a.as_u64()).filter(|n| *n > 0) { println!("{}", p.dim(&format!("Queued, {} ahead.", n))); } }
                    Err(e) => { println!("{}", p.problem(&e)); term.prompt(out, &chat); }
                }
                let _ = out.flush();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, name: &str, passcode: bool) -> lock::Person { lock::Person { id: id.into(), name: name.into(), passcode } }

    #[test]
    fn with_one_person_only_the_passcode_is_asked_for() {
        let mut d = Door::new(vec![person("main", "Owner", true)]);
        assert!(d.hidden() && d.ask() == "Passcode: ");
        assert_eq!(d.line(""), None);
        assert_eq!(d.line(" a code "), Some(("main".into(), " a code ".into())), "just as it was typed");
    }

    #[test]
    fn with_several_people_it_asks_who_first() {
        let mut d = Door::new(vec![person("main", "Owner", true), person("a", "Sam", true), person("b", "Lee", false)]);
        assert!(!d.hidden() && d.ask().contains("2  Sam"));
        assert_eq!(d.line("7"), None);
        assert_eq!(d.line("3"), Some(("b".into(), String::new())), "no passcode to ask for");
        assert_eq!(d.line("2"), None);
        assert!(d.hidden() && d.ask() == "Passcode for Sam: ");
        assert_eq!(d.line("code"), Some(("a".into(), "code".into())));
    }
}
