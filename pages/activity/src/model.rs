//! What the Activity page shows and what each button sends, with no drawing, so it tests without a window.
//!
//! Tasks are Bob's job queue (`GET /api/queue`, the `queue` event); downloads are the model shop's list
//! (`GET /api/downloads`, the `downloads` event, and a `download` event about once a second while one runs). The
//! rules for which buttons a row gets follow Bob's Tasks panel and Downloads manager (`app/public/lists.js`).
use lightsmith_ui::widgets::Status;
use serde_json::{json, Value};

/// One brain call a button makes: the route and its body.
#[derive(Clone, Debug, PartialEq)]
pub struct Call { pub route: &'static str, pub body: Value }

fn s(v: &Value, k: &str) -> String { v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string() }
fn n(v: &Value, k: &str) -> Option<f64> { v.get(k).and_then(|x| x.as_f64()) }
fn t(v: &Value, k: &str) -> Option<u64> { v.get(k).and_then(|x| x.as_f64()).filter(|x| *x > 0.0).map(|x| x as u64) }
fn yes(v: &Value, k: &str) -> bool { v.get(k).is_some_and(|x| x.as_bool() == Some(true) || x.is_object()) }

/// How long ago a time in milliseconds was, in words. `now` is passed in, so tests never read the clock.
pub fn ago(at: Option<u64>, now: u64) -> String {
    let Some(at) = at else { return String::new() };
    let secs = now.saturating_sub(at) / 1000;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => { let d = secs / 86_400; if d == 1 { "yesterday".into() } else { format!("{d} days ago") } }
    }
}

/// Bytes in words: "512 KB", "1.4 GB".
pub fn size(bytes: f64) -> String {
    const K: f64 = 1024.0;
    if bytes >= K * K * K { format!("{:.1} GB", bytes / (K * K * K)) }
    else if bytes >= K * K { format!("{:.0} MB", bytes / (K * K)) }
    else if bytes >= K { format!("{:.0} KB", bytes / K) }
    else { format!("{:.0} bytes", bytes) }
}

/// Seconds left in words: "40 s", "12 min", "1 h 5 min".
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s < 60 { format!("{s} s") } else if s < 3600 { format!("{} min", s.div_ceil(60)) } else { format!("{} h {} min", s / 3600, (s % 3600) / 60) }
}

// ---------- Tasks ----------

/// One task from the queue.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub id: String,
    pub text: String,
    pub kind: String,
    /// The queue's own state: waiting, working, paused, done, failed, cancelled, interrupted.
    pub state: String,
    /// What the brain calls it for people: queued, in progress, needs you, delegated, rented, completed...
    pub status: String,
    pub error: String,
    pub at: Option<u64>,
    pub started_at: Option<u64>,
    pub done_at: Option<u64>,
    pub paused_at: Option<u64>,
    /// "working" when Pause stopped it mid-job (Resume carries on), else it goes back in line.
    pub paused_from: String,
    /// The download this task waits for.
    pub waits_for: String,
    /// Waiting while a game runs: the brain's short tag and its longer hint.
    pub gaming: Option<(String, String)>,
    /// Handed to another copy or computer: (name, what it is, sent whole).
    pub delegated: Option<(String, String, bool)>,
    /// The hand-offs of this task, in words.
    pub steps: Vec<String>,
    pub pick_up: bool,
    pub housekeeping: bool,
    pub pictures: usize,
    pub session: String,
}

impl Task {
    pub fn from(v: &Value) -> Task {
        let delegated = v.get("delegatedTo").filter(|d| d.is_object()).map(|d| (s(d, "copy"), s(d, "label"), d.get("sent").and_then(|x| x.as_bool()).unwrap_or(false)));
        let gaming = v.get("gaming").filter(|g| g.is_object()).map(|g| (s(g, "tag"), s(g, "hint")));
        let steps = v.get("steps").and_then(|x| x.as_array()).map(|a| a.iter().map(|x| {
            let who = if s(x, "label").is_empty() { s(x, "copy") } else { format!("{} ({})", s(x, "copy"), s(x, "label")) };
            format!("Handed to {}: {}", who, s(x, "state"))
        }).collect()).unwrap_or_default();
        let state = s(v, "state");
        let status = v.get("status").and_then(|x| x.as_str()).map(str::to_string).unwrap_or_else(|| state.clone());
        Task {
            id: v.get("id").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default(),
            text: s(v, "text"), kind: s(v, "kind"), state, status, error: s(v, "error"),
            at: t(v, "at"), started_at: t(v, "startedAt"), done_at: t(v, "doneAt"), paused_at: t(v, "pausedAt"),
            paused_from: s(v, "pausedFrom"), waits_for: s(v, "waitsFor"), gaming, delegated, steps,
            pick_up: yes(v, "pickUp"), housekeeping: yes(v, "housekeeping"),
            pictures: v.get("pics").and_then(|x| x.as_u64()).unwrap_or(0) as usize,
            session: s(v, "sessionId"),
        }
    }

    pub fn is_open(&self) -> bool { matches!(self.state.as_str(), "waiting" | "working" | "paused") }

    /// The line icon for its kind.
    pub fn icon(&self) -> &'static str {
        match self.kind.as_str() {
            "picture" => "image", "video" => "video", "research" => "research", "code" => "code",
            "data" => "chart", "housekeeping" => "broom", _ => "talk",
        }
    }

    /// The status badge: colour and word.
    pub fn badge(&self) -> (Status, String) {
        if let Some((tag, _)) = &self.gaming { return (Status::Off, if tag.is_empty() { "Waiting for the game to close".into() } else { tag.clone() }); }
        if !self.waits_for.is_empty() { return (Status::Off, "Waiting for a download".into()); }
        match self.status.as_str() {
            "needs you" => (Status::Warn, "Needs you".into()),
            "queued" => (Status::Off, "Queued".into()),
            "in progress" => (Status::Busy, "In progress".into()),
            "delegated" => match &self.delegated {
                Some((copy, _, true)) => (Status::Busy, format!("Sent to {copy}")),
                Some((copy, _, false)) => (Status::Busy, format!("Delegated to {copy}")),
                None => (Status::Busy, "Delegated".into()),
            },
            "rented" => (Status::Busy, "On a rented GPU".into()),
            "completed" => (Status::Ok, "Completed".into()),
            "failed" => (Status::Bad, "Failed".into()),
            "cancelled" => (Status::Off, "Stopped".into()),
            "interrupted" => (Status::Warn, "Interrupted".into()),
            "paused" => (Status::Off, "Paused".into()),
            other => (Status::Off, cap(other)),
        }
    }

    /// The line under the task's words.
    pub fn detail(&self, now: u64) -> String {
        match self.status.as_str() {
            "delegated" if self.delegated.is_some() => {
                let (copy, label, _) = self.delegated.as_ref().unwrap();
                if label.is_empty() { format!("{copy} is working on it.") } else { format!("{copy} ({label}) is working on it.") }
            }
            "completed" => match &self.delegated {
                Some((copy, _, true)) => format!("Completed {} by {copy}.", ago(self.done_at, now)),
                _ => format!("Completed {}.", ago(self.done_at, now)),
            },
            _ if self.gaming.is_some() => self.gaming.as_ref().map(|g| g.1.clone()).unwrap_or_default(),
            _ if !self.waits_for.is_empty() => format!("Starts by itself when {} finishes downloading.", self.waits_for),
            "queued" if self.pick_up => "Continues from where it stopped when the app closed.".into(),
            "queued" => format!("Added {}.", ago(self.at, now)),
            "in progress" => format!("Started {}.", ago(self.started_at.or(self.at), now)),
            "rented" => format!("Started {} on a rented GPU.", ago(self.started_at.or(self.at), now)),
            "needs you" => "Waiting for your approval in Chat.".into(),
            "paused" => format!("Paused {}. {}", ago(self.paused_at.or(self.at), now),
                if self.paused_from == "working" { "Resume continues from where it stopped." } else { "Resume puts it back in the queue." }),
            _ if !self.error.is_empty() => self.error.clone(),
            _ => format!("{} {}", self.badge().1, ago(self.done_at.or(self.at), now)).trim_end().to_string() + ".",
        }
    }

    /// The buttons this task gets, in order.
    pub fn actions(&self) -> Vec<TaskAct> {
        let mut v = Vec::new();
        let st = self.status.as_str();
        if self.state == "waiting" { v.push(TaskAct::Up); v.push(TaskAct::Down); }
        if st == "needs you" { v.push(TaskAct::OpenChat); }
        if !self.housekeeping {
            if st == "interrupted" { v.push(TaskAct::Retry); }
            if st == "failed" || st == "cancelled" { v.push(TaskAct::Retry); }
            if matches!(st, "queued" | "in progress" | "needs you") && self.waits_for.is_empty() { v.push(TaskAct::Pause); }
            if st == "paused" { v.push(TaskAct::Resume); }
        }
        if matches!(st, "in progress" | "delegated" | "needs you") { v.push(TaskAct::Stop); }
        v.push(TaskAct::Remove);
        v
    }
}

fn cap(w: &str) -> String { let mut c = w.chars(); match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() } }

/// A button on a task.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TaskAct { Up, Down, OpenChat, Retry, Pause, Resume, Stop, Remove }

impl TaskAct {
    pub fn label(self, t: &Task) -> &'static str {
        match self {
            TaskAct::Up => "Move up", TaskAct::Down => "Move down", TaskAct::OpenChat => "Open Chat",
            TaskAct::Retry => if t.status == "interrupted" { "Continue" } else { "Try again" },
            TaskAct::Pause => "Pause", TaskAct::Resume => "Resume", TaskAct::Stop => "Stop", TaskAct::Remove => "Remove",
        }
    }
    pub fn tip(self) -> &'static str {
        match self {
            TaskAct::Up => "Run this task sooner.", TaskAct::Down => "Run this task later.",
            TaskAct::OpenChat => "The approval waits in the chat this task came from.",
            TaskAct::Retry => "Interrupted tasks continue where they stopped; failed or stopped ones start over.",
            TaskAct::Pause => "Keep the task, but hold it for now.", TaskAct::Resume => "Continue the task.",
            TaskAct::Stop => "Stop the task. It stays in the list.", TaskAct::Remove => "Take the task off the list. A running task stops first.",
        }
    }
}

/// Which tasks the list shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter { Open, Completed, Problems, All }

impl Filter {
    pub const ALL: [Filter; 4] = [Filter::Open, Filter::Completed, Filter::Problems, Filter::All];
    pub fn word(self) -> &'static str {
        match self { Filter::Open => "Open", Filter::Completed => "Completed", Filter::Problems => "Stopped or failed", Filter::All => "All" }
    }
    pub fn keeps(self, t: &Task) -> bool {
        match self {
            Filter::Open => t.is_open(),
            Filter::Completed => t.state == "done",
            Filter::Problems => !t.is_open() && t.state != "done",
            Filter::All => true,
        }
    }
    /// What an empty list says.
    pub fn empty(self, total: usize) -> &'static str {
        match self {
            Filter::Completed => "No completed tasks. Completed tasks stay here until you clear them.",
            Filter::Problems => "No stopped or failed tasks.",
            Filter::Open if total > 0 => "No open tasks. Everything you asked for is completed or stopped.",
            _ => "No tasks yet. Every message you send in Chat becomes a task, and tasks run in order from the top. While one runs you can keep chatting; new ones wait here.",
        }
    }
}

/// The tasks a filter shows: open ones in run order, finished ones newest first.
pub fn shown(tasks: &[Task], f: Filter) -> Vec<&Task> {
    let mut v: Vec<&Task> = tasks.iter().filter(|t| f.keeps(t)).collect();
    if matches!(f, Filter::Completed | Filter::Problems) { v.reverse(); }
    v
}

pub fn count(tasks: &[Task], f: Filter) -> usize { tasks.iter().filter(|t| f.keeps(t)).count() }

/// Whether Clear completed has anything to clear (completed or stopped tasks).
pub fn can_clear(tasks: &[Task]) -> bool { tasks.iter().any(|t| t.state == "done" || t.state == "cancelled") }

/// The id to move in front of among the movable ids, as Bob's ▲ ▼ do: None when it can't move that way,
/// Some(None) for the end of the line.
pub fn neighbour(ids: &[&str], id: &str, up: bool) -> Option<Option<String>> {
    let i = ids.iter().position(|x| *x == id)?;
    if up { return if i == 0 { None } else { Some(Some(ids[i - 1].to_string())) }; }
    if i + 1 >= ids.len() { return None; }
    Some(ids.get(i + 2).map(|x| x.to_string()))
}

/// The brain call for a task's button (None for Open Chat, or a move that can't go further).
pub fn task_call(tasks: &[Task], id: &str, act: TaskAct) -> Option<Call> {
    let body = json!({ "id": id });
    match act {
        TaskAct::Up | TaskAct::Down => {
            let ids: Vec<&str> = tasks.iter().filter(|t| t.state == "waiting").map(|t| t.id.as_str()).collect();
            let before = neighbour(&ids, id, act == TaskAct::Up)?;
            Some(Call { route: "/api/queue/move", body: json!({ "id": id, "before": before }) })
        }
        TaskAct::OpenChat => None,
        TaskAct::Retry => Some(Call { route: "/api/queue/retry", body }),
        TaskAct::Pause => Some(Call { route: "/api/queue/pause", body }),
        TaskAct::Resume => Some(Call { route: "/api/queue/resume", body }),
        TaskAct::Stop => Some(Call { route: "/api/queue/cancel", body }),
        TaskAct::Remove => Some(Call { route: "/api/queue/remove", body }),
    }
}

pub fn read_tasks(v: &Value) -> Vec<Task> {
    let list = v.get("jobs").unwrap_or(v);
    list.as_array().map(|a| a.iter().map(Task::from).collect()).unwrap_or_default()
}

// ---------- Downloads ----------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Download {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// queued, downloading, paused, failed, done, cancelled.
    pub state: String,
    pub done: f64,
    pub total: f64,
    pub rate: f64,
    pub eta: Option<f64>,
    pub retry_at: Option<u64>,
    pub done_at: Option<u64>,
    pub error: String,
    pub note: String,
    pub via_ollama: bool,
}

impl Download {
    pub fn from(v: &Value) -> Download {
        Download {
            id: v.get("id").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default(),
            name: s(v, "name"), kind: s(v, "kind"), state: s(v, "state"),
            done: n(v, "done").unwrap_or(0.0), total: n(v, "total").unwrap_or(0.0), rate: n(v, "rate").unwrap_or(0.0),
            eta: n(v, "eta"), retry_at: t(v, "retryAt"), done_at: t(v, "doneAt"),
            error: s(v, "error"), note: s(v, "note"), via_ollama: yes(v, "viaOllama"),
        }
    }

    /// A progress tick from the `download` event.
    pub fn tick(&mut self, ev: &Value) {
        if let Some(d) = n(ev, "done") { self.done = d; }
        if let Some(t) = n(ev, "total").filter(|t| *t > 0.0) { self.total = t; }
        if let Some(r) = n(ev, "rate") { self.rate = r; }
        self.eta = n(ev, "eta");
    }

    pub fn retrying(&self, now: u64) -> bool { self.state == "queued" && self.retry_at.is_some_and(|r| r > now) }
    pub fn finished(&self) -> bool { matches!(self.state.as_str(), "done" | "cancelled") }
    pub fn movable(&self) -> bool { matches!(self.state.as_str(), "queued" | "paused" | "failed" | "downloading") }

    /// Share done, 0 to 1 (None when the size isn't known yet).
    pub fn share(&self) -> Option<f32> { (self.total > 0.0).then(|| (self.done / self.total).clamp(0.0, 1.0) as f32) }

    pub fn badge(&self, now: u64) -> (Status, &'static str) {
        if self.retrying(now) { return (Status::Warn, "Retrying"); }
        match self.state.as_str() {
            "queued" => (Status::Off, "Waiting"), "downloading" => (Status::Busy, "Downloading"), "paused" => (Status::Off, "Paused"),
            "failed" => (Status::Bad, "Failed"), "done" => (Status::Ok, "Done"), "cancelled" => (Status::Off, "Cancelled"),
            _ => (Status::Off, "Waiting"),
        }
    }

    /// The facts line: size, speed, time left, when it finished, and any problem.
    pub fn detail(&self, now: u64) -> String {
        let live = self.state == "downloading";
        let mut f: Vec<String> = Vec::new();
        if self.total > 0.0 {
            let pct = ((self.done / self.total) * 100.0).round().min(100.0);
            f.push(if self.state == "done" { size(self.total) } else { format!("{} of {} ({}%)", size(self.done), size(self.total), pct) });
        } else if self.done > 0.0 { f.push(size(self.done)); }
        if live && self.rate > 0.0 { f.push(format!("{}/s", size(self.rate))); }
        if live { if let Some(e) = self.eta { f.push(format!("about {} left", clock(e))); } }
        if let Some(r) = self.retry_at.filter(|_| self.retrying(now)) { f.push(format!("trying again in {} s", (r.saturating_sub(now) / 1000).max(1))); }
        if self.state == "done" && self.done_at.is_some() { f.push(format!("finished {}", ago(self.done_at, now))); }
        if self.state != "done" { if !self.error.is_empty() { f.push(self.error.clone()); } if !self.note.is_empty() { f.push(self.note.clone()); } }
        f.join(" · ")
    }

    pub fn actions(&self, now: u64) -> Vec<DlAct> {
        let mut v = Vec::new();
        if self.movable() { v.push(DlAct::Up); v.push(DlAct::Down); }
        if self.state == "downloading" || (self.state == "queued" && !self.retrying(now)) { v.push(DlAct::Pause); }
        if self.state == "paused" || self.state == "failed" { v.push(DlAct::Resume); }
        if matches!(self.state.as_str(), "queued" | "downloading" | "paused" | "failed") { v.push(DlAct::Cancel); }
        if matches!(self.state.as_str(), "done" | "cancelled" | "failed") { v.push(DlAct::Remove); }
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DlAct { Up, Down, Pause, Resume, Cancel, Remove }

impl DlAct {
    pub fn label(self, d: &Download) -> &'static str {
        match self {
            DlAct::Up => "Move up", DlAct::Down => "Move down", DlAct::Pause => "Pause",
            DlAct::Resume => if d.state == "failed" { "Try again" } else { "Resume" },
            DlAct::Cancel => "Cancel", DlAct::Remove => "Remove",
        }
    }
    pub fn tip(self, d: &Download) -> &'static str {
        match self {
            DlAct::Up => "Download this one sooner.", DlAct::Down => "Download this one later.",
            DlAct::Pause => if d.kind == "engine" { "An engine download starts over when resumed." } else if d.via_ollama { "Ollama keeps what it has and continues." } else { "Keeps what has downloaded." },
            DlAct::Resume => "Continue the download.",
            DlAct::Cancel => "Stop and delete the partly downloaded file.",
            DlAct::Remove => "Take it off the list.",
        }
    }
}

pub fn read_downloads(v: &Value) -> Vec<Download> {
    let list = v.get("items").unwrap_or(v);
    list.as_array().map(|a| a.iter().map(Download::from).collect()).unwrap_or_default()
}

pub fn download_call(list: &[Download], id: &str, act: DlAct) -> Option<Call> {
    let body = json!({ "id": id });
    match act {
        DlAct::Up | DlAct::Down => {
            let ids: Vec<&str> = list.iter().filter(|d| d.movable()).map(|d| d.id.as_str()).collect();
            let before = neighbour(&ids, id, act == DlAct::Up)?;
            Some(Call { route: "/api/models/move", body: json!({ "id": id, "before": before }) })
        }
        DlAct::Pause => Some(Call { route: "/api/models/pause", body }),
        DlAct::Resume => Some(Call { route: "/api/models/resume", body }),
        DlAct::Cancel => Some(Call { route: "/api/models/cancel", body }),
        DlAct::Remove => Some(Call { route: "/api/models/remove", body }),
    }
}

// ---------- Now ----------

/// The model's state from a `status` event, as a badge.
pub fn now_from(ev: &Value) -> Option<(Status, String)> {
    let state = ev.get("state").and_then(|x| x.as_str()).unwrap_or("");
    let label = ["label", "model"].iter().find_map(|k| ev.get(*k).and_then(|x| x.as_str()).filter(|x| !x.is_empty())).unwrap_or("");
    let with = |w: &str| if label.is_empty() { w.to_string() } else { format!("{w} · {label}") };
    Some(match state {
        "" => return None,
        "idle" | "ready" => (Status::Ok, with("Ready")),
        "waking" | "loading" => (Status::Busy, with("Loading model")),
        "thinking" | "busy" => (Status::Busy, with("Working")),
        "off" | "stopped" => (Status::Off, "Model not loaded".into()),
        "error" => (Status::Bad, with("Problem")),
        other => (Status::Busy, with(&cap(other))),
    })
}
