// Forms for settings that hold more than one value: presets, house style, cleanup rules, linked devices
// and the like. Each form is described in JSON (crates/pages/settings/forms.json, documented in crates/pages/settings/FORMS.md) and
// edits a copy of the setting; nothing is sent until Save. The form draws as a dialog over the settings window.
//
// This file has no brain calls: the settings page fills `sources` with the answers the form's choices come from,
// reads `outcome`, `output()` and `removals`, and makes the calls.
use crate::tokens::*;
use crate::widgets::{badge, button, strong, switch, theme, Kind, Status};
use egui::{ComboBox, Frame, Margin, RichText, ScrollArea, Stroke, TextEdit, Ui};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// A place in the edited value: object keys and array indexes, outermost first.
pub type Path = Vec<String>;

/// "a.b.0" -> ["a", "b", "0"]; "" -> [] (the value itself).
pub fn path_of(s: &str) -> Path { if s.is_empty() { vec![] } else { s.split('.').map(str::to_string).collect() } }

pub fn get<'a>(v: &'a Value, p: &[String]) -> Option<&'a Value> {
    p.iter().try_fold(v, |cur, k| match cur {
        Value::Object(o) => o.get(k),
        Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    })
}

/// Sets the value at `p`, making objects on the way. `None` removes it.
pub fn set(v: &mut Value, p: &[String], x: Option<Value>) {
    let Some((last, head)) = p.split_last() else { if let Some(x) = x { *v = x; } return };
    let mut cur = v;
    for k in head {
        if let Value::Array(a) = cur {
            match k.parse::<usize>().ok().filter(|i| *i < a.len()) { Some(i) => { cur = &mut a[i]; continue; } None => return }
        }
        if !cur.is_object() { *cur = json!({}); }
        cur = cur.as_object_mut().unwrap().entry(k.clone()).or_insert(json!({}));
    }
    match (cur, x) {
        (Value::Array(a), Some(x)) => { if let Some(i) = last.parse::<usize>().ok().filter(|i| *i < a.len()) { a[i] = x; } }
        (Value::Array(_), None) => {}
        (c, Some(x)) => { if !c.is_object() { *c = json!({}); } c.as_object_mut().unwrap().insert(last.clone(), x); }
        (Value::Object(o), None) => { o.remove(last); }
        _ => {}
    }
}

fn join(base: &[String], rel: &str) -> Path { let mut p = base.to_vec(); p.extend(path_of(rel)); p }
fn id_of(p: &[String]) -> String { p.join(".") }
fn s<'a>(f: &'a Value, k: &str) -> &'a str { f.get(k).and_then(Value::as_str).unwrap_or("") }
fn num(f: &Value, k: &str) -> Option<f64> { f.get(k).and_then(Value::as_f64) }

/// A value as a person reads it in a list or a choice.
pub fn shown(v: &Value) -> String {
    match v { Value::String(x) => x.clone(), Value::Null => String::new(), Value::Number(n) => n.to_string(), x => x.to_string() }
}

pub struct Form {
    /// The setting this form edits (its catalog key).
    pub key: String,
    pub spec: Value,
    pub value: Value,
    pub original: Value,
    /// Answers the form's choices come from, by GET route. "self" is the edited value.
    pub sources: HashMap<String, Value>,
    /// The route the setting is read from: the default source.
    pub own_route: String,
    /// Items that already exist (linked devices, coding agents), shown above an add form.
    pub items: Vec<Value>,
    /// A line under the title: saving, saved, what went wrong.
    pub note: Option<(Status, String)>,
    /// What each field says is wrong, by path. Save waits until this is empty.
    pub problems: HashMap<String, String>,
    /// Set when Save (true) or Cancel (false) is pressed.
    pub outcome: Option<bool>,
    /// Existing items whose Remove was pressed.
    pub removals: Vec<Value>,
    /// Text typed into number, time and list fields, by path, kept as typed until it is valid.
    drafts: HashMap<String, String>,
    /// The list item just added: it opens.
    opened: Option<String>,
    /// Name typed for a new entry in a map field, by path.
    new_keys: HashMap<String, String>,
}

impl Form {
    pub fn new(key: &str, spec: Value, current: Option<Value>, own_route: &str) -> Self {
        let root_list = spec.get("fields").and_then(Value::as_array).is_some_and(|f| f.len() == 1 && s(&f[0], "kind") == "list" && s(&f[0], "path").is_empty());
        let mut value = match (current, spec.get("new")) {
            (_, Some(n)) if spec.get("post").is_some() => n.clone(),
            (Some(v), _) if !v.is_null() => v,
            _ => if root_list { json!([]) } else { json!({}) },
        };
        // Fields the brain leaves out show their default; it is only sent if you change something.
        if let (Some(d), Value::Object(o)) = (spec.get("defaults").and_then(Value::as_object), &mut value) {
            for (k, v) in d { o.entry(k.clone()).or_insert(v.clone()); }
        }
        Form { key: key.into(), original: value.clone(), value, spec, sources: HashMap::new(), own_route: own_route.into(), items: vec![], note: None,
               problems: HashMap::new(), outcome: None, removals: vec![], drafts: HashMap::new(), opened: None, new_keys: HashMap::new() }
    }

    pub fn title(&self) -> String { s(&self.spec, "title").to_string() }
    pub fn is_post(&self) -> bool { self.spec.get("post").is_some() }
    pub fn dirty(&self) -> bool { self.value != self.original }

    /// Starts again from a fresh copy (after an add form is sent).
    pub fn reset(&mut self) {
        self.value = self.spec.get("new").cloned().unwrap_or_else(|| self.original.clone());
        self.original = self.value.clone();
        self.drafts.clear();
        self.problems.clear();
    }

    /// Puts every field that has a default back to it.
    pub fn restore_defaults(&mut self) {
        if let (Some(d), Value::Object(o)) = (self.spec.get("defaults").and_then(Value::as_object), &mut self.value) {
            for (k, v) in d { o.insert(k.clone(), v.clone()); }
        }
        self.drafts.clear();
        self.problems.clear();
    }

    /// The first required field left empty, as "Name is required.".
    pub fn missing(&self) -> Option<String> {
        self.spec["fields"].as_array().into_iter().flatten().filter(|f| f.get("required") == Some(&json!(true)))
            .find(|f| get(&self.value, &path_of(s(f, "path"))).is_none_or(|v| shown(v).trim().is_empty()))
            .map(|f| format!("{} is required.", s(f, "label")))
    }

    /// What Save sends: the edited value, shaped as the spec's `save` says.
    pub fn output(&self) -> Result<Value, String> {
        if let Some(p) = self.problems.values().next() { return Err(p.clone()); }
        if let Some(m) = self.missing() { return Err(m); }
        let mut v = self.value.clone();
        let save = self.spec.get("save").cloned().unwrap_or(Value::Null);
        // Items the brain adds itself (marked by the list's `fixed` field) are not sent back.
        for f in self.spec["fields"].as_array().into_iter().flatten().filter(|f| s(f, "kind") == "list" && f.get("fixed").is_some()) {
            let p = path_of(s(f, "path"));
            if let Some(Value::Array(a)) = get(&v, &p) {
                let kept: Vec<Value> = a.iter().filter(|x| !x.get(s(f, "fixed")).is_some_and(|b| b == &json!(true))).cloned().collect();
                set(&mut v, &p, Some(Value::Array(kept)));
            }
        }
        // A list the brain changes one entry at a time: { add: one new entry, remove: one gone }.
        if let Some(d) = save.get("listDiff") {
            let p = path_of(s(d, "path"));
            let now: Vec<Value> = get(&v, &p).and_then(Value::as_array).cloned().unwrap_or_default();
            let was: Vec<Value> = get(&self.original, &p).and_then(Value::as_array).cloned().unwrap_or_default();
            let added: Vec<&Value> = now.iter().filter(|x| !was.contains(x)).collect();
            let gone: Vec<&Value> = was.iter().filter(|x| !now.contains(x)).collect();
            if added.len() > 1 || gone.len() > 1 { return Err(s(d, "oneAtATime").to_string()); }
            set(&mut v, &p, None);
            if let Some(a) = added.first() { set(&mut v, &path_of(s(d, "add")), Some((*a).clone())); }
            if let Some(g) = gone.first() { set(&mut v, &path_of(s(d, "remove")), Some((*g).clone())); }
        }
        // List items with no id get one made from their name ("my-ocean"), unique in the list.
        if let Some(n) = save.get("newIds") {
            let p = path_of(s(n, "path"));
            if let Some(Value::Array(a)) = get(&v, &p).cloned() {
                let mut taken: Vec<String> = a.iter().filter_map(|x| x["id"].as_str().map(str::to_string)).collect();
                let a: Vec<Value> = a.into_iter().map(|mut x| {
                    if x["id"].as_str().is_none_or(str::is_empty) { let id = crate::themes::new_id(x[s(n, "from")].as_str().unwrap_or(""), &taken); taken.push(id.clone()); x["id"] = json!(id); }
                    x
                }).collect();
                set(&mut v, &p, Some(Value::Array(a)));
            }
        }
        if let Some(r) = save.get("rename").and_then(Value::as_object) {
            for (from, to) in r {
                let x = get(&v, &path_of(from)).cloned();
                set(&mut v, &path_of(from), None);
                if let (Some(x), Some(to)) = (x, to.as_str()) { set(&mut v, &path_of(to), Some(x)); }
            }
        }
        if let (Some(keep), Value::Object(o)) = (save.get("keep").and_then(Value::as_array), &mut v) {
            let keep: Vec<&str> = keep.iter().filter_map(Value::as_str).collect();
            o.retain(|k, _| keep.contains(&k.as_str()));
        }
        Ok(match self.spec.get("post").and_then(|p| p.get("wrap")).and_then(Value::as_str) { Some(w) => json!({ w: v }), None => v })
    }

    /// The (value, label) choices a field offers: its own `options`, then those from `from`.
    pub fn choices(&self, f: &Value) -> Vec<(Value, String)> {
        let mut out: Vec<(Value, String)> = f.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(pair).collect();
        if let Some(src) = f.get("from") { out.extend(self.from(src)); }
        out
    }

    fn from(&self, src: &Value) -> Vec<(Value, String)> {
        let route = src.get("route").and_then(Value::as_str).unwrap_or(&self.own_route);
        let answer = if route == "self" { Some(&self.value) } else { self.sources.get(route) };
        let list = answer.and_then(|a| get(a, &path_of(s(src, "path"))));
        let (vk, lk) = (s(src, "value"), s(src, "label"));
        let only = src.get("only").and_then(Value::as_str);
        let items: Vec<Value> = match list {
            Some(Value::Array(a)) => a.clone(),
            // An object of id -> label (checkLabels and the like).
            Some(Value::Object(o)) => o.iter().map(|(k, v)| json!([k, v])).collect(),
            _ => vec![],
        };
        items.iter().filter(|x| only.is_none_or(|w| x.get(w).is_none_or(|b| b == &json!(true)))).filter_map(|x| match x {
            Value::Object(o) if !vk.is_empty() => Some((o.get(vk)?.clone(), shown(o.get(lk).unwrap_or(o.get(vk)?)))),
            other => pair(other),
        }).collect()
    }

    /// A map row's own choices and help, from the brain's entry for it (`rowFrom`).
    fn row(&self, field: &mut Value, src: &Value, name: &str) {
        let route = src.get("route").and_then(Value::as_str).unwrap_or(&self.own_route);
        let list = self.sources.get(route).and_then(|a| get(a, &path_of(s(src, "path")))).and_then(Value::as_array);
        let Some(entry) = list.into_iter().flatten().find(|e| e.get(s(src, "key")).map(shown).as_deref() == Some(name)) else { return };
        if let Some(h) = entry.get(s(src, "help")).and_then(Value::as_str) { field["help"] = json!(h); }
        let sizes = s(src, "unit") == "tokens";
        let mut options = field.get("options").and_then(Value::as_array).cloned().unwrap_or_default();
        for c in entry.get(s(src, "options")).and_then(Value::as_array).into_iter().flatten() {
            let label = match c.as_u64() { Some(n) if sizes => tokens(n), _ => shown(c) };
            options.push(json!([c, label]));
        }
        field["options"] = json!(options);
    }

    /// Draws the form as a dialog. Sets `outcome` when Save or Cancel is pressed.
    pub fn show(&mut self, ctx: &egui::Context) {
        let t = crate::theme_of(ctx);
        let height = (ctx.content_rect().height() - 140.0).max(240.0);
        let r = egui::Modal::new(egui::Id::new(("settings-form", &self.key)))
            .frame(Frame::new().fill(t.surface).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_PANEL)).inner_margin(Margin::same(SPACE[4] as i8)))
            .show(ctx, |ui| {
                ui.set_width(560.0_f32.min(ctx.content_rect().width() - 64.0));
                self.body(ui, height);
            });
        if r.should_close() && self.outcome.is_none() { self.outcome = Some(false); }
    }

    /// The form inside whatever holds it (the dialog, or a picture for review).
    pub fn body(&mut self, ui: &mut Ui, height: f32) {
        let t = theme(ui);
        ui.label(strong(&self.title(), SUBTITLE).color(t.text));
        let intro = s(&self.spec, "intro").to_string();
        if !intro.is_empty() { ui.label(RichText::new(intro).size(SMALL).color(t.muted)); }
        if let Some((st, word)) = self.note.clone() { ui.add_space(SPACE[1]); badge(ui, st, &word); }
        ui.add_space(SPACE[2]);
        let spec = self.spec.clone();
        ScrollArea::vertical().max_height(height).min_scrolled_height(height.min(420.0)).auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(it) = spec.get("items") { self.existing(ui, it); }
            for f in spec["fields"].as_array().into_iter().flatten() { self.field(ui, f, &[]); }
        });
        ui.add_space(SPACE[2]);
        if let Some(p) = self.problems.values().next() { badge(ui, Status::Bad, p); ui.add_space(SPACE[1]); }
        ui.horizontal(|ui| {
            // A form that adds items sends each one as you go; the others send only a change.
            let adds = spec.get("items").is_some();
            let ok = self.problems.is_empty() && self.missing().is_none() && (self.dirty() || adds);
            let label = spec.get("submit").and_then(Value::as_str).unwrap_or("Save").to_string();
            if ui.add_enabled_ui(ok, |ui| button(ui, Kind::Primary, None, &label)).inner.clicked() { self.outcome = Some(true); }
            if button(ui, Kind::Ghost, None, if adds { "Close" } else { "Cancel" }).clicked() { self.outcome = Some(false); }
            if spec.get("defaults").is_some() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, Kind::Ghost, None, "Restore defaults").clicked() { self.restore_defaults(); }
                });
            }
        });
    }

    /// The items that already exist, each with Remove.
    fn existing(&mut self, ui: &mut Ui, it: &Value) {
        let t = theme(ui);
        ui.label(strong(s(it, "heading"), BODY).color(t.text));
        if self.items.is_empty() { ui.label(RichText::new(s(it, "empty")).size(SMALL).color(t.muted)); }
        for (i, x) in self.items.clone().iter().enumerate() {
            if i > 0 { crate::widgets::divider(ui); }
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(shown(x.get(s(it, "title")).unwrap_or(&Value::Null))).color(t.text));
                    let d = shown(x.get(s(it, "detail")).unwrap_or(&Value::Null));
                    if !d.is_empty() { ui.label(RichText::new(d).size(SMALL).color(t.muted)); }
                });
                if it.get("remove").is_some() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, Kind::Ghost, None, "Remove").clicked() { self.removals.push(x.clone()); }
                    });
                }
            });
        }
        ui.add_space(SPACE[3]);
        crate::widgets::heading(ui, s(it, "addHeading"));
    }

    fn field(&mut self, ui: &mut Ui, f: &Value, base: &[String]) {
        if let Some(w) = f.get("when").and_then(Value::as_str) {
            if !crate::screens::truthy(get(&self.value, &join(base, w))) { return; }
        }
        let t = theme(ui);
        let p = join(base, s(f, "path"));
        let id = id_of(&p);
        let cur = get(&self.value, &p).cloned().unwrap_or(Value::Null);
        let (label, help) = (s(f, "label").to_string(), s(f, "help").to_string());
        let mut next: Option<Option<Value>> = None;
        match s(f, "kind") {
            "heading" => { crate::widgets::heading(ui, &label); if !help.is_empty() { ui.label(RichText::new(help).size(SMALL).color(t.muted)); } }
            "switch" => row(ui, &label, &help, |ui| { let mut b = cur.as_bool().unwrap_or(false); if switch(ui, &mut b).changed() { next = Some(Some(json!(b))); } }),
            "slider" => {
                let (lo, hi) = (num(f, "min").unwrap_or(0.0) as i64, num(f, "max").unwrap_or(4.0) as i64);
                let mut n = cur.as_i64().or_else(|| f.get("default").and_then(Value::as_i64)).unwrap_or(lo);
                pad(ui, |ui| {
                    ui.label(RichText::new(&label).color(t.text));
                    if !help.is_empty() { ui.label(RichText::new(&help).size(SMALL).color(t.muted)); }
                    ui.horizontal(|ui| {
                        ui.add_sized([96.0, 18.0], egui::Label::new(RichText::new(s(f, "left")).size(SMALL).color(t.muted)).truncate());
                        ui.spacing_mut().slider_width = (ui.available_width() - 104.0).max(80.0);
                        if ui.add(egui::Slider::new(&mut n, lo..=hi).show_value(false).step_by(1.0).trailing_fill(true)).changed() { next = Some(Some(json!(n))); }
                        ui.label(RichText::new(s(f, "right")).size(SMALL).color(t.muted));
                    });
                });
            }
            "text" => row(ui, &label, &help, |ui| {
                let mut x = shown(&cur);
                let mut te = TextEdit::singleline(&mut x).hint_text(s(f, "hint")).desired_width(240.0).password(f.get("secret") == Some(&json!(true)));
                if let Some(m) = num(f, "max") { te = te.char_limit(m as usize); }
                if ui.add(te).changed() { next = Some(if x.is_empty() && f.get("empty").is_some() { empty(f) } else { Some(json!(x)) }); }
            }),
            "longtext" => pad(ui, |ui| {
                ui.label(RichText::new(&label).color(t.text));
                if !help.is_empty() { ui.label(RichText::new(&help).size(SMALL).color(t.muted)); }
                let mut x = shown(&cur);
                let mut te = TextEdit::multiline(&mut x).hint_text(s(f, "hint")).desired_width(f32::INFINITY).desired_rows(num(f, "rows").unwrap_or(4.0) as usize);
                if let Some(m) = num(f, "max") { te = te.char_limit(m as usize); }
                if ui.add(te).changed() { next = Some(Some(json!(x))); }
            }),
            "number" | "time" => row(ui, &label, &help, |ui| {
                let draft = self.drafts.entry(id.clone()).or_insert_with(|| shown(&cur));
                let unit = s(f, "unit");
                if !unit.is_empty() { ui.label(RichText::new(unit).size(SMALL).color(t.muted)); }
                let hint = if s(f, "kind") == "time" { "HH:MM" } else { s(f, "hint") };
                if ui.add(TextEdit::singleline(draft).hint_text(hint).desired_width(96.0)).changed() {
                    match check(f, draft) { Ok(v) => { self.problems.remove(&id); next = Some(v); } Err(e) => { self.problems.insert(id.clone(), format!("{}: {}", label, e)); } }
                }
            }),
            // A number and its unit on one line: { n, unit }.
            "duration" => row(ui, &label, &help, |ui| {
                let units: Vec<(Value, String)> = f.get("units").and_then(Value::as_array).into_iter().flatten().filter_map(pair).collect();
                let unit = cur.get("unit").cloned().unwrap_or(Value::Null);
                let mut pick = None;
                ComboBox::from_id_salt(format!("{}.unit", id)).selected_text(units.iter().find(|(v, _)| v == &unit).map(|(_, l)| l.clone()).unwrap_or_else(|| shown(&unit))).width(120.0).show_ui(ui, |ui| {
                    for (v, l) in &units { if ui.selectable_label(v == &unit, l.as_str()).clicked() { pick = Some(v.clone()); } }
                });
                let nid = format!("{}.n", id);
                let draft = self.drafts.entry(nid.clone()).or_insert_with(|| shown(cur.get("n").unwrap_or(&Value::Null)));
                let mut typed = None;
                if ui.add(TextEdit::singleline(draft).desired_width(64.0)).changed() {
                    let nf = json!({ "kind": "number", "min": f.get("min").cloned().unwrap_or(json!(1)), "max": f.get("max").cloned().unwrap_or(json!(999)) });
                    match check(&nf, draft) { Ok(v) => { self.problems.remove(&nid); typed = v; } Err(e) => { self.problems.insert(nid.clone(), format!("{}: {}", label, e)); } }
                }
                if pick.is_some() || typed.is_some() {
                    let mut o = cur.as_object().cloned().unwrap_or_default();
                    if let Some(u) = pick { o.insert("unit".into(), u); }
                    if let Some(n) = typed { o.insert("n".into(), n); }
                    next = Some(Some(Value::Object(o)));
                }
            }),
            // "#rrggbb", picked with the colour picker; empty shows the field's default colour.
            "color" => row(ui, &label, &help, |ui| {
                let shown_c = cur.as_str().and_then(crate::themes::hex).or_else(|| f.get("default").and_then(Value::as_str).and_then(crate::themes::hex)).unwrap_or(egui::Color32::GRAY);
                let mut rgb = [shown_c.r(), shown_c.g(), shown_c.b()];
                ui.label(RichText::new(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])).monospace().size(SMALL).color(t.muted));
                if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() { next = Some(Some(json!(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])))); }
            }),
            // Read-only: the colour pairs at `path` that read poorly.
            "contrast" => {
                let problems = crate::themes::contrast_problems(&cur);
                if problems.is_empty() { badge(ui, Status::Ok, "All text reads well"); }
                for p in problems { badge(ui, Status::Warn, &p); }
                ui.add_space(SPACE[1]);
            }
            "choice" => row(ui, &label, &help, |ui| {
                let opts = self.choices(f);
                let cur = if cur.is_null() { f.get("default").cloned().unwrap_or(Value::Null) } else { cur.clone() };
                let shown_now = opts.iter().find(|(v, _)| same(v, &cur)).map(|(_, l)| l.clone())
                    .unwrap_or_else(|| if cur.is_null() || cur == json!("") { "Choose".into() } else { format!("{} (not available)", shown(&cur)) });
                let mut pick = None;
                ComboBox::from_id_salt(&id).selected_text(shown_now).width(220.0).show_ui(ui, |ui| {
                    for (v, l) in &opts { if ui.selectable_label(same(v, &cur), l.as_str()).clicked() { pick = Some(v.clone()); } }
                });
                if let Some(v) = pick { next = Some(if v == json!("") && f.get("empty").is_some() { empty(f) } else { Some(v) }); }
            }),
            "lines" => pad(ui, |ui| {
                ui.label(RichText::new(&label).color(t.text));
                if !help.is_empty() { ui.label(RichText::new(&help).size(SMALL).color(t.muted)); }
                let draft = self.drafts.entry(id.clone()).or_insert_with(|| cur.as_array().into_iter().flatten().map(shown).collect::<Vec<_>>().join("\n"));
                if ui.add(TextEdit::multiline(draft).hint_text(s(f, "hint")).desired_width(f32::INFINITY).desired_rows(num(f, "rows").unwrap_or(3.0) as usize)).changed() {
                    next = Some(Some(Value::Array(draft.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| json!(l)).collect())));
                }
            }),
            "picks" => pad(ui, |ui| {
                ui.label(RichText::new(&label).color(t.text));
                if !help.is_empty() { ui.label(RichText::new(&help).size(SMALL).color(t.muted)); }
                let opts = self.choices(f);
                let mut on: Vec<Value> = cur.as_array().cloned().unwrap_or_default();
                let ordered = f.get("ordered") == Some(&json!(true));
                let mut changed = false;
                let label_of = |v: &Value| opts.iter().find(|(x, _)| x == v).map(|(_, l)| l.clone()).unwrap_or_else(|| shown(v));
                // Picked ones first, in their order; then the rest.
                for (i, v) in on.clone().iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut b = true;
                        if ui.checkbox(&mut b, if ordered { format!("{}. {}", i + 1, label_of(v)) } else { label_of(v) }).changed() { on.retain(|x| x != v); changed = true; }
                        if ordered && i > 0 && button(ui, Kind::Ghost, None, "Move up").clicked() { on.swap(i, i - 1); changed = true; }
                    });
                }
                let rest: Vec<(Value, String)> = opts.iter().filter(|(v, _)| !on.contains(v)).cloned().collect();
                for (v, l) in rest {
                    let mut b = false;
                    if ui.checkbox(&mut b, l.as_str()).changed() { on.push(v); changed = true; }
                }
                if changed { next = Some(Some(Value::Array(on))); }
            }),
            // Every tool, none, or only the groups picked: "usual", "none" or a list of group ids.
            "tools" => {
                let mode = match &cur { Value::Array(_) => "only", Value::String(x) if x == "none" => "none", _ => "usual" };
                row(ui, &label, &help, |ui| {
                    let mut pick = mode;
                    ComboBox::from_id_salt(&id).selected_text(match mode { "only" => "Only the groups below", "none" => "No tools (conversation only)", _ => "All tools" }).width(220.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut pick, "usual", "All tools");
                        ui.selectable_value(&mut pick, "none", "No tools (conversation only)");
                        ui.selectable_value(&mut pick, "only", "Only the groups below");
                    });
                    if pick != mode { next = Some(Some(match pick { "only" => json!([]), p => json!(p) })); }
                });
                if mode == "only" {
                    let sub = json!({ "kind": "picks", "path": s(f, "path"), "label": "Tool groups", "from": f.get("from").cloned().unwrap_or(Value::Null) });
                    self.field(ui, &sub, base);
                }
            }
            "list" => self.list(ui, f, &p, &cur),
            "map" => self.map(ui, f, &p, &cur),
            _ => {}
        }
        if let Some(n) = next { set(&mut self.value, &p, n); }
    }

    fn list(&mut self, ui: &mut Ui, f: &Value, p: &Path, cur: &Value) {
        let t = theme(ui);
        if !s(f, "label").is_empty() { crate::widgets::heading(ui, s(f, "label")); }
        if !s(f, "help").is_empty() { ui.label(RichText::new(s(f, "help")).size(SMALL).color(t.muted)); }
        let items = cur.as_array().cloned().unwrap_or_default();
        if items.is_empty() { ui.label(RichText::new(s(f, "empty")).size(SMALL).color(t.muted)); }
        let mut act: Option<(usize, &str)> = None;
        for (i, item) in items.iter().enumerate() {
            let ip: Path = p.iter().cloned().chain([i.to_string()]).collect();
            let fixed = !s(f, "fixed").is_empty() && item.get(s(f, "fixed")) == Some(&json!(true));
            let title = shown(item.get(s(f, "title")).unwrap_or(&Value::Null));
            let title = if title.is_empty() { s(f, "untitled").to_string() } else { title };
            Frame::new().stroke(Stroke::new(1.0_f32, t.border)).corner_radius(egui::CornerRadius::same(RADIUS_CONTROL)).inner_margin(Margin::same(SPACE[2] as i8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let open_now = self.opened.as_deref() == Some(id_of(&ip).as_str());
                let hdr = egui::CollapsingHeader::new(strong(&title, BODY).color(t.text)).id_salt(id_of(&ip)).default_open(open_now || items.len() == 1);
                let hdr = if open_now { hdr.open(Some(true)) } else { hdr };
                hdr.show(ui, |ui| {
                    if fixed {
                        ui.label(RichText::new(s(f, "fixedNote")).size(SMALL).color(t.muted));
                    } else {
                        for sub in f["item"].as_array().into_iter().flatten() { self.field(ui, sub, &ip); }
                        ui.horizontal(|ui| {
                            if f.get("ordered") == Some(&json!(true)) && i > 0 && button(ui, Kind::Ghost, None, "Move up").clicked() { act = Some((i, "up")); }
                            if button(ui, Kind::Ghost, None, &format!("Remove {}", s(f, "noun"))).clicked() { act = Some((i, "remove")); }
                        });
                    }
                });
                if open_now { self.opened = None; }
            });
            ui.add_space(SPACE[1]);
        }
        let max = num(f, "max").map(|m| m as usize).unwrap_or(usize::MAX);
        if items.len() < max && button(ui, Kind::Secondary, None, &format!("Add {}", s(f, "noun"))).clicked() { act = Some((items.len(), "add")); }
        if let Some((i, what)) = act {
            let mut a = items;
            match what {
                "up" => a.swap(i, i - 1),
                "remove" => { a.remove(i); self.drafts.retain(|k, _| !k.starts_with(&id_of(p))); self.problems.retain(|k, _| !k.starts_with(&id_of(p))); }
                _ => { a.push(f.get("new").cloned().unwrap_or(json!({}))); self.opened = Some(id_of(&p.iter().cloned().chain([i.to_string()]).collect::<Vec<_>>())); }
            }
            set(&mut self.value, p, Some(Value::Array(a)));
        }
    }

    /// An object of name -> value: fixed names from `keysFrom` (one row each), or names you add and remove.
    fn map(&mut self, ui: &mut Ui, f: &Value, p: &Path, cur: &Value) {
        let t = theme(ui);
        if !s(f, "label").is_empty() { crate::widgets::heading(ui, s(f, "label")); }
        if !s(f, "help").is_empty() { ui.label(RichText::new(s(f, "help")).size(SMALL).color(t.muted)); }
        let obj = cur.as_object().cloned().unwrap_or_default();
        let from: Option<Vec<(String, String)>> = f.get("keysFrom").map(|src| self.from(src).into_iter().map(|(v, l)| (shown(&v), l)).collect());
        let fixed: Option<Vec<String>> = from.as_ref().map(|l| l.iter().map(|(v, _)| v.clone()).collect());
        let names: Vec<String> = fixed.clone().unwrap_or_else(|| obj.keys().cloned().collect());
        if names.is_empty() { ui.label(RichText::new(s(f, "empty")).size(SMALL).color(t.muted)); }
        let mut gone = None;
        for n in &names {
            let mut vf = f.get("value").cloned().unwrap_or(json!({ "kind": "text" }));
            vf["label"] = json!(from.iter().flatten().find(|(v, _)| v == n).map_or(n, |(_, l)| l));
            vf["path"] = json!("");
            if let Some(src) = f.get("rowFrom") { self.row(&mut vf, src, n); }
            let ip: Path = p.iter().cloned().chain([n.clone()]).collect();
            if !obj.contains_key(n) && fixed.is_some() { if let Some(d) = vf.get("default") { set(&mut self.value, &ip, Some(d.clone())); self.original = self.value.clone(); } }
            ui.horizontal(|ui| {
                ui.vertical(|ui| self.field(ui, &vf, &ip));
            });
            if fixed.is_none() && button(ui, Kind::Ghost, None, &format!("Remove {}", n)).clicked() { gone = Some(n.clone()); }
        }
        if let Some(n) = gone { let mut o = obj.clone(); o.remove(&n); set(&mut self.value, p, Some(Value::Object(o))); }
        if fixed.is_none() {
            ui.add_space(SPACE[1]);
            let pid = id_of(p);
            let mut add = false;
            ui.horizontal(|ui| {
                let name = self.new_keys.entry(pid.clone()).or_default();
                ui.add(TextEdit::singleline(name).hint_text(s(f, "keyHint")).desired_width(200.0));
                add = button(ui, Kind::Secondary, None, &format!("Add {}", s(f, "noun"))).clicked();
            });
            let name = self.new_keys.get(&pid).cloned().unwrap_or_default().trim().to_string();
            if add && !name.is_empty() {
                let mut o: Map<String, Value> = obj;
                o.entry(name).or_insert(f.get("value").and_then(|v| v.get("new")).cloned().unwrap_or(json!("")));
                set(&mut self.value, p, Some(Value::Object(o)));
                self.new_keys.remove(&pid);
            }
        }
    }
}

/// A context size as people write it: 32K, 1M.
fn tokens(n: u64) -> String {
    if n >= 1 << 20 && n % (1 << 20) == 0 { format!("{}M", n >> 20) } else if n >= 1024 { format!("{}K", n >> 10) } else { n.to_string() }
}

/// A choice written as [value, label], a plain value, or { value, label }.
fn pair(x: &Value) -> Option<(Value, String)> {
    match x {
        Value::Array(a) if a.len() == 2 => Some((a[0].clone(), shown(&a[1]))),
        Value::Object(o) => Some((o.get("value")?.clone(), shown(o.get("label").unwrap_or(o.get("value")?)))),
        Value::Null => None,
        v => Some((v.clone(), shown(v))),
    }
}

/// Numbers match whatever way they were written (8 and 8.0).
fn same(a: &Value, b: &Value) -> bool { a == b || (a.as_f64().is_some() && a.as_f64() == b.as_f64()) }

/// What an emptied field becomes: removed, or the spec's `empty` value.
fn empty(f: &Value) -> Option<Value> { match f.get("empty") { Some(Value::String(x)) if x == "remove" => None, Some(v) => Some(v.clone()), None => None } }

/// A typed number or time, checked against the field's limits.
pub fn check(f: &Value, typed: &str) -> Result<Option<Value>, String> {
    let x = typed.trim();
    if x.is_empty() { return if f.get("empty").is_some() { Ok(empty(f)) } else { Err("enter a value".into()) }; }
    if s(f, "kind") == "time" {
        let ok = x.len() == 5 && x.as_bytes()[2] == b':' && x[..2].parse::<u8>().is_ok_and(|h| h < 24) && x[3..].parse::<u8>().is_ok_and(|m| m < 60);
        return if ok { Ok(Some(json!(x))) } else { Err("use 24-hour time, such as 07:30".into()) };
    }
    let n: f64 = x.parse().map_err(|_| "enter a number".to_string())?;
    let (lo, hi) = (num(f, "min").unwrap_or(f64::MIN), num(f, "max").unwrap_or(f64::MAX));
    if n < lo || n > hi { return Err(format!("enter a number from {} to {}", shown(&f["min"]), shown(&f["max"]))); }
    let whole = f.get("decimals").and_then(Value::as_u64).unwrap_or(0) == 0;
    if whole && n.fract() != 0.0 { return Err("enter a whole number".into()); }
    Ok(Some(if whole { json!(n as i64) } else { json!(n) }))
}

fn pad(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::new().inner_margin(Margin::symmetric(0, SPACE[1] as i8)).show(ui, |ui| { ui.set_width(ui.available_width()); body(ui); });
}

/// A field with its label on the left and its control on the right, as a settings row.
fn row(ui: &mut Ui, label: &str, help: &str, control: impl FnOnce(&mut Ui)) {
    let t = theme(ui);
    ui.horizontal(|ui| {
        let right = 260.0_f32.min(ui.available_width() * 0.5);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - right - SPACE[2]);
            ui.label(RichText::new(label).color(t.text));
            if !help.is_empty() { ui.label(RichText::new(help).size(SMALL).color(t.muted)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(SPACE[1]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_read_and_write_nested_values() {
        let mut v = json!({ "a": { "b": [1, { "c": 2 }] } });
        assert_eq!(get(&v, &path_of("a.b.1.c")), Some(&json!(2)));
        set(&mut v, &path_of("a.b.1.c"), Some(json!(3)));
        set(&mut v, &path_of("x.y"), Some(json!(true)));
        set(&mut v, &path_of("a.b.0"), None);
        assert_eq!(v, json!({ "a": { "b": [1, { "c": 3 }] }, "x": { "y": true } }));
        set(&mut v, &path_of("x.y"), None);
        assert_eq!(v["x"], json!({}));
    }

    #[test]
    fn numbers_and_times_are_checked() {
        let f = json!({ "kind": "number", "min": 1, "max": 999 });
        assert_eq!(check(&f, " 12 "), Ok(Some(json!(12))));
        assert!(check(&f, "0").unwrap_err().contains("1 to 999"));
        assert!(check(&f, "1.5").is_err());
        assert!(check(&f, "").is_err());
        let t = json!({ "kind": "number", "min": 0, "max": 2, "decimals": 2, "empty": null });
        assert_eq!(check(&t, "0.7"), Ok(Some(json!(0.7))));
        assert_eq!(check(&t, ""), Ok(Some(Value::Null)));
        let r = json!({ "kind": "number", "min": 10, "max": 240, "empty": "remove" });
        assert_eq!(check(&r, ""), Ok(None));
        let h = json!({ "kind": "time" });
        assert_eq!(check(&h, "07:30"), Ok(Some(json!("07:30"))));
        assert!(check(&h, "7:30").is_err() && check(&h, "24:00").is_err());
    }

    #[test]
    fn output_shapes_what_save_sends() {
        let spec = json!({ "fields": [{ "kind": "list", "path": "repos", "fixed": "own" }], "save": { "rename": { "picked": "model" }, "keep": ["enabled", "repos", "model"] } });
        let mut f = Form::new("selfWork", spec, Some(json!({ "enabled": true, "picked": "big", "brains": [1], "repos": [{ "id": "own", "own": true }, { "name": "site" }] })), "/api/settings");
        f.value["enabled"] = json!(false);
        assert_eq!(f.output().unwrap(), json!({ "enabled": false, "model": "big", "repos": [{ "name": "site" }] }));
        f.problems.insert("x".into(), "Length: enter a number".into());
        assert!(f.output().is_err());
    }

    #[test]
    fn a_list_changed_one_entry_at_a_time() {
        let spec = json!({ "fields": [], "save": { "listDiff": { "path": "extraFolders", "add": "addFolder", "remove": "removeFolder", "oneAtATime": "One at a time." } } });
        let mut f = Form::new("housekeeping", spec, Some(json!({ "enabled": true, "extraFolders": ["/a", "/b"] })), "/api/settings");
        f.value["extraFolders"] = json!(["/b", "/c"]);
        assert_eq!(f.output().unwrap(), json!({ "enabled": true, "addFolder": "/c", "removeFolder": "/a" }));
        f.value["extraFolders"] = json!(["/c", "/d"]);
        assert_eq!(f.output().unwrap_err(), "One at a time.");
    }

    #[test]
    fn add_forms_start_blank_and_wrap_their_fields() {
        let spec = json!({ "post": { "wrap": "addBob" }, "new": { "name": "", "address": "" }, "fields": [] });
        let mut f = Form::new("share.borrow.bobs", spec, Some(json!([{ "name": "old" }])), "/api/share-brains");
        assert_eq!(f.value, json!({ "name": "", "address": "" }));
        f.value["name"] = json!("Den");
        assert_eq!(f.output().unwrap(), json!({ "addBob": { "name": "Den", "address": "" } }));
        f.reset();
        assert_eq!(f.value["name"], json!(""));
    }

    #[test]
    fn choices_come_from_the_spec_and_the_brain() {
        let mut f = Form::new("presetList", json!({ "fields": [] }), Some(json!([])), "/api/presets");
        f.sources.insert("/api/presets".into(), json!({ "brains": ["qwen"], "groups": [{ "id": "web", "label": "Web" }] }));
        f.sources.insert("/api/settings".into(), json!({ "kokoroVoices": [["af", "Aoife"]], "checkLabels": { "disk": "Disk space" } }));
        assert_eq!(f.choices(&json!({ "options": [["", "Default"]], "from": { "path": "brains" } })), vec![(json!(""), "Default".into()), (json!("qwen"), "qwen".into())]);
        assert_eq!(f.choices(&json!({ "from": { "path": "groups", "value": "id", "label": "label" } })), vec![(json!("web"), "Web".into())]);
        assert_eq!(f.choices(&json!({ "from": { "route": "/api/settings", "path": "kokoroVoices" } })), vec![(json!("af"), "Aoife".into())]);
        assert_eq!(f.choices(&json!({ "from": { "route": "/api/settings", "path": "checkLabels" } })), vec![(json!("disk"), "Disk space".into())]);
    }

    #[test]
    fn a_map_row_takes_its_own_choices_from_the_brain() {
        let mut f = Form::new("brainCtx", json!({ "fields": [] }), Some(json!({})), "/api/settings");
        f.sources.insert("/api/brain-ctx".into(), json!({ "brains": [{ "model": "qwen4", "choices": [32768, 1048576, 4194304], "guide": "Made for 1M." }] }));
        let src = json!({ "route": "/api/brain-ctx", "path": "brains", "key": "model", "options": "choices", "help": "guide", "unit": "tokens" });
        let mut row = json!({ "kind": "choice", "options": [[null, "Automatic"]] });
        f.row(&mut row, &src, "qwen4");
        assert_eq!(row["options"], json!([[null, "Automatic"], [32768, "32K"], [1048576, "1M"], [4194304, "4M"]]));
        assert_eq!(row["help"], "Made for 1M.");
        let mut other = json!({ "kind": "choice" });
        f.row(&mut other, &src, "not there");
        assert_eq!(other, json!({ "kind": "choice" }));
    }

    #[test]
    fn defaults_fill_gaps_and_restore() {
        let spec = json!({ "fields": [], "defaults": { "a": 2, "b": 2 } });
        let mut f = Form::new("example", spec, Some(json!({ "a": 4 })), "/api/settings");
        assert_eq!(f.value, json!({ "a": 4, "b": 2 }));
        assert!(!f.dirty());
        f.restore_defaults();
        assert_eq!(f.value, json!({ "a": 2, "b": 2 }));
        assert!(f.dirty());
    }
}
