// The Mesh status panel (Settings, Mesh): how each paired device answered, who is using a graphics card, the links
// between the devices, the Wi-Fi band and the link log. Drawn from the brain's answers like the panels in panels.rs:
// it queues `Request`s in `out` and gets each answer back through `answer`.
use crate::panels::{dialog, get, muted, post, refused, say, st, Request};
use crate::tokens::*;
use crate::widgets::*;
use egui::{RichText, ScrollArea, Ui};
use serde_json::{json, Value};

/// What a paired device's last answer says about it: its status and a word.
pub fn state(l: &Value) -> (Status, String) {
    match l["ok"].as_bool() {
        Some(true) => (Status::Ok, "Ready".into()),
        None => (Status::Off, "Not checked".into()),
        Some(false) => {
            let why = st(l, "why");
            let (s, w) = match why.as_str() {
                "busy" => (Status::Busy, "Busy"),
                "gaming" => (Status::Off, "Gaming"),
                // It answers, but doesn't serve prompts: it may still take tasks or share its card.
                "off" => (Status::Off, "Not serving prompts"),
                "no brain" => (Status::Warn, "No model"),
                "not reachable" => (Status::Bad, "Not reachable"),
                "passcode not accepted" => (Status::Bad, "Passcode refused"),
                "door closed" => (Status::Warn, "Mesh access off"),
                "too slow" => (Status::Warn, "Too slow last time"),
                "too long" => (Status::Warn, "Chat too long for it"),
                "" => (Status::Warn, "No answer"),
                other => return (Status::Warn, other.to_string()),
            };
            (s, w.into())
        }
    }
}

/// The kinds of task a device takes, in words.
fn kinds(l: &Value) -> Vec<&'static str> {
    l["jobs"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|k| Some(match k { "pictures" => "images", "video" => "video", "music" => "music", "sfx" => "sounds", "model3d" => "3D models", "web" => "web research", "think" => "longer reasoning", "room" => "group chats", _ => return None })).collect()
}

/// The lines under a device's name: its model and how far away it is, what tasks it takes, whether it shares its GPU.
pub fn details(l: &Value) -> Vec<String> {
    let mut out = vec![];
    let (ctx, speed, ms) = (l["ctx"].as_f64().unwrap_or(0.0), l["speed"].as_f64().unwrap_or(0.0), l["ms"].as_f64().unwrap_or(0.0));
    let mut first = vec![];
    if !st(l, "brain").is_empty() { first.push(st(l, "brain")); }
    if ctx > 0.0 { first.push(format!("{:.0}K context", ctx / 1024.0)); }
    if speed > 0.0 { first.push(format!("about {speed:.0} tokens/s")); }
    if l["ok"] == json!(true) && ms > 0.0 { first.push(format!("{ms:.0} ms away ({})", if ms <= 8.0 { "close" } else if ms <= 40.0 { "typical for Wi-Fi" } else { "far" })); }
    if !first.is_empty() { out.push(first.join(", ")); }
    let k = kinds(l);
    if !k.is_empty() {
        let busy = match st(l, "jobsBusy").as_str() { "" => String::new(), "gaming" => " Not now: gaming.".into(), _ => " Not now: busy.".into() };
        out.push(format!("Accepts tasks: {}.{busy}", k.join(", ")));
    }
    if l["lendCard"] == json!(true) { out.push(if l["scut"] == json!(true) { "Shares its GPU, over the low-latency link." } else { "Shares its GPU." }.into()); }
    out
}

/// This computer's GPU helping run another device's model (GET /api/lend/powers, or the `lend-powers` and `card-lent`
/// events): who for, and what that model may do there. Empty while the GPU isn't shared.
pub fn lent_line(v: &Value) -> String {
    let to = st(v, "to");
    if to.is_empty() { return String::new(); }
    let p = &v["powers"];
    let on: Vec<&str> = [("hands", "Hands"), ("autonomy", "Autonomy"), ("screen", "Screen use")].iter().filter(|(k, _)| p[*k] == json!(true)).map(|(_, w)| *w).collect();
    let mut s = format!("This GPU is helping run a model for {to}.");
    if let Some((last, rest)) = on.split_last() {
        let list = if rest.is_empty() { last.to_string() } else { format!("{} and {last}", rest.join(", ")) };
        s += &format!(" That model has {list} on there{}.", if p["autonomy"] == json!(true) { ", so it acts without asking first" } else { "" });
    }
    s
}

#[derive(Default)]
pub struct MeshStatus {
    /// GET /api/share-brains: lenders (one row a device), mode, wifiWas and every switch.
    pub view: Value,
    /// GET /api/lend/powers: to, powers.
    pub lent: Value,
    /// GET /api/status: borrowingFrom.
    pub status: Value,
    pub links: String,
    pub wifi: String,
    /// The link log's last lines; None until asked for.
    pub log: Option<String>,
    /// What is being waited for: "check", "links", "wifi" or nothing.
    pub busy: &'static str,
    pub note: (Status, String),
    pub out: Vec<Request>,
    pub closed: bool,
}

impl MeshStatus {
    /// Opens and asks every device how it is.
    pub fn open() -> Self {
        let mut p = MeshStatus::default();
        p.out.push(get("view", "/api/share-brains"));
        p.check();
        p
    }

    pub fn check(&mut self) {
        self.busy = "check";
        self.note = (Status::Off, String::new());
        self.out.push(post("check", "/api/share-brains", json!({ "check": true })));
        self.out.push(get("lent", "/api/lend/powers"));
        self.out.push(get("status", "/api/status"));
    }

    pub fn check_links(&mut self) { self.busy = "links"; self.links.clear(); self.out.push(get("links", "/api/share-brains/links")); }

    pub fn wifi_check(&mut self) { self.busy = "wifi"; self.wifi = "Reading the Wi-Fi.".into(); self.out.push(get("wifi", "/api/share-brains/wifi")); }

    pub fn wifi_do(&mut self, what: &str) {
        self.busy = "wifi";
        self.wifi = if what == "putBack" { "Waiting for Windows." } else { "Calibrating. Windows asks once, then this takes up to two minutes and the Wi-Fi drops for a few seconds at a time." }.into();
        self.out.push(post("wifi", "/api/share-brains/wifi", json!({ what: true })));
    }

    pub fn read_log(&mut self) { self.out.push(get("log", "/api/share-brains/link-log")); }

    pub fn answer(&mut self, what: &str, r: Result<(u16, Value), String>) {
        let waited = match what { "check" | "links" | "wifi" => what, _ => "" };
        if waited == self.busy { self.busy = ""; }
        if let Some(e) = refused(&r) {
            match what { "wifi" => self.wifi = e, "links" => self.links = e, _ => self.note = (Status::Bad, e) }
            return;
        }
        let v = r.map(|x| x.1).unwrap_or(Value::Null);
        match what {
            // The check's fresher answer may come first.
            "view" => { if self.view.is_null() { self.view = v; } }
            "check" => self.view = v,
            "lent" => self.lent = v,
            "status" => self.status = v,
            "links" => self.links = st(&v, "text"),
            "log" => self.log = Some(st(&v, "text")),
            "wifi" => {
                self.wifi = st(&v, "text");
                if v["wifiWas"].is_boolean() && self.view.is_object() { self.view["wifiWas"] = v["wifiWas"].clone(); }
            }
            _ => {}
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) { if dialog(ctx, "mesh-status", "Mesh status", |ui| self.body(ui)) { self.closed = true; } }

    pub fn body(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        muted(ui, "How your paired devices answer right now, whose GPU is in use, and the links between them.");
        say(ui, self.note.0, &self.note.1);

        heading(ui, "Devices");
        let list = self.view["lenders"].as_array().cloned().unwrap_or_default();
        if self.view.is_null() { muted(ui, "Loading."); } else if list.is_empty() { muted(ui, "No devices are paired yet. Use Pair a computer in this section."); }
        for (i, l) in list.iter().enumerate() {
            if i > 0 { divider(ui); }
            let name = if st(l, "name").is_empty() { st(l, "address") } else { st(l, "name") };
            let (s, w) = if self.busy == "check" && l["ok"].is_null() { (Status::Busy, "Checking".into()) } else { state(l) };
            ui.horizontal(|ui| { ui.label(strong(&name, BODY).color(t.text)); badge(ui, s, &w); });
            for d in details(l) { muted(ui, &d); }
        }
        ui.add_space(SPACE[1]);
        if button(ui, Kind::Secondary, None, if self.busy == "check" { "Checking" } else { "Check again" }).clicked() && self.busy != "check" { self.check(); }

        heading(ui, "GPU sharing now");
        let lent = lent_line(&self.lent);
        let from: Vec<&str> = self.status["borrowingFrom"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !lent.is_empty() { ui.label(RichText::new(&lent).size(BODY).color(t.text)); }
        if !from.is_empty() { ui.label(RichText::new(format!("The model here also runs on the GPU of {}.", from.join(", "))).size(BODY).color(t.text)); }
        if lent.is_empty() && from.is_empty() { muted(ui, "No GPU is shared with or from this computer."); }

        heading(ui, "Links");
        muted(ui, "A model split across GPUs is only as fast as the link between the devices. Check links shows every path to each device, how long a trip takes and what would be faster. It changes nothing; the fastest path is always used.");
        if button(ui, Kind::Secondary, None, if self.busy == "links" { "Checking links" } else { "Check links" }).clicked() && self.busy.is_empty() { self.check_links(); }
        if !self.links.is_empty() { ui.label(RichText::new(&self.links).size(SMALL).color(t.text)); }

        heading(ui, "Wi-Fi band");
        muted(ui, "Calibrate times the trip to another device on each band your router offers and keeps the fastest. It changes one setting of this computer's Wi-Fi card, so Windows asks for permission once. Windows only.");
        let was = self.view["wifiWas"] == json!(true);
        let mut press = "";
        ui.horizontal(|ui| {
            for (key, words) in [("check", "Check"), ("calibrate", "Calibrate"), ("putBack", "Put it back")] {
                if key == "putBack" && !was { continue; }
                if button(ui, if key == "putBack" { Kind::Ghost } else { Kind::Secondary }, None, words).clicked() && self.busy.is_empty() { press = key; }
            }
        });
        match press { "" => {} "check" => self.wifi_check(), k => self.wifi_do(k) }
        if !self.wifi.is_empty() { ui.label(RichText::new(&self.wifi).size(SMALL).color(t.text)); }

        heading(ui, "Link log");
        muted(ui, "What the link between two GPUs carried while a model was split across them. Kept on this computer only.");
        ui.horizontal(|ui| {
            if button(ui, Kind::Ghost, None, if self.log.is_some() { "Read it again" } else { "Show the log" }).clicked() { self.read_log(); }
            if let Some(l) = self.log.as_ref().filter(|l| !l.is_empty()) { if button(ui, Kind::Ghost, None, "Copy").clicked() { ui.ctx().copy_text(l.clone()); } }
        });
        if let Some(l) = &self.log {
            if l.is_empty() { muted(ui, "Nothing yet. It fills in while a model runs across another device's GPU."); }
            else { ScrollArea::both().id_salt("link-log").max_height(200.0).stick_to_bottom(true).show(ui, |ui| { ui.add(egui::Label::new(RichText::new(l).monospace().size(SMALL).color(t.text)).extend()); }); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_says_how_it_is() {
        let l = json!({ "name": "Den", "ok": true, "brain": "Qwen 4", "ctx": 32768, "speed": 41.6, "ms": 3, "jobs": ["pictures", "web", "chat"], "jobsBusy": "busy", "lendCard": true, "scut": false });
        assert_eq!(state(&l), (Status::Ok, "Ready".into()));
        assert_eq!(details(&l), ["Qwen 4, 32K context, about 42 tokens/s, 3 ms away (close)", "Accepts tasks: images, web research. Not now: busy.", "Shares its GPU."]);
        assert_eq!(state(&json!({ "ok": null })).1, "Not checked");
        assert_eq!(state(&json!({ "ok": false, "why": "door closed" })).1, "Mesh access off");
        assert!(details(&json!({ "ok": null, "ctx": 0, "speed": 0, "ms": 0, "jobs": [] })).is_empty());
    }

    #[test]
    fn a_shared_gpu_says_who_for_and_what_that_model_may_do() {
        assert_eq!(lent_line(&json!({ "powers": null, "to": "" })), "");
        assert_eq!(lent_line(&json!({ "powers": null, "to": "Den" })), "This GPU is helping run a model for Den.");
        assert_eq!(lent_line(&json!({ "powers": { "hands": true, "autonomy": true, "screen": false }, "to": "Den" })), "This GPU is helping run a model for Den. That model has Hands and Autonomy on there, so it acts without asking first.");
    }

    #[test]
    fn it_asks_the_devices_and_keeps_the_fresher_answer() {
        let mut p = MeshStatus::open();
        let asked: Vec<String> = p.out.drain(..).map(|r| format!("{} {} {}", r.method, r.route, r.body)).collect();
        assert_eq!(asked, ["GET /api/share-brains null", "POST /api/share-brains {\"check\":true}", "GET /api/lend/powers null", "GET /api/status null"]);
        p.answer("check", Ok((200, json!({ "lenders": [{ "ok": true }], "wifiWas": false }))));
        p.answer("view", Ok((200, json!({ "lenders": [{ "ok": null }] }))));
        assert_eq!((p.view["lenders"][0]["ok"].clone(), p.busy), (json!(true), ""));
        p.wifi_do("calibrate");
        assert_eq!((p.out[0].body.clone(), p.busy), (json!({ "calibrate": true }), "wifi"));
        p.answer("wifi", Ok((200, json!({ "ok": true, "text": "5 GHz is best.", "wifiWas": true }))));
        assert_eq!((p.wifi.as_str(), p.view["wifiWas"] == json!(true), p.busy), ("5 GHz is best.", true, ""));
        p.check_links();
        p.answer("links", Err("The brain is not answering.".into()));
        assert_eq!((p.links.as_str(), p.busy), ("The brain is not answering.", ""));
    }
}
