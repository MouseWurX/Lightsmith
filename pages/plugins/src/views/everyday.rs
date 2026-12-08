//! Everyday: Bob's everyday helpers (the today card, the focus timer, the spending sheet and the Sunday digest) as one
//! page. The brain keeps the data and the switches; this page shows them and changes them. Each card has its own
//! switch, the same one Settings shows under Tools, so turning a helper on here or there is the same thing.
//! The state, the calls and the words live in everyday_state.rs, tested without a window.
use super::adventure::kit::{self, muted, panel, text};
use crate::spec::PageSpec;
use egui::{Align, Layout, RichText, ScrollArea, Ui};
use lightsmith_shell::{Ctx, Page, Reply};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, divider, strong, Kind, Status};
use serde_json::{json, Value};
use std::io::Read;
use std::time::{Duration, Instant};

#[path = "everyday_state.rs"]
pub mod state;
use state::{Note, Req, State};

/// The largest spending sheet file this page saves (the brain's sheet is far smaller).
const MAX_CSV_BYTES: u64 = 64 * 1024 * 1024;
/// Spending lines drawn on the page; the saved file has them all.
const SHOWN_LINES: usize = 100;

pub struct EverydayView {
    spec: PageSpec,
    st: State,
    focus_choices: Vec<i64>,
    /// When the focus timer's last answer came.
    focus_at: Instant,
    /// Whether the page already asked again after the timer reached zero.
    focus_asked_at_zero: bool,
}

impl EverydayView {
    pub fn new(spec: PageSpec) -> Self {
        let focus_choices = state::focus_choices(&spec.data);
        EverydayView { spec, st: State::new(), focus_choices, focus_at: Instant::now(), focus_asked_at_zero: false }
    }

    fn send(&self, cx: &Ctx, reqs: Vec<Req>) {
        for r in reqs {
            match r {
                Req::Get { tag, path } => cx.spawn(self.spec.id, tag, move |b| b.get(&path)),
                Req::Post { tag, path, body } => cx.spawn(self.spec.id, tag, move |b| b.post(&path, &body)),
                Req::SaveCsv { path } => cx.spawn(self.spec.id, "csv", move |b| {
                    let bytes = fetch_csv(&b.base)?;
                    std::fs::write(&path, bytes).map_err(|e| format!("{} can't be written ({e})", path.display()))?;
                    Ok(json!({ "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }))
                }),
            }
        }
    }

    /// A card's top: its name and sentence on the left, its switch on the right. Returns the switch's new value
    /// when it was pressed.
    fn card_head(&self, ui: &mut Ui, key: &str) -> Option<bool> {
        let (_, name, about) = state::SWITCHES.iter().find(|(k, _, _)| *k == key).copied().unwrap_or((key, key, ""));
        let t = widgets::theme(ui);
        let mut on = self.st.on(key);
        let mut flipped = None;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 120.0).max(160.0));
                ui.label(strong(name, SUBTITLE).color(t.text));
                ui.label(RichText::new(about).size(SMALL).color(t.muted));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = self.st.busy(&format!("set:{key}")) || self.st.settings.is_none();
                if ui.add_enabled_ui(!busy, |ui| widgets::switch(ui, &mut on)).inner.changed() { flipped = Some(on); }
            });
        });
        flipped
    }

    fn card_error(&self, ui: &mut Ui, card: &str) {
        if let Some(e) = self.st.error(card) {
            ui.add_space(SPACE[1]);
            kit::alert(ui, &kit::plain(e));
        }
    }

    fn today(&mut self, ui: &mut Ui, out: &mut Vec<Req>) {
        let t = widgets::theme(ui);
        panel(ui, "", |ui| {
            if let Some(on) = self.card_head(ui, "todayCard") { out.extend(self.st.set_switch("todayCard", on)); }
            self.card_error(ui, "today");
            let Some(c) = self.st.today.clone().filter(|c| c.get("off").is_none() && c.is_object()) else { return };
            if !self.st.on("todayCard") { return; }
            ui.add_space(SPACE[2]);
            divider(ui);
            ui.add_space(SPACE[2]);
            ui.label(strong(&format!("Today, {}", state::day_words(kit::s(&c, "date"), local_offset_min)), BODY).color(t.text));
            ui.add_space(SPACE[1]);
            let lines = state::today_lines(&c, local_offset_min);
            if lines.is_empty() {
                muted(ui, "Nothing scheduled for today.");
            } else {
                egui::Grid::new("everyday-today").num_columns(2).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                    for (at, words) in &lines {
                        ui.label(RichText::new(at).size(SMALL).color(t.muted));
                        text(ui, words);
                        ui.end_row();
                    }
                });
            }
            ui.add_space(SPACE[2]);
            kit::sub(ui, "Weather location");
            ui.horizontal(|ui| {
                ui.set_max_width(480.0);
                let w = (ui.available_width() - 90.0).max(160.0);
                ui.allocate_ui(egui::vec2(w, 32.0), |ui| { kit::field(ui, &mut self.st.place, "Town or city, empty for no weather", 1, 80); });
                let can = self.st.place_changed() && !self.st.busy("set:todayPlace");
                if ui.add_enabled_ui(can, |ui| button(ui, Kind::Secondary, None, "Save")).inner.clicked() { out.extend(self.st.save_place()); }
            });
            muted(ui, "Only this place name is sent to open-meteo.com, for the forecast.");
        });
    }

    fn focus(&mut self, ui: &mut Ui, out: &mut Vec<Req>) {
        let t = widgets::theme(ui);
        let left = self.st.focus_left_after(self.focus_at.elapsed().as_secs() as i64);
        panel(ui, "", |ui| {
            if let Some(on) = self.card_head(ui, "focusTimer") { out.extend(self.st.set_switch("focusTimer", on)); }
            self.card_error(ui, "focus");
            if left.is_none() && !self.st.on("focusTimer") { return; }
            ui.add_space(SPACE[2]);
            divider(ui);
            ui.add_space(SPACE[2]);
            match left {
                Some(secs) => {
                    let minutes = kit::n(&self.st.focus, "minutes", 0);
                    let held = kit::n(&self.st.focus, "held", 0);
                    ui.horizontal(|ui| {
                        badge(ui, Status::Busy, "Running");
                        ui.label(strong(&state::left_words(secs), TITLE).color(t.text));
                        ui.label(RichText::new(format!("left of {}", kit::count(minutes, "minute", "minutes"))).size(BODY).color(t.muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add_enabled_ui(!self.st.busy("focus-stop"), |ui| button(ui, Kind::Secondary, None, "Stop")).inner.clicked() { out.extend(self.st.focus_stop()); }
                        });
                    });
                    if held > 0 { muted(ui, &format!("{} waiting until the timer ends.", kit::count(held, "notification", "notifications"))); }
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                None => {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(SPACE[1], SPACE[1]);
                        ui.label(RichText::new("Start a focus run").size(BODY).color(t.text));
                        ui.add_space(SPACE[1]);
                        let can = !self.st.busy("focus-start");
                        for m in self.focus_choices.clone() {
                            if ui.add_enabled_ui(can, |ui| button(ui, Kind::Secondary, Some("timer"), &format!("{m} min"))).inner.clicked() { out.extend(self.st.focus_start(m)); }
                        }
                    });
                }
            }
        });
    }

    fn spending(&mut self, ui: &mut Ui, out: &mut Vec<Req>) {
        let t = widgets::theme(ui);
        panel(ui, "", |ui| {
            if let Some(on) = self.card_head(ui, "receipts") { out.extend(self.st.set_switch("receipts", on)); }
            self.card_error(ui, "spending");
            let sheet = self.st.spending.clone().unwrap_or(Value::Null);
            let rows = kit::list(&sheet, "rows").to_vec();
            if rows.is_empty() && !self.st.on("receipts") { return; }
            ui.add_space(SPACE[2]);
            divider(ui);
            ui.add_space(SPACE[2]);
            if rows.is_empty() {
                muted(ui, "No receipts yet. Attach a photo of a receipt in Chat and ask the assistant to add it.");
                return;
            }
            let month = kit::s(&sheet, "month").to_string();
            let cats = state::totals(sheet.get("byCat"));
            kit::label_strong(ui, &format!("This month, {}", state::month_words(&month)));
            if cats.is_empty() {
                muted(ui, "Nothing yet this month.");
            } else {
                egui::Grid::new("everyday-cats").num_columns(2).spacing([SPACE[3], SPACE[0]]).show(ui, |ui| {
                    for (k, v) in &cats { text(ui, &kit::cap(k)); text(ui, v); ui.end_row(); }
                });
            }
            let mut months = state::totals(sheet.get("byMonth"));
            months.reverse();
            if months.len() > 1 {
                kit::sub(ui, "By month");
                egui::Grid::new("everyday-months").num_columns(2).spacing([SPACE[3], SPACE[0]]).show(ui, |ui| {
                    for (k, v) in months.iter().take(6) { text(ui, &state::month_words(k)); text(ui, v); ui.end_row(); }
                });
            }
            kit::sub(ui, "Lines");
            egui::Grid::new("everyday-lines").num_columns(6).striped(false).spacing([SPACE[3], SPACE[1]]).show(ui, |ui| {
                for h in ["Date", "Shop", "Total", "Category", "Note", ""] { ui.label(RichText::new(h).size(SMALL).color(t.muted)); }
                ui.end_row();
                for r in rows.iter().take(SHOWN_LINES) {
                    let id = kit::s(r, "id").to_string();
                    text(ui, kit::s(r, "date"));
                    text(ui, &kit::plain(kit::s(r, "shop")));
                    text(ui, &format!("{} {}", state::money(r.get("total").unwrap_or(&Value::Null)), kit::s(r, "currency")));
                    text(ui, &kit::cap(&kit::plain(kit::s(r, "category"))));
                    muted(ui, &kit::plain(kit::s(r, "note")));
                    let asking = self.st.confirm_remove.as_deref() == Some(id.as_str());
                    let (kind, word) = if asking { (Kind::Danger, "Delete line") } else { (Kind::Ghost, "Delete") };
                    if !id.is_empty() && ui.add_enabled_ui(!self.st.busy("spend-remove"), |ui| button(ui, kind, None, word)).inner.clicked() {
                        out.extend(self.st.remove_line(&id));
                    }
                    ui.end_row();
                }
            });
            let total = kit::n(&sheet, "count", rows.len() as i64);
            if total as usize > SHOWN_LINES.min(rows.len()) {
                muted(ui, &format!("Showing the newest {SHOWN_LINES} of {total} lines. The saved file has every line."));
            }
            ui.add_space(SPACE[2]);
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(!self.st.busy("csv"), |ui| button(ui, Kind::Secondary, Some("download"), "Save as CSV")).inner.clicked() {
                    if let Some(path) = rfd::FileDialog::new().set_title("Save the spending sheet").set_file_name("spending.csv").add_filter("CSV", &["csv"]).save_file() {
                        out.extend(self.st.save_csv(path));
                    }
                }
                muted(ui, "The sheet stays locked in Lightsmith; the file you save is plain text.");
            });
        });
    }

    fn digest(&mut self, ui: &mut Ui, out: &mut Vec<Req>) {
        panel(ui, "", |ui| {
            if let Some(on) = self.card_head(ui, "weeklyDigest") { out.extend(self.st.set_switch("weeklyDigest", on)); }
            ui.add_space(SPACE[2]);
            divider(ui);
            ui.add_space(SPACE[2]);
            ui.horizontal(|ui| {
                let busy = self.st.busy("digest");
                if ui.add_enabled_ui(!busy, |ui| button(ui, Kind::Secondary, Some("document"), if busy { "Writing..." } else { "Write this week's digest now" })).inner.clicked() {
                    out.extend(self.st.digest_now());
                }
                muted(ui, "Made from your own files on this computer; nothing goes online.");
            });
        });
    }
}

impl Page for EverydayView {
    fn id(&self) -> &'static str { self.spec.id }
    fn title(&self) -> &'static str { self.spec.title }
    fn icon(&self) -> &'static str { self.spec.icon }
    fn removable(&self) -> bool { true }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        let r = self.st.on_event(ev);
        self.send(cx, r);
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        if r.tag.starts_with("focus") {
            self.focus_at = Instant::now();
            self.focus_asked_at_zero = false;
        }
        let next = self.st.on_reply(&r.tag, r.result);
        self.send(cx, next);
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Ctx) {
        let t = widgets::theme(ui);
        let mut out = self.st.first_show();
        // The timer reached zero: read it once more, in case its end event was missed.
        if self.st.focus_left_after(self.focus_at.elapsed().as_secs() as i64) == Some(0) && !self.focus_asked_at_zero {
            self.focus_asked_at_zero = true;
            out.extend(self.st.reload_focus());
        }
        ScrollArea::vertical().id_salt("everyday-page").auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(strong(self.spec.title, TITLE).color(t.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, Kind::Secondary, None, "Refresh").clicked() { out.extend(self.st.refresh()); }
                });
            });
            ui.label(RichText::new("Your day at a glance, a focus timer, your spending sheet and a weekly digest. Each helper has its own switch, also found in Settings under Tools.").size(BODY).color(t.muted));
            match &self.st.note {
                Some(Note::Ok(w)) => { ui.add_space(SPACE[2]); ui.horizontal(|ui| badge(ui, Status::Ok, w)); }
                Some(Note::Bad(w)) => { ui.add_space(SPACE[2]); ui.horizontal(|ui| badge(ui, Status::Bad, w)); }
                None => {}
            }
            if let Some(e) = self.st.error("settings") {
                ui.add_space(SPACE[2]);
                ui.horizontal(|ui| { badge(ui, Status::Bad, "Not connected"); text(ui, &kit::plain(e)); });
            } else if self.st.settings.is_none() {
                ui.add_space(SPACE[2]);
                ui.horizontal(|ui| badge(ui, Status::Busy, "Loading"));
            }
            ui.add_space(SPACE[3]);
            self.today(ui, &mut out);
            self.focus(ui, &mut out);
            self.spending(ui, &mut out);
            self.digest(ui, &mut out);
        });
        self.send(cx, out);
    }
}

/// GET /api/everyday/spending.csv: the brain writes the file; this saves its bytes as they are.
fn fetch_csv(base: &str) -> Result<Vec<u8>, String> {
    // A connect time limit only, never a whole-request one.
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(5))).http_status_as_error(false).build().into();
    let mut r = agent.get(&format!("{base}/api/everyday/spending.csv")).call().map_err(|_| "the brain can't be reached".to_string())?;
    if !r.status().is_success() {
        let v: Value = r.body_mut().read_json().unwrap_or(Value::Null);
        let e = kit::s(&v, "error");
        return Err(if e.is_empty() { format!("the brain answered {}", r.status().as_u16()) } else { kit::plain(e) });
    }
    let mut buf = Vec::new();
    r.body_mut().as_reader().take(MAX_CSV_BYTES + 1).read_to_end(&mut buf).map_err(|e| format!("the file stopped coming ({e})"))?;
    if buf.len() as u64 > MAX_CSV_BYTES {
        return Err("the sheet is larger than 64 MB".into());
    }
    Ok(buf)
}

/// Minutes ahead of UTC on this computer's clock at `ms`, for the times on the today card: localtime_r's tm_gmtoff on
/// Mac and Linux, and on Windows the system's own zone rules (SystemTimeToTzSpecificLocalTime). 0 when it can't be
/// read. The same reader as the brain's (brain/src/config.rs); the Windows one is unproven in our lab, as we have
/// yet to test it on that system.
#[cfg(unix)]
fn local_offset_min(ms: i64) -> i64 {
    let t = ms.div_euclid(1000) as libc::time_t;
    // SAFETY: an all-zero tm is a valid value, and localtime_r writes only into tm, which lives here.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = !unsafe { libc::localtime_r(&t, &mut tm) }.is_null();
    if ok { tm.tm_gmtoff as i64 / 60 } else { 0 }
}
#[cfg(windows)]
fn local_offset_min(ms: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    // FILETIME counts 100 ns steps from 1601.
    let ticks = (ms + 11_644_473_600_000) * 10_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    // SAFETY: all-zero SYSTEMTIMEs are valid values; each call reads and writes only the structs here.
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut here: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut back = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let ok = unsafe { FileTimeToSystemTime(&ft, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here) != 0 && SystemTimeToFileTime(&here, &mut back) != 0 };
    if !ok { return 0; }
    let local = ((back.dwHighDateTime as i64) << 32 | back.dwLowDateTime as i64) / 10_000 - 11_644_473_600_000;
    (local - ms.div_euclid(1000) * 1000).div_euclid(60_000)
}
#[cfg(not(any(unix, windows)))]
fn local_offset_min(_ms: i64) -> i64 { 0 }
