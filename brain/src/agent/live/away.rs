//! Sending a job to another Mesh device and bringing back its reply, cards and files (Bob: src/share-jobs.js sendAway,
//! brain-queue.js pump), and the desk's side of a job taken in from one. Which job goes, and where, is mesh_jobs.rs.

use super::*;
use crate::mesh_jobs::{self, Facts, Plan, Senders, Target};
use crate::mesh_link;
use crate::outside::{Cut, Opened};
use std::io::Read;

/// How long the parts of a sent job may take. Tests pass short ones.
#[derive(Clone, Copy)]
pub struct AwayTimes {
    /// The other device hasn't started it: it comes back here.
    pub not_started: Duration,
    /// Nothing heard, not even the ping every 15 seconds.
    pub quiet: Duration,
    /// Between tries to reach it again.
    pub again: Duration,
    /// Between tries for one file.
    pub file: [Duration; 2],
    /// Before devices are asked again for a job none could take.
    pub ask: Duration,
}

impl Default for AwayTimes {
    fn default() -> Self {
        let s = Duration::from_secs;
        AwayTimes { not_started: s(120), quiet: s(60), again: s(2), file: [s(2), s(5)], ask: s(60) }
    }
}

const RECONNECTS: usize = 3;
/// Asked this often for a job this computer can't do, then the job runs here and says what is missing.
const ASKS: u64 = 10;

/// A job another device is doing now.
pub(super) struct AwayNow {
    target: Target,
    remote: Mutex<Option<String>>,
    cut: Arc<Cut>,
}

impl AwayNow {
    pub(super) fn stop(&self) {
        self.cut.cut();
    }
}

/// How a sent job ended.
#[derive(Default)]
struct Back {
    reply: String,
    after: u64,
    started: bool,
    finished: bool,
    failed: String,
    media: Vec<Value>,
    missing: Vec<String>,
    /// OK cards from the other device still open here.
    cards: Vec<String>,
}

fn guest_of(j: &Job) -> Option<&Value> {
    j.extra.get("guest").filter(|g| js::truthy(Some(g)))
}

/// Reads an answer piece by piece on a thread of its own, so a line that goes quiet is noticed. `on` gives false to
/// stop. Err: it went quiet, or broke.
fn read_live(r: Opened, cut: &Arc<Cut>, quiet: Duration, on: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), String> {
    let (tx, rx) = mpsc::sync_channel::<Result<Vec<u8>, String>>(8);
    let mut body = r.body;
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let piece = match body.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => Ok(buf[..n].to_vec()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => Err(e.to_string()),
            };
            let end = piece.is_err();
            if tx.send(piece).is_err() || end {
                return;
            }
        }
    });
    loop {
        match rx.recv_timeout(quiet) {
            Ok(Ok(b)) => {
                if !on(&b) {
                    cut.cut();
                    return Ok(());
                }
            }
            Ok(Err(e)) => return Err(e),
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                cut.cut();
                return Err("went quiet".into());
            }
        }
    }
}

impl Desk {
    /// The way to send jobs to other devices, where the app gives one.
    pub fn set_senders(&self, s: Arc<Senders>, times: AwayTimes) {
        *self.inner.senders.lock().unwrap() = Some((s, times));
    }
    fn senders(&self) -> Option<(Arc<Senders>, AwayTimes)> {
        self.inner.senders.lock().unwrap().clone()
    }

    /// The jobs this computer does for other devices.
    pub fn guests(&self) -> Arc<mesh_jobs::Guests> {
        self.inner.bus.guests.clone()
    }

    // ---- chats that are never saved ------------------------------------------------------------------------------

    /// A guest chat's messages, kept in memory only.
    pub fn guest_chat(&self, id: &str) -> Vec<Value> {
        self.inner.guest_chats.lock().unwrap().get(id).cloned().unwrap_or_default()
    }
    /// A guest chat ended: its messages go. A public room's last lines stay for its next job.
    pub fn end_guest_chat(&self, id: &str) {
        if mesh_jobs::is_room_chat(id) {
            return;
        }
        self.inner.guest_chats.lock().unwrap().remove(id);
    }
    pub(super) fn keep_guest_chat(&self, id: &str, msgs: &[Value]) {
        let kept = if mesh_jobs::is_room_chat(id) { mesh_jobs::keep_lines(msgs) } else { msgs.to_vec() };
        self.inner.guest_chats.lock().unwrap().insert(id.into(), kept);
    }
    pub(super) fn chat_msgs(&self, session: &str) -> Vec<Value> {
        if crate::chats::is_guest_id(session) {
            return self.guest_chat(session);
        }
        std::fs::read_to_string(self.file_of(session)).ok().and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()).unwrap_or_default()
    }

    /// Messages for a chat from outside its own turn. While a job runs in that chat they wait for its end, since the
    /// turn writes the chat whole.
    fn add_to_chat(&self, session: &str, add: Vec<Value>) {
        let mut st = self.inner.st.lock().unwrap();
        let running = st.running.as_ref().map(|r| r.0.clone());
        if running.is_some_and(|id| st.queue.iter().any(|j| j.id == id && j.session == session)) {
            st.late.push((session.to_string(), add));
            return;
        }
        self.write_to_chat(session, add);
    }
    /// The messages that waited for the running job's chat (called with the desk held and no job running).
    pub(super) fn add_late(&self, st: &mut State) {
        for (session, add) in std::mem::take(&mut st.late) {
            self.write_to_chat(&session, add);
        }
    }
    fn write_to_chat(&self, session: &str, add: Vec<Value>) {
        let mut msgs = self.chat_msgs(session);
        msgs.extend(add);
        let size = (self.inner.setup.env)().ok().and_then(|e| crate::status::model_for(&e.cfg, "bob").2);
        let fit = chats::Fit { keep: chats::history_keep(size.unwrap_or(0)), ctx: size.map_or(flow::LOW_CTX as usize, |c| c as usize) };
        self.save(&self.file_of(session), &mut msgs, &fit, 0, session);
    }

    // ---- a job from another device -------------------------------------------------------------------------------

    /// A job from another device goes in the queue, in a chat of its own that is never saved. Returns its id.
    pub fn take_guest(&self, text: &str, effort: &str, kind: &str, guest: Value, context: Vec<Value>, keep: Option<Box<dyn FnOnce(String) + Send>>) -> String {
        let id = new_uuid();
        let session: String = "guest-".chars().chain(random_bytes(6).iter().flat_map(|b| format!("{b:02x}").chars().collect::<Vec<_>>())).collect();
        self.keep_guest_chat(&session, &context);
        self.queue_guest(id, session, text, effort, kind, guest, keep).0
    }

    /// A stranger's request in a public room (bots/discord.rs): a guest job in the room's own chat. `guest` is { from,
    /// public, tools }. Answers the job's id and how many jobs are ahead of it.
    pub fn guest(&self, session: &str, text: &str, guest: &Value) -> (String, usize) {
        self.queue_guest(new_uuid(), session.into(), text, "low", guess_kind(text, false), guest.clone(), None)
    }

    #[allow(clippy::too_many_arguments)]
    fn queue_guest(&self, id: String, session: String, text: &str, effort: &str, kind: &str, guest: Value, keep: Option<Box<dyn FnOnce(String) + Send>>) -> (String, usize) {
        self.guests().expect(&id, keep);
        self.touch();
        if let Some(b) = self.beside() {
            b.pause();
        }
        let extra = Map::from_iter([("guest".to_string(), guest)]);
        let job = Job { id: id.clone(), session, text: text.into(), effort: effort.into(), kind: kind.into(), state: "waiting".into(), at: self.now(), no_home: true, extra, ..Job::default() };
        let mut st = self.inner.st.lock().unwrap();
        st.queue.push(job);
        self.save_queue(&mut st);
        let ahead = st.queue.iter().filter(|j| j.waiting() && j.id != id).count() + usize::from(st.running.is_some());
        self.away_pass(&mut st);
        self.start_worker(&mut st);
        (id, ahead)
    }

    /// Stops one job, waiting or running. A waiting one still tells whoever follows it that it is over.
    pub fn stop_job(&self, id: &str) -> bool {
        let mut st = self.inner.st.lock().unwrap();
        let Some(j) = st.queue.iter().find(|j| j.id == id) else { return false };
        let (waiting, session) = (j.waiting(), j.session.clone());
        let ok = self.cancel_in(&mut st, id);
        drop(st);
        if ok && waiting {
            self.inner.bus.send(json!({ "type": "done", "turnId": id, "sessionId": session }));
            self.end_guest_chat(&session);
        }
        ok
    }

    // ---- which waiting jobs go -----------------------------------------------------------------------------------

    /// brain-queue.js pump's part on other devices: each waiting job that one of them should do is held here while it
    /// is sent. A chat with one device always goes there, never to this computer's model.
    pub(super) fn away_pass(&self, st: &mut State) {
        let Some((senders, _)) = self.senders() else { return };
        if !st.queue.iter().any(|j| j.waiting() && !j.drop_after && !j.extra.contains_key("away")) {
            return;
        }
        let Ok(env) = (self.inner.setup.env)() else { return };
        let (now, busy) = (self.now(), st.running.is_some());
        let known: std::cell::OnceCell<mesh_jobs::Can> = std::cell::OnceCell::new();
        let can = || *known.get_or_init(|| env.machine.as_ref().map(|m| mesh_jobs::Can::now(&env.cfg, m)).unwrap_or(mesh_jobs::Can { pictures: true, video: true, music: true, sfx: true, model3d: true, web: true, think: true }));
        for j in st.queue.iter_mut().filter(|j| j.waiting() && !j.drop_after && !j.extra.contains_key("away")) {
            let plan = if mesh_jobs::is_net_chat(&j.session) {
                let to = senders.mesh.devices().into_iter().map(|d| d.address).find(|a| mesh_jobs::net_chat_id(a) == j.session);
                Plan { need: "chat", why: "guest", to: Some(to.unwrap_or_default()) }
            } else {
                let later = |k: &str| j.extra.get(k).and_then(Value::as_i64).is_some_and(|t| t > now);
                // One you hired a rented GPU for runs there.
                let hired = j.extra.get("rentOk") == Some(&json!(true));
                if hired || j.extra.contains_key("noAway") || later("awayHold") || later("awayAfter") {
                    continue;
                }
                let facts = Facts { text: &j.text, kind: &j.kind, effort: &j.effort, pictures: !j.refs.is_empty(), guest: guest_of(j) };
                match mesh_jobs::away_plan(&env.cfg, facts, &can, waits_for_gaming(&env.cfg, &j.kind, &j.effort), busy) {
                    Some(p) => p,
                    None => continue,
                }
            };
            // Held while the devices are asked, so the worker doesn't start it here too.
            j.extra.insert("away".into(), json!({ "pending": true }));
            let (me, id, s) = (self.clone(), j.id.clone(), senders.clone());
            std::thread::spawn(move || {
                if !me.send_away(&s, &id, &plan) {
                    me.nobody(&s, &id, &plan);
                }
            });
        }
    }

    /// Changes one job under the desk's lock and saves the queue. None when it is gone.
    fn change<T>(&self, id: &str, f: impl FnOnce(&mut Job) -> T) -> Option<T> {
        let mut st = self.inner.st.lock().unwrap();
        let out = f(st.queue.iter_mut().find(|j| j.id == id)?);
        self.save_queue(&mut st);
        Some(out)
    }

    /// No device took the job: it carries on here, or, when this computer can't do it, waits for one that can.
    fn nobody(&self, s: &Senders, id: &str, plan: &Plan) {
        let wait = self.senders().map_or(Duration::from_secs(60), |x| x.1.ask);
        if plan.why == "guest" {
            let name = plan.to.as_deref().filter(|a| !a.is_empty()).and_then(|a| s.mesh.devices().into_iter().find(|d| d.address == a)).map(|d| d.label().to_string());
            let why = match &name {
                Some(n) => format!("{n} isn't taking chats right now. On {n}, switch on Settings, Mesh, Accept jobs."),
                None => "That device isn't on this computer's Mesh list any more.".into(),
            };
            return self.end_net_chat(id, &why);
        }
        let could = s.any_could(plan.need);
        let until = self.now() + wait.as_millis() as i64;
        let first = self.change(id, |j| {
            j.extra.shift_remove("away");
            j.extra.insert("awayAfter".into(), json!(until));
            if plan.why != "cant" {
                return None;
            }
            let asks = j.extra.get("awayWaits").and_then(Value::as_u64).unwrap_or(0) + 1;
            if !could || asks > ASKS {
                j.extra.insert("noAway".into(), json!(true));
                return None;
            }
            j.extra.insert("awayWaits".into(), json!(asks));
            j.extra.insert("awayHold".into(), json!(until));
            Some((asks == 1, j.session.clone()))
        });
        if let Some(Some((say, session))) = first {
            if say {
                self.inner.bus.send(json!({ "type": "busy-note", "sessionId": session, "jobId": id, "text": mesh_jobs::wait_line(plan.need) }));
            }
            let me = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(wait + Duration::from_millis(50));
                me.kick();
            });
        }
        self.kick();
    }

    /// failNetChat: a chat with a device that couldn't take it says so in that chat, and never runs here.
    fn end_net_chat(&self, id: &str, why: &str) {
        let now = self.now();
        let Some((session, text, at)) = self.change(id, |j| {
            j.extra.shift_remove("away");
            j.state = "failed".into();
            j.error = Some(js::slice(why, 200));
            j.done_at = Some(now);
            (j.session.clone(), j.text.clone(), j.at)
        }) else {
            return;
        };
        self.add_to_chat(&session, vec![json!({ "role": "user", "content": text, "at": at }), json!({ "role": "assistant", "content": format!("*({why})*"), "at": now })]);
        for ev in [json!({ "type": "error", "text": why }), json!({ "type": "done" })] {
            self.send_for(id, &session, ev);
        }
    }

    fn send_for(&self, id: &str, session: &str, mut ev: Value) {
        ev["turnId"] = json!(id);
        ev["sessionId"] = json!(session);
        self.inner.bus.send(ev);
    }

    // ---- sending one ---------------------------------------------------------------------------------------------

    /// sendAway: the job goes to the best device that can do it, and its reply, cards and files come back here. False:
    /// no device took it.
    fn send_away(&self, s: &Senders, id: &str, plan: &Plan) -> bool {
        let times = self.senders().map(|x| x.1).unwrap_or_default();
        let public = {
            let st = self.inner.st.lock().unwrap();
            let Some(j) = st.queue.iter().find(|j| j.id == id && j.waiting()) else { return true };
            guest_of(j).filter(|g| g["public"] == true).map(|g| json!({ "from": g["from"], "tools": g["tools"].as_array().cloned().unwrap_or_default() }))
        };
        let target = match &plan.to {
            Some(a) => s.pick_one(a),
            None => s.pick(plan.need, public.is_some()),
        };
        let Some(target) = target else { return false };
        let (name, need) = (target.name.clone(), plan.need);
        let away = Arc::new(AwayNow { target, remote: Mutex::new(None), cut: Cut::new() });
        let job = {
            let mut st = self.inner.st.lock().unwrap();
            let now = self.now();
            // Stopped or paused while the devices were asked.
            let Some(j) = st.queue.iter_mut().find(|j| j.id == id && j.waiting()) else { return true };
            j.state = "working".into();
            j.started_at = Some(now);
            j.steps.clear();
            j.extra.insert("away".into(), json!({ "name": name, "need": need }));
            let job = j.clone();
            st.away.insert(id.to_string(), away.clone());
            self.save_queue(&mut st);
            job
        };
        let emit = |ev: Value| self.send_for(id, &job.session, ev);
        let cfg = (self.inner.setup.env)().map(|e| e.cfg).unwrap_or(Value::Null);
        let log = |t: String| crate::logbook::log(&cfg, "away", &t);
        let words: Vec<Value> = self.chat_msgs(&job.session).iter().filter(|m| (m["role"] == "user" || m["role"] == "assistant") && m.get("tool_calls").is_none_or(Value::is_null)).filter_map(|m| m["text"].as_str().or(m["content"].as_str()).map(|t| json!({ "role": m["role"], "content": t }))).collect();
        let mut ask = json!({ "protocol": 1, "from": s.mesh.name(), "need": need, "text": job.text, "effort": job.effort, "context": words[words.len().saturating_sub(8)..] });
        if let Some(r) = &public {
            ask["room"] = r.clone();
        }
        let quiet = need == "chat" && self.net_quiet(&job.session);
        if need == "chat" {
            ask["web"] = json!(cfg["webSearch"] == true);
            if quiet {
                ask["answer"] = json!(false);
            }
        }
        let d = &away.target.device;
        let (status, said) = match s.mesh.call(d, "POST", "/api/guest/jobs", Some(&ask), Duration::from_secs(5), &away.cut) {
            Ok(r) => (r.status, mesh_link::json_of(r)),
            Err(_) => (0, Value::Null),
        };
        let ok = (200..300).contains(&status);
        if ok && quiet && said["saved"] == true {
            let line = format!("*(Sent to {name} and kept in its chats. No answer was asked for.)*");
            self.add_to_chat(&job.session, vec![json!({ "role": "user", "content": job.text, "at": job.at }), json!({ "role": "assistant", "content": line, "at": self.now() })]);
            self.end_away(id, "done", None, None);
            emit(json!({ "type": "token", "text": line }));
            emit(json!({ "type": "done" }));
            return true;
        }
        let remote = said["jobId"].as_str().filter(|r| ok && r.len() == 36 && r.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')).map(str::to_string);
        let Some(remote) = remote else {
            self.inner.st.lock().unwrap().away.remove(id);
            if away.cut.is_cut() {
                self.end_away(id, "cancelled", None, None);
                emit(json!({ "type": "done" }));
                return true;
            }
            s.said_no(&d.address);
            self.change(id, |j| {
                j.state = "waiting".into();
                j.extra.insert("away".into(), json!({ "pending": true }));
            });
            return false;
        };
        *away.remote.lock().unwrap() = Some(remote.clone());
        emit(json!({ "type": "start", "text": js::slice(&job.text, 140) }));
        emit(json!({ "type": "away", "action": "start", "name": name, "need": need, "what": mesh_jobs::need_words(need), "why": plan.why }));
        log(format!("{need} job sent to {name} ({})", plan.why));

        let back = self.follow(s, id, &job, &away, &remote, &times);
        let stopped = away.cut.is_cut() && back.failed.is_empty();
        if !back.finished {
            let _ = s.mesh.call(d, "POST", &format!("/api/guest/jobs/{remote}/stop"), Some(&json!({})), Duration::from_secs(3), &Cut::new());
        }
        {
            let mut st = self.inner.st.lock().unwrap();
            st.away.remove(id);
            st.away_cards.retain(|_, j| j != id);
        }
        for c in &back.cards {
            emit(json!({ "type": "approval-result", "id": c, "allowed": false }));
        }
        self.finish_away(id, &job, plan, &name, back, stopped, &emit);
        true
    }

    /// The end of a sent job: brought back here when the device never started it, else its reply and files kept.
    fn finish_away(&self, id: &str, job: &Job, plan: &Plan, name: &str, back: Back, stopped: bool, emit: &dyn Fn(Value)) {
        let now = self.now();
        let mut failed = back.failed.clone();
        if !back.started && !failed.is_empty() && plan.need != "chat" {
            emit(json!({ "type": "away", "action": "back", "name": name, "why": failed }));
            self.change(id, |j| {
                j.state = if j.drop_after { "cancelled".into() } else { "waiting".into() };
                j.extra.shift_remove("away");
                j.extra.insert("noAway".into(), json!(true));
                j.steps.clear();
            });
            emit(json!({ "type": "done" }));
            self.kick();
            return;
        }
        // A picture, clip, song or sound job that ends without a file isn't done, whatever the words say.
        if let Some(what) = mesh_jobs::makes(plan.need).filter(|_| back.finished && failed.is_empty() && back.media.is_empty()) {
            if back.missing.is_empty() {
                failed = format!("finished, but no {what} came back");
                emit(json!({ "type": "error", "text": format!("{name} finished, but no {what} came back, so it wasn't made. Try again runs it here or on another device.") }));
            } else {
                failed = "made it, but the file didn't come across".into();
            }
        }
        let tail = if stopped {
            "\n\n*(Stopped.)*".to_string()
        } else if !back.finished {
            format!("\n\n*({name} {failed}.)*")
        } else {
            String::new()
        };
        let mut answer = json!({ "role": "assistant", "content": format!("{}{tail}", back.reply), "at": now, "away": name });
        if !back.media.is_empty() {
            answer["media"] = json!(back.media);
        }
        self.add_to_chat(&job.session, vec![json!({ "role": "user", "content": job.text, "at": job.at }), answer]);
        if stopped {
            emit(json!({ "type": "token", "text": tail }));
            self.end_away(id, "cancelled", None, Some(name));
        } else if back.finished && failed.is_empty() {
            self.end_away(id, "done", None, Some(name));
        } else {
            if !back.finished {
                emit(json!({ "type": "error", "text": format!("{name} {failed}. Try again runs it here or on another device.") }));
            }
            self.end_away(id, "failed", Some(js::slice(&format!("{name} {failed}"), 200)), Some(name));
        }
        emit(json!({ "type": "done" }));
        self.kick();
    }

    /// A sent job is over: its state, and which device ran it (sentTo), on the Tasks list.
    fn end_away(&self, id: &str, state: &str, error: Option<String>, by: Option<&str>) {
        let now = self.now();
        let mut st = self.inner.st.lock().unwrap();
        st.away.remove(id);
        if let Some(j) = st.queue.iter_mut().find(|j| j.id == id) {
            j.state = state.into();
            j.error = error;
            j.done_at = Some(now);
            j.pausing = false;
            j.extra.shift_remove("away");
            if let Some(n) = by {
                j.extra.insert("sentTo".into(), json!(n));
            }
        }
        // Remove pressed while it ran.
        st.queue.retain(|j| j.id != id || !j.drop_after);
        self.save_queue(&mut st);
        drop(st);
        self.touch();
    }

    /// Follows a sent job's events until it is done, reaching for the device again when the line drops.
    fn follow(&self, s: &Senders, id: &str, job: &Job, away: &AwayNow, remote: &str, times: &AwayTimes) -> Back {
        let mut back = Back::default();
        let d = &away.target.device;
        let t0 = Instant::now();
        let mut drops = 0;
        while !back.finished && !away.cut.is_cut() {
            let life = Cut::new();
            let l = life.clone();
            away.cut.on_cut(move || l.cut());
            let before = back.after;
            let path = format!("/api/guest/jobs/{remote}/events?after={before}");
            match s.mesh.call(d, "GET", &path, None, Duration::from_secs(8), &life) {
                Ok(r) if r.status == 404 => {
                    if back.failed.is_empty() {
                        back.failed = "lost the job (was it restarted?)".into();
                    }
                    break;
                }
                Ok(r) if (200..300).contains(&r.status) => {
                    let mut buf: Vec<u8> = Vec::new();
                    let read = read_live(r, &life, times.quiet, &mut |piece| {
                        buf.extend_from_slice(piece);
                        while let Some(i) = buf.windows(2).position(|w| w == b"\n\n") {
                            let line = String::from_utf8_lossy(&buf[..i]).trim().to_string();
                            buf.drain(..i + 2);
                            if let Some(ev) = line.strip_prefix("data:").and_then(|t| serde_json::from_str::<Value>(t).ok()) {
                                self.heard(s, id, job, away, remote, times, &mut back, ev);
                            }
                        }
                        // One endless line is no event.
                        buf.len() < 32 << 20 && !back.finished && (back.started || t0.elapsed() < times.not_started)
                    });
                    // A line that brought something starts the count again.
                    if read.is_ok() && back.after > before {
                        drops = 0;
                    }
                }
                _ => {}
            }
            if back.finished || away.cut.is_cut() {
                break;
            }
            if !back.started && t0.elapsed() >= times.not_started {
                back.failed = "didn't start it".into();
                break;
            }
            drops += 1;
            if drops > RECONNECTS {
                if back.failed.is_empty() {
                    back.failed = "went quiet partway through".into();
                }
                break;
            }
            std::thread::sleep(times.again);
        }
        back
    }

    /// One event of a sent job.
    #[allow(clippy::too_many_arguments)]
    fn heard(&self, s: &Senders, id: &str, job: &Job, away: &AwayNow, remote: &str, times: &AwayTimes, back: &mut Back, mut ev: Value) {
        let n = ev["n"].as_u64().unwrap_or(0);
        if n != 0 && n <= back.after {
            return;
        }
        back.after = back.after.max(n);
        let name = &away.target.name;
        let kind = ev["type"].as_str().unwrap_or("").to_string();
        let emit = |ev: Value| self.send_for(id, &job.session, ev);
        match kind.as_str() {
            "start" => back.started = true,
            "done" => back.finished = true,
            "token" => {
                if let Some(t) = ev["text"].as_str() {
                    back.reply.push_str(t);
                    emit(json!({ "type": "token", "text": t }));
                }
            }
            "token-undo" => {
                let n = ev["chars"].as_u64().unwrap_or(0) as usize;
                back.reply = js::slice(&back.reply, js::len16(&back.reply).saturating_sub(n));
                emit(json!({ "type": "token-undo", "chars": n }));
            }
            "approval" => {
                let card = js::string(ev.get("id"));
                self.inner.st.lock().unwrap().away_cards.insert(card.clone(), id.to_string());
                back.cards.push(card);
                emit(ev);
            }
            "approval-result" => {
                let card = js::string(ev.get("id"));
                self.inner.st.lock().unwrap().away_cards.remove(&card);
                back.cards.retain(|c| *c != card);
                emit(ev);
            }
            "image" | "video" | "audio" => {
                let Some(url) = ev["url"].as_str().map(str::to_string) else { return };
                let made = url.strip_prefix("/images/").and_then(crate::files::decode_uri_component).unwrap_or_default();
                match self.fetch_file(s, away, remote, &url, &made, times) {
                    Ok(file) => {
                        let file_name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let here = format!("/images/{}", crate::files::encode_uri_component(&file_name));
                        let song = ev.get("song").filter(|s| s.is_object()).cloned();
                        if let Ok(env) = (self.inner.setup.env)() {
                            let _ = file_tools::made_add_with(&env, &js::ps(&file), &kind, &job.session, self.now(), song.clone());
                        }
                        let mut m = json!({ "type": kind, "url": here, "name": file_name });
                        let mut out = json!({ "type": kind, "url": here, "file": js::ps(&file) });
                        if let Some(song) = song {
                            if js::truthy(song.get("title")) {
                                m["title"] = song["title"].clone();
                                m["sound"] = song["sound"].clone();
                            }
                            out["song"] = song;
                        }
                        back.media.push(m);
                        emit(out);
                    }
                    Err(why) => {
                        let what = ev.pointer("/song/title").and_then(Value::as_str).unwrap_or(&made).to_string();
                        if let Ok(env) = (self.inner.setup.env)() {
                            crate::logbook::log(&env.cfg, "away", &format!("{name} made {what}, but it didn't come across: {why}"));
                        }
                        emit(json!({ "type": "error", "text": format!("{name} made {what}, but the file didn't come across to this computer. It is still on {name}.") }));
                        back.missing.push(what);
                    }
                }
            }
            "error" => {
                let t = ev["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("failed");
                back.failed = js::slice(t, 200);
                emit(json!({ "type": "error", "text": format!("{name}: {}", back.failed) }));
            }
            "needs-setup" => {
                let what = ev["what"].as_str().unwrap_or("a part").to_string();
                let gb = ev["sizeGB"].as_f64().filter(|g| *g > 0.0).map(|g| format!(" (about {} GB)", js::num(g))).unwrap_or_default();
                back.failed = format!("needs {what} set up first");
                emit(json!({ "type": "error", "text": format!("{name} can't make this yet: it needs {what}{gb} set up first. Open Lightsmith on {name} to set it up, then ask again.") }));
            }
            "tool" | "announce" | "correction" | "held" | "house" | "aside" => {
                if let Some(o) = ev.as_object_mut() {
                    o.shift_remove("n");
                }
                emit(ev);
            }
            _ => {}
        }
    }

    /// fetchFile: one file a sent job made, copied into this computer's save folder. Tried three times: a short break
    /// in the network shouldn't lose a song.
    fn fetch_file(&self, s: &Senders, away: &AwayNow, remote: &str, url: &str, name: &str, times: &AwayTimes) -> Result<PathBuf, String> {
        let env = (self.inner.setup.env)().map_err(|_| "the settings couldn't be read".to_string())?;
        let dir = PathBuf::from(env.cfg["painterDir"].as_str().filter(|d| !d.is_empty()).ok_or("no save folder is set")?);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = format!("/api/guest/jobs/{remote}/file?url={}", crate::files::encode_uri_component(url));
        let part = dir.join(format!(".{}.part", new_uuid()));
        let once = || -> Result<(), String> {
            let life = Cut::new();
            let l = life.clone();
            away.cut.on_cut(move || l.cut());
            let r = s.mesh.call(&away.target.device, "GET", &path, None, Duration::from_secs(15), &life)?;
            if !(200..300).contains(&r.status) {
                return Err(format!("answered {}", r.status));
            }
            let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
            let mut bad = None;
            read_live(r, &life, times.quiet, &mut |b| {
                bad = std::io::Write::write_all(&mut f, b).err();
                bad.is_none()
            })?;
            bad.map_or(Ok(()), |e| Err(e.to_string()))
        };
        let mut last = String::new();
        for i in 0..3 {
            match once() {
                Ok(()) => {
                    let to = mesh_jobs::unique_file(&dir, name);
                    return std::fs::rename(&part, &to).map(|_| to).map_err(|e| e.to_string());
                }
                Err(e) => last = e,
            }
            if away.cut.is_cut() {
                break;
            }
            if let Some(t) = times.file.get(i) {
                std::thread::sleep(*t);
            }
        }
        let _ = std::fs::remove_file(&part);
        Err(last)
    }

    /// answerAway: an answer on a card from a job another device is doing. None: not such a card.
    pub(super) fn answer_away(&self, card: &str, body: &Value) -> Option<Reply> {
        let away = {
            let st = self.inner.st.lock().unwrap();
            st.away.get(st.away_cards.get(card)?).cloned()
        };
        let sent = away.zip(self.senders()).is_some_and(|(a, (s, _))| {
            let Some(remote) = a.remote.lock().unwrap().clone() else { return false };
            let mut ask = json!({ "id": card });
            for k in ["allow", "rows", "items", "note"] {
                if let Some(v) = body.get(k) {
                    ask[k] = v.clone();
                }
            }
            s.mesh.call(&a.target.device, "POST", &format!("/api/guest/jobs/{remote}/approve"), Some(&ask), Duration::from_secs(5), &Cut::new()).is_ok_and(|r| (200..300).contains(&r.status))
        });
        Some(Reply::json(if sent { 200 } else { 502 }, json!({ "ok": true })))
    }

    /// "Send without asking for an answer" for the chat with one device.
    fn net_quiet(&self, session: &str) -> bool {
        self.inner.net_quiet.lock().unwrap().contains(session)
    }
    /// POST /api/net-chat/answer: whether that device should answer in this chat.
    pub fn set_net_answer(&self, session: &str, answer: bool) {
        let mut q = self.inner.net_quiet.lock().unwrap();
        if answer {
            q.remove(session);
        } else {
            q.insert(session.into());
        }
    }
}
