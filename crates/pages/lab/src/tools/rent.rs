//! Rented jobs (Bob's "Rent a card for one job"; crates/brain/src/lab_rent.rs): one RunPod GPU for one job, checked first,
//! watched, and deleted at the end. Smaller files of a big model, experts cut out of one, or a chat with a model this
//! computer can't hold. GET /api/lab/rent; POST /api/lab/rent/{check,start,stop,forget,pick,use,chat,mark}. The switch
//! is the Forge's (/api/lab/forge/allow).
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, heading, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

const KINDS: [(&str, &str); 3] = [("quants", "Smaller files"), ("cut", "Cut experts"), ("chat", "Chat")];

/// A chat with one rented GPU, kept while the page is open.
#[derive(Default, Clone)]
pub struct Talk {
    pub messages: Vec<Value>,
    pub input: String,
    pub think: bool,
    /// The words so far of the answer being written.
    pub writing: String,
    pub busy: bool,
    pub tps: f64,
    /// Which answers were marked, by their place in `messages`.
    pub marked: HashMap<usize, String>,
    pub msg: String,
}

pub struct Rent {
    /// The brain's `/api/lab/rent` view.
    pub view: Value,
    pub msg: String,
    pub kind: String,
    pub repo: String,
    pub file: String,
    /// The picked file's size, for which GPUs hold it (0: not known).
    pub bytes: f64,
    pub name: String,
    pub upload: String,
    pub levels: Vec<String>,
    pub gpu: String,
    /// Also ask for the other GPUs that would do when the picked one has none free.
    pub others: bool,
    pub cap: i64,
    pub imatrix: bool,
    pub keep_full: bool,
    pub count_on: String,
    pub keep: i64,
    pub lesson_set: String,
    pub keep_file: String,
    pub wait_min: i64,
    pub ctx: i64,
    pub idle_min: i64,
    pub guess: bool,
    /// What Check found, for the job as it is now (Null after a change).
    pub found: Value,
    pub talks: HashMap<String, Talk>,
}

impl Default for Rent {
    fn default() -> Self {
        Rent {
            view: Value::Null, msg: String::new(), kind: "quants".into(), repo: String::new(), file: String::new(), bytes: 0.0, name: String::new(), upload: String::new(), levels: vec!["Q4_K_M".into()], gpu: String::new(), others: false,
            cap: 5, imatrix: true, keep_full: false, count_on: "general".into(), keep: 64, lesson_set: String::new(), keep_file: String::new(), wait_min: 60, ctx: 32768, idle_min: 15, guess: true, found: Value::Null, talks: HashMap::new(),
        }
    }
}

/// GPU memory a chat needs, as the brain works it out (lab_rent.rs `chat_gb`).
pub fn chat_gb(bytes: f64, ctx: f64) -> f64 { bytes / 1e9 * 1.04 + ctx / 16384.0 + 1.5 }

fn size(bytes: f64) -> String { if bytes >= 1e9 { format!("{:.1} GB", bytes / 1e9) } else { format!("{:.0} MB", bytes / 1e6) } }

/// A drop-down whose items can be greyed out, each with why: (id, label, why not).
fn pick(ui: &mut Ui, id: &str, value: &mut String, items: &[(String, String, String)], empty: &str) -> bool {
    let shown = items.iter().find(|x| x.0 == *value).map_or(empty, |x| x.1.as_str()).to_string();
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(320.0).show_ui(ui, |ui| {
        for (i, l, no) in items {
            let r = ui.add_enabled(no.is_empty(), egui::Button::selectable(value == i, l)).on_disabled_hover_text(no);
            if r.clicked() && value != i { *value = i.clone(); changed = true; }
        }
    });
    changed
}

/// One line on how far a running job is.
pub fn progress_line(live: &Value) -> String {
    let mut out = vec![];
    let (got, want) = (kit::n(live, "got"), kit::n(live, "want"));
    if want > 0.0 && got < want { out.push(format!("downloaded {} of {}", size(got), size(want))); }
    if kit::n(live, "of") > 0.0 { out.push(format!("{} of {} done", kit::num_text(&live["done"]), kit::num_text(&live["of"]))); }
    if kit::n(live, "dlOf") > 0.0 { out.push(format!("{} of {} on this computer", size(kit::n(live, "dlBytes")), size(kit::n(live, "dlOf")))); }
    if kit::n(live, "tps") > 0.0 { out.push(format!("{:.1} tokens a second", kit::n(live, "tps"))); }
    if kit::n(live, "cap") > 0.0 { out.push(format!("${:.2} of ${} spent", kit::n(live, "cost"), kit::num_text(&live["cap"]))); }
    out.join(", ")
}

impl Rent {
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/rent"); }
    pub fn allow(&mut self, net: &mut Net, on: bool) { net.post("allow", "/api/lab/forge/allow", json!({ "on": on })); }

    /// Whether a GPU holds the picked chat; "" when it does, or why not.
    pub fn gpu_no(&self, g: &Value) -> String {
        if self.kind != "chat" || self.bytes <= 0.0 { return String::new(); }
        let need = chat_gb(self.bytes, self.ctx as f64);
        if kit::n(g, "gb") >= need { String::new() } else { format!("The model needs about {need:.0} GB.") }
    }
    /// Whether the picked GPU holds a model; "" when it does, or no GPU is picked.
    pub fn model_no(&self, bytes: f64) -> String {
        match kit::arr(&self.view, "gpus").iter().find(|g| kit::s(g, "id") == self.gpu) {
            Some(g) if kit::n(g, "gb") < chat_gb(bytes, self.ctx as f64) => format!("It needs about {:.0} GB, more than the picked GPU has.", chat_gb(bytes, self.ctx as f64)),
            _ => String::new(),
        }
    }
    /// The cheapest GPU that will do, when none is picked or the picked one no longer does.
    pub fn best_gpu(&mut self) {
        let gpus = kit::arr(&self.view, "gpus");
        if gpus.iter().any(|g| kit::s(g, "id") == self.gpu && self.gpu_no(g).is_empty()) { return; }
        let best = gpus.iter().filter(|g| self.gpu_no(g).is_empty()).min_by(|a, b| kit::n(a, "perHour").total_cmp(&kit::n(b, "perHour")));
        self.gpu = best.map(|g| kit::s(g, "id").to_string()).unwrap_or_default();
    }

    /// The job as the brain takes it.
    pub fn job(&self) -> Value {
        let mut gpus = vec![self.gpu.clone()];
        if self.others { gpus.extend(kit::arr(&self.view, "gpus").iter().filter(|g| kit::s(g, "id") != self.gpu && self.gpu_no(g).is_empty()).map(|g| kit::s(g, "id").to_string())); }
        gpus.retain(|g| !g.is_empty());
        let mut j = json!({ "kind": self.kind, "source": { "repo": self.repo.trim() }, "cards": gpus, "cap_usd": self.cap, "name": self.name.trim() });
        if self.kind == "chat" {
            j["source"]["file"] = json!(self.file.trim());
            (j["ctx"], j["idle_min"], j["guess"]) = (json!(self.ctx), json!(self.idle_min), json!(self.guess));
            return j;
        }
        j["upload"] = json!({ "repo": self.upload.trim() });
        (j["levels"], j["imatrix"], j["keep_full"]) = (json!(self.levels), json!(self.imatrix), json!(self.keep_full));
        if self.kind == "cut" { j["cut"] = json!({ "keep": self.keep, "count_on": self.count_on }); j["wait_min"] = json!(self.wait_min); }
        j
    }
    pub fn check(&mut self, net: &mut Net) { self.msg.clear(); net.post("check", "/api/lab/rent/check", json!({ "job": self.job() })); }
    pub fn start(&mut self, net: &mut Net) {
        self.msg.clear();
        net.post("start", "/api/lab/rent/start", json!({ "job": self.job(), "lessonSet": self.lesson_set, "keepFile": self.keep_file.trim() }));
    }
    /// Stop, Forget, a pick, or a downloaded file put to use: `more` goes beside the job's id.
    pub fn tell(&mut self, net: &mut Net, what: &str, id: &str, more: Value) {
        self.msg.clear();
        let mut body = more;
        body["id"] = json!(id);
        net.post(if what == "use" { "use" } else { "job" }, &format!("/api/lab/rent/{what}"), body);
    }
    pub fn send(&mut self, net: &mut Net, id: &str) {
        let t = self.talks.entry(id.to_string()).or_default();
        let said = t.input.trim().to_string();
        if t.busy || said.is_empty() { return; }
        t.messages.push(json!({ "role": "user", "content": said }));
        t.input.clear(); t.msg.clear(); t.writing.clear();
        t.busy = true;
        net.post(&format!("chat:{id}"), "/api/lab/rent/chat", json!({ "id": id, "messages": t.messages, "think": t.think }));
    }
    /// Marks the answer at `at`: "lesson" (good) or "test" (bad).
    pub fn mark(&mut self, net: &mut Net, id: &str, at: usize, kind: &str) {
        let Some(t) = self.talks.get(id) else { return };
        net.post(&format!("mark:{at}:{id}"), "/api/lab/rent/mark", json!({ "id": id, "kind": kind, "messages": &t.messages[..=at] }));
    }

    fn form(&mut self, ui: &mut Ui) {
        let v = self.view.clone();
        let was = (self.job(), self.lesson_set.clone(), self.keep_file.clone());
        let chat = self.kind == "chat";
        let kinds: Vec<(String, String)> = KINDS.iter().map(|k| (k.0.into(), k.1.into())).collect();
        let about = match self.kind.as_str() {
            "cut" => "Takes the least used experts out of a mixture-of-experts model, makes smaller files, then waits for you to pick where they go.",
            "chat" => "Talk with a model this computer can't hold.",
            _ => "Turns a full-size model into smaller files and puts each one on Hugging Face.",
        };
        widgets::setting_row(ui, "Job", about, |ui| if kit::pick(ui, "rent-kind", &mut self.kind, &kinds, "") { (self.repo, self.file, self.bytes) = Default::default(); });
        // The model: from the catalogue, or any name on Hugging Face.
        let list = kit::arr(&v["picks"], if chat { "files" } else { "full" });
        let items: Vec<(String, String, String)> = list.iter().map(|m| {
            let bytes = kit::n(m, "bytes");
            let id = if chat { format!("{}/{}", kit::s(m, "repo"), kit::s(m, "file")) } else { kit::s(m, "repo").to_string() };
            (id, if bytes > 0.0 { format!("{} ({})", kit::s(m, "name"), size(bytes)) } else { kit::s(m, "name").to_string() }, if chat { self.model_no(bytes) } else { String::new() })
        }).collect();
        let mut now = if chat { format!("{}/{}", self.repo, self.file) } else { self.repo.clone() };
        widgets::setting_row(ui, "Model", "Models too big for the picked GPU are greyed out.", |ui| if pick(ui, "rent-model", &mut now, &items, "Pick one") {
            if let Some(m) = list.iter().find(|m| if chat { now == format!("{}/{}", kit::s(m, "repo"), kit::s(m, "file")) } else { now == kit::s(m, "repo") }) {
                (self.repo, self.file, self.bytes) = (kit::s(m, "repo").into(), if chat { kit::s(m, "file").into() } else { String::new() }, kit::n(m, "bytes"));
                if !chat { self.name = self.repo.rsplit('/').next().unwrap_or("").into(); }
            }
        });
        widgets::setting_row(ui, "Hugging Face name", if chat { "Or type one, like Owner/Model-GGUF, and press Check to list its files." } else { "Or type a full-size model's, like Owner/Model." }, |ui| if ui.add(egui::TextEdit::singleline(&mut self.repo).desired_width(320.0)).changed() { self.file.clear(); self.bytes = 0.0; });
        let found = kit::arr(&self.found, "files");
        if chat && !found.is_empty() {
            let files: Vec<(String, String, String)> = found.iter().map(|f| (kit::s(f, "name").into(), format!("{} ({})", kit::s(f, "name"), size(kit::n(f, "bytes"))), self.model_no(kit::n(f, "bytes")))).collect();
            let sizes: HashMap<String, f64> = found.iter().map(|f| (kit::s(f, "name").into(), kit::n(f, "bytes"))).collect();
            // The first of several parts stands for all of them, so its size alone says nothing about the GPU.
            widgets::setting_row(ui, "File", "", |ui| if pick(ui, "rent-file", &mut self.file, &files, "Pick one") { self.bytes = if self.file.contains("-00001-of-") { 0.0 } else { sizes.get(&self.file).copied().unwrap_or(0.0) }; });
        }
        if !chat {
            widgets::setting_row(ui, "Name", "The files' name.", |ui| ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(60).desired_width(320.0)));
            widgets::setting_row(ui, "Put the files in", if self.kind == "cut" { "A Hugging Face name, like YourName/Model-GGUF. Leave it empty to only download them." } else { "A Hugging Face name, like YourName/Model-GGUF. It is made private if it isn't there." }, |ui| ui.add(egui::TextEdit::singleline(&mut self.upload).desired_width(320.0)));
            let levels = kit::pairs(kit::arr(&v, "levels"));
            widgets::setting_row(ui, "Sizes", "Q4_K_M is the usual choice.", |ui| kit::checks(ui, &levels, &mut self.levels));
        }
        if self.kind == "cut" {
            let on = [("general", "General texts"), ("lessons", "One of my lesson sets"), ("file", "A keep file")].map(|x| (x.0.to_string(), x.1.to_string()));
            widgets::setting_row(ui, "Count the experts with", "The experts these use least are taken out.", |ui| kit::pick(ui, "rent-count", &mut self.count_on, &on, ""));
            match self.count_on.as_str() {
                "lessons" => { let sets = kit::pairs(kit::arr(&v, "sets")); widgets::setting_row(ui, "Lesson set", "It is sent to the rented GPU.", |ui| kit::pick(ui, "rent-set", &mut self.lesson_set, &sets, "Pick one")); }
                "file" => { widgets::setting_row(ui, "Keep file", "The path of a file from an earlier cut.", |ui| ui.add(egui::TextEdit::singleline(&mut self.keep_file).desired_width(320.0))); }
                _ => {}
            }
            if self.count_on != "file" { widgets::setting_row(ui, "Experts to keep", "In each layer.", |ui| ui.add(egui::DragValue::new(&mut self.keep).range(1..=4096))); }
        }
        self.best_gpu();
        let gpus: Vec<(String, String, String)> = kit::arr(&v, "gpus").iter().map(|g| (kit::s(g, "id").into(), format!("{}, about ${:.2} an hour", kit::s(g, "name"), kit::n(g, "perHour")), self.gpu_no(g))).collect();
        widgets::setting_row(ui, "GPU", "Check reads the price as it is now.", |ui| pick(ui, "rent-gpu", &mut self.gpu, &gpus, "No GPU here holds it"));
        widgets::setting_row(ui, "Most to spend", "The GPU is deleted when this is reached.", |ui| ui.horizontal(|ui| for c in kit::arr(&v, "spend").iter().filter_map(Value::as_i64) {
            if ui.selectable_label(self.cap == c, format!("${c}")).clicked() { self.cap = c; }
        }));
        kit::fold(ui, "rent-more", "Details", |ui| {
            widgets::setting_row(ui, "Try the other GPUs", "When the picked one has none free. The estimate then uses the dearest.", |ui| widgets::switch(ui, &mut self.others));
            if chat {
                let mut ctx = self.ctx.to_string();
                let all: Vec<(String, String)> = [4096, 8192, 16384, 32768, 65536, 131072, 262144].iter().map(|c: &i64| (c.to_string(), format!("{}K tokens", c / 1024))).collect();
                widgets::setting_row(ui, "Context", "", |ui| if kit::pick(ui, "rent-ctx", &mut ctx, &all, "") { self.ctx = ctx.parse().unwrap_or(32768); });
                widgets::setting_row(ui, "End after no message for", "", |ui| ui.add(egui::DragValue::new(&mut self.idle_min).range(5..=120).suffix(" minutes")));
                widgets::setting_row(ui, "Draft ahead", "Guesses words that repeat and has the model check them. The answers stay the same.", |ui| widgets::switch(ui, &mut self.guess));
            } else {
                widgets::setting_row(ui, "Importance matrix", "Measures which weights matter first, so small files lose less.", |ui| widgets::switch(ui, &mut self.imatrix));
                widgets::setting_row(ui, "Also keep the full-size GGUF", "", |ui| widgets::switch(ui, &mut self.keep_full));
                if self.kind == "cut" { widgets::setting_row(ui, "Wait for my pick for", "The GPU costs money while it waits.", |ui| ui.add(egui::DragValue::new(&mut self.wait_min).range(10..=240).suffix(" minutes"))); }
            }
        });
        // A change makes the last check out of date; the list of files stays for the same model.
        if was != (self.job(), self.lesson_set.clone(), self.keep_file.clone()) {
            let same = was.0.pointer("/source/repo") == self.job().pointer("/source/repo");
            self.found = if chat && same && !found_files(&self.found).is_empty() { json!({ "files": found_files(&self.found) }) } else { Value::Null };
        }
    }

    fn chat(&mut self, ui: &mut Ui, net: &mut Net, id: &str, ready: bool) {
        let t = self.talks.entry(id.to_string()).or_default().clone();
        let mut mark = None;
        for (i, m) in t.messages.iter().enumerate() {
            let you = kit::s(m, "role") == "user";
            kit::muted(ui, if you { "You" } else { "The model" });
            ui.label(kit::s(m, "content"));
            if you { continue; }
            ui.horizontal(|ui| match t.marked.get(&i).map(String::as_str) {
                Some("lesson") => kit::muted(ui, "Saved as a lesson."),
                Some(_) => kit::muted(ui, "Saved as a test."),
                None => {
                    if button(ui, Kind::Ghost, None, "Good answer").on_hover_text("Saves it as a lesson.").clicked() { mark = Some((i, "lesson")); }
                    if button(ui, Kind::Ghost, None, "Bad answer").on_hover_text("Saves it as a test, never as a lesson.").clicked() { mark = Some((i, "test")); }
                }
            });
        }
        if t.busy { kit::muted(ui, "The model"); ui.label(if t.writing.is_empty() { "Writing..." } else { &t.writing }); }
        if t.tps > 0.0 { kit::muted(ui, &format!("{:.1} tokens a second.", t.tps)); }
        kit::error(ui, &t.msg);
        if let Some((i, k)) = mark { self.mark(net, id, i, k); }
        if !ready { return; }
        let mut go = false;
        let t = self.talks.get_mut(id).expect("made above");
        ui.add(egui::TextEdit::multiline(&mut t.input).id_salt(("rent-say", id)).desired_rows(2).desired_width(f32::INFINITY).hint_text("Message"));
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!t.input.trim().is_empty(), |ui| go = kit::act(ui, Kind::Primary, "Send", t.busy));
            ui.checkbox(&mut t.think, "Think first");
        });
        if go { self.send(net, id); }
    }

    fn one(&mut self, ui: &mut Ui, net: &mut Net, j: &Value) {
        let (id, live, running, lost) = (kit::s(j, "id").to_string(), j["live"].clone(), kit::b(j, "running"), kit::b(j, "lost"));
        let kind = kit::s(&j["job"], "kind").to_string();
        let busy = net.busy("job");
        kit::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(kit::s(&j["job"], "name"), BODY));
                kit::muted(ui, KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.1));
                kit::state_badge(ui, if running { "running" } else { match kit::s(&live, "state") { "refused" => "failed", s => s } });
            });
            ui.label(kit::s(&live, "step"));
            let line = progress_line(&live);
            if !line.is_empty() { kit::muted(ui, &line); }
            for p in kit::strs(&live, "problems") { kit::error(ui, &p); }
            if lost { kit::error(ui, "Its GPU may still be running and costing money. Press Stop to delete it."); }
            if running && kit::s(&live, "phase") == "waiting" && kit::s(&live, "picked").is_empty() {
                let gb: f64 = kit::arr(&live, "ready").iter().map(|f| kit::n(f, "bytes")).sum();
                ui.label(format!("The files are ready ({}). Pick where they go; the GPU keeps costing until then.", size(gb)));
                ui.horizontal(|ui| {
                    if kit::act(ui, Kind::Primary, "Download", busy) { self.tell(net, "pick", &id, json!({ "pick": "download" })); }
                    if kit::b(&live, "canUpload") {
                        if kit::act(ui, Kind::Secondary, "Upload", busy) { self.tell(net, "pick", &id, json!({ "pick": "upload" })); }
                        if kit::act(ui, Kind::Secondary, "Both", busy) { self.tell(net, "pick", &id, json!({ "pick": "both" })); }
                    }
                });
            }
            for f in kit::arr(&live, "downloaded") {
                ui.horizontal_wrapped(|ui| {
                    kit::muted(ui, &format!("{} ({})", kit::s(f, "name"), size(kit::n(f, "bytes"))));
                    if kit::act(ui, Kind::Secondary, "Use in Lightsmith", net.busy("use")) { self.tell(net, "use", &id, json!({ "file": kit::s(f, "name") })); }
                });
            }
            if kind == "chat" && (kit::b(&live, "chatReady") || self.talks.contains_key(&id)) { self.chat(ui, net, &id, running && kit::b(&live, "chatReady")); }
            let log = kit::strs(j, "log");
            if !log.is_empty() { kit::fold(ui, &format!("rent-log-{id}"), "Log", |ui| kit::mono(ui, &log.join("\n"))); }
            if running || lost {
                if kit::act(ui, Kind::Secondary, "Stop", busy) { self.tell(net, "stop", &id, json!({})); }
            } else if kit::act(ui, Kind::Ghost, "Forget", busy) {
                self.tell(net, "forget", &id, json!({}));
            }
        });
    }
}

fn found_files(v: &Value) -> Vec<Value> { kit::arr(v, "files").to_vec() }

impl Tool for Rent {
    fn id(&self) -> &'static str { "rent" }
    fn title(&self) -> &'static str { "Rented jobs" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "globe" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if let Some(id) = tag.strip_prefix("chat:") {
            let t = self.talks.entry(id.to_string()).or_default();
            t.busy = false;
            t.writing.clear();
            match kit::settle(r) {
                Ok(v) => { t.tps = kit::n(&v, "tps"); t.messages.push(json!({ "role": "assistant", "content": kit::s(&v, "text") })); }
                // The question goes back in the box, so it can be sent again.
                Err(e) => { t.msg = e; if let Some(m) = t.messages.pop() { if t.input.is_empty() { t.input = kit::s(&m, "content").to_string(); } } }
            }
            return;
        }
        if let Some((at, id)) = tag.strip_prefix("mark:").and_then(|x| x.split_once(':')) {
            let t = self.talks.entry(id.to_string()).or_default();
            match kit::settle(r) { Ok(v) => { t.marked.insert(at.parse().unwrap_or(0), kit::s(&v, "saved").to_string()); } Err(e) => t.msg = e }
            return;
        }
        // Check answers `ok: false` with every problem, so it isn't an error here.
        if tag == "check" {
            self.found = r.unwrap_or_else(|e| json!({ "ok": false, "problems": [e] }));
            return;
        }
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => { self.view = v; self.best_gpu(); }
            ("allow", Ok(v)) => self.view["allowed"] = v["allowed"].clone(),
            ("start", Ok(_)) => { self.found = Value::Null; self.reload(net); }
            ("use", Ok(_)) => { net.status("The model is in Lightsmith now."); net.reload_lab = true; }
            ("job", Ok(_)) => self.reload(net),
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        match kit::s(ev, "type") {
            "lab-rent" if !net.busy("view") => self.reload(net),
            "rent-text" => if let Some(t) = self.talks.get_mut(kit::s(ev, "id")).filter(|t| t.busy) { t.writing = kit::s(ev, "text").to_string(); },
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::muted(ui, "Rents one RunPod GPU for one job, watches it, and deletes it at the end, at your limit, or when you press Stop. $10 always stays free on your RunPod account.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your jobs..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let mut on = kit::b(&self.view, "allowed");
        widgets::setting_row(ui, "Allow the Lab to rent GPUs", "Spends your money on RunPod. Off until you turn it on.", |ui| if widgets::switch(ui, &mut on).changed() { self.allow(net, on); });
        if !kit::b(&self.view, "hasRunpod") { kit::error(ui, "There is no RunPod key on this computer. Add one in Settings, Rented GPUs."); }
        if !kit::b(&self.view, "hasHf") { kit::muted(ui, "There is no Hugging Face key on this computer. Making files needs one that can write; a chat only needs one for gated models."); }
        self.form(ui);
        kit::muted(ui, "Your Hugging Face key is sent to the rented GPU, which downloads and uploads with it. Your RunPod key stays on this computer.");
        if self.found["ok"].is_boolean() {
            let f = self.found.clone();
            kit::card(ui, |ui| {
                kit::state_badge(ui, if kit::b(&f, "ok") { "ready" } else { "refused" });
                for s in kit::arr(&f, "steps").iter().filter(|s| kit::b(s, "ok")) { ui.label(kit::s(s, "what")); }
                kit::problems_notes(ui, &f);
            });
        }
        let going = kit::arr(&self.view, "jobs").iter().any(|j| kit::b(j, "running"));
        let ready = kit::b(&self.found, "ok") && kit::b(&self.view, "allowed") && !going;
        let busy = net.busy("check") || net.busy("start");
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Secondary, "Check", busy) { self.check(net); }
            ui.add_enabled_ui(ready, |ui| if kit::act(ui, Kind::Primary, &format!("Rent and run, up to ${}", self.cap), busy) { self.start(net); });
        });
        if net.busy("check") { kit::muted(ui, "Checking the model, your keys, the price and your balance..."); }
        kit::error(ui, &self.msg);
        let jobs = kit::arr(&self.view, "jobs").to_vec();
        if !jobs.is_empty() { heading(ui, "Jobs"); }
        for j in &jobs { self.one(ui, net, j); }
    }
}
