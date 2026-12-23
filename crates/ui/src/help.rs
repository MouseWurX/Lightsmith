// Lightsmith's Help (F1): the topics in crates/ui/help.md, plus a settings reference made from crates/ui/settings-catalog.json, on one
// screen with a search field and a topic list. The Help page (crates/pages/help) puts this screen in the window; Find anything
// lists the same topics. Format of help.md: see the comment at its top.
use crate::screens::{option_pairs, section_label, SECTIONS};
use crate::tokens::*;
use crate::widgets::{button, search, strong, Kind};
use egui::{Frame, Margin, RichText, ScrollArea, Sense, Vec2};
use serde_json::Value;

/// One piece of a topic's text.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Para(String),
    /// A list item, with its bold term when it has one.
    Item(Option<String>, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    pub id: String,
    pub group: String,
    pub title: String,
    pub words: String,
    pub blocks: Vec<Block>,
    /// Ids of related topics.
    pub see: Vec<String>,
}

impl Topic {
    /// Everything a search looks through, lowercase.
    pub fn text(&self) -> String {
        let mut s = format!("{} {}", self.title, self.words);
        for b in &self.blocks {
            match b { Block::Para(p) => { s.push(' '); s.push_str(p); } Block::Item(t, p) => { s.push(' '); s.push_str(t.as_deref().unwrap_or("")); s.push(' '); s.push_str(p); } }
        }
        s.to_lowercase()
    }
    /// The first sentence, for a short description.
    pub fn lead(&self) -> String {
        let first = self.blocks.iter().find_map(|b| if let Block::Para(p) = b { Some(p.as_str()) } else { None }).unwrap_or("");
        first.split_inclusive(". ").next().unwrap_or("").trim().to_string()
    }
}

/// The written topics, as shipped.
pub const SOURCE: &str = include_str!("../help.md");

/// Reads help.md's format into topics, in file order.
pub fn parse(src: &str) -> Vec<Topic> {
    let mut out: Vec<Topic> = Vec::new();
    let mut group = String::new();
    let mut para = String::new();
    let mut in_comment = false;
    fn flush(out: &mut [Topic], para: &mut String) {
        if para.trim().is_empty() { para.clear(); return; }
        if let Some(t) = out.last_mut() { t.blocks.push(Block::Para(para.trim().to_string())); }
        para.clear();
    }
    for line in src.lines() {
        let l = line.trim();
        if in_comment { if l.ends_with("-->") { in_comment = false; } continue; }
        if l.starts_with("<!--") { in_comment = !l.ends_with("-->"); continue; }
        if let Some(rest) = l.strip_prefix("## ") {
            flush(&mut out, &mut para);
            let (title, id) = match rest.rsplit_once("{#") { Some((t, i)) => (t.trim(), i.trim_end_matches('}').trim()), None => (rest.trim(), "") };
            let id = if id.is_empty() { title.to_lowercase().replace(' ', "-") } else { id.to_string() };
            out.push(Topic { id, group: group.clone(), title: title.into(), words: String::new(), blocks: vec![], see: vec![] });
        } else if let Some(g) = l.strip_prefix("# ") {
            flush(&mut out, &mut para);
            group = g.trim().into();
        } else if out.is_empty() {
            continue;
        } else if l.is_empty() {
            flush(&mut out, &mut para);
        } else if let Some(w) = l.strip_prefix("words:").filter(|_| out.last().is_some_and(|t| t.blocks.is_empty() && t.words.is_empty() && para.is_empty())) {
            out.last_mut().unwrap().words = w.trim().into();
        } else if let Some(s) = l.strip_prefix("See also:") {
            flush(&mut out, &mut para);
            out.last_mut().unwrap().see = s.split(',').map(|x| x.trim().trim_start_matches('#').to_string()).filter(|x| !x.is_empty()).collect();
        } else if let Some(item) = l.strip_prefix("- ") {
            flush(&mut out, &mut para);
            let item = item.trim();
            let b = match item.strip_prefix("**").and_then(|r| r.split_once("**")) {
                Some((term, rest)) => Block::Item(Some(term.to_string()), rest.trim_start_matches(':').trim().to_string()),
                None => Block::Item(None, item.to_string()),
            };
            out.last_mut().unwrap().blocks.push(b);
        } else {
            if !para.is_empty() { para.push(' '); }
            para.push_str(l);
        }
    }
    flush(&mut out, &mut para);
    out
}

/// A setting's starting value in words ("On", "Off", the option's label), or None when it has none worth showing.
fn default_words(s: &Value) -> Option<String> {
    let d = s.get("default")?;
    match (s.get("type").and_then(|t| t.as_str()).unwrap_or(""), d) {
        ("switch", Value::Bool(b)) => Some(if *b { "On" } else { "Off" }.into()),
        ("select", Value::String(v)) => option_pairs(s).into_iter().find(|(k, _)| k == v).map(|(_, l)| l).or_else(|| (!v.is_empty()).then(|| v.clone())),
        ("number", Value::Number(n)) => Some(format!("{}{}", n, s.get("unit").and_then(|u| u.as_str()).map(|u| format!(" {}", u)).unwrap_or_default())),
        _ => None,
    }
}

/// One topic per settings section, listing each setting, its default and its description, made from the catalog.
pub fn settings_reference(catalog: &Value) -> Vec<Topic> {
    let rows = catalog.get("settings").and_then(|s| s.as_array()).cloned().unwrap_or_default();
    SECTIONS.iter().filter_map(|(id, label, _)| {
        let mine: Vec<&Value> = rows.iter().filter(|s| s.get("section").and_then(|x| x.as_str()) == Some(*id)).collect();
        if mine.is_empty() { return None; }
        let str_of = |s: &Value, k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut blocks = vec![Block::Para(format!("Every setting in Settings, {}. Search settings, or Find anything (Ctrl+K), opens one directly.", label))];
        let mut words = String::new();
        for s in &mine {
            let mut text = str_of(s, "description");
            if let Some(d) = default_words(s) { text = format!("{} Default: {}.", text.trim_end(), d); }
            if s.get("advanced").and_then(|a| a.as_bool()).unwrap_or(false) { text.push_str(" Under Advanced."); }
            blocks.push(Block::Item(Some(str_of(s, "label")), text.trim().to_string()));
            let was = str_of(s, "was");
            if !was.is_empty() { words.push_str(&was); words.push(' '); }
        }
        Some(Topic { id: format!("settings-{}", id), group: "Settings reference".into(), title: format!("{} settings", section_label(id)),
            words: words.trim().to_string(), blocks, see: vec!["settings".into()] })
    }).collect()
}

/// Every topic Help shows: the written ones, then the settings reference.
pub fn all_topics(catalog: &Value) -> Vec<Topic> {
    let mut t = parse(SOURCE);
    t.extend(settings_reference(catalog));
    t
}

/// The topics matching a search: every word must appear. Title matches come first, then file order.
pub fn matching<'a>(topics: &'a [Topic], query: &str) -> Vec<&'a Topic> {
    let q = query.trim().to_lowercase();
    if q.is_empty() { return topics.iter().collect(); }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut hits: Vec<(bool, &Topic)> = topics.iter().filter_map(|t| {
        let all = t.text();
        if !words.iter().all(|w| all.contains(w)) { return None; }
        let title = t.title.to_lowercase();
        Some((words.iter().all(|w| title.contains(w)), t))
    }).collect();
    hits.sort_by_key(|(in_title, _)| !*in_title);
    hits.into_iter().map(|(_, t)| t).collect()
}

/// The Help screen: search and topic list on the left, the open topic on the right.
pub struct Help {
    pub topics: Vec<Topic>,
    /// Id of the topic shown.
    pub at: String,
    pub query: String,
    scroll_top: bool,
}

impl Help {
    pub fn new(topics: Vec<Topic>) -> Self {
        let at = topics.first().map(|t| t.id.clone()).unwrap_or_default();
        Help { topics, at, query: String::new(), scroll_top: true }
    }
    /// Shows a topic by id, keeping the search. False (and nothing changes) when there is no such topic.
    pub fn open(&mut self, id: &str) -> bool {
        if !self.topics.iter().any(|t| t.id == id) { return false; }
        self.at = id.to_string();
        self.scroll_top = true;
        true
    }
    pub fn topic(&self) -> Option<&Topic> { self.topics.iter().find(|t| t.id == self.at).or(self.topics.first()) }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let t = crate::theme_of(ui.ctx());
        let mut go: Option<String> = None;
        let list_w = 248.0_f32.min(ui.available_width() * 0.4);
        let full = ui.available_rect_before_wrap();
        let left = egui::Rect::from_min_size(full.min, Vec2::new(list_w, full.height()));
        let right = egui::Rect::from_min_max(egui::pos2(left.max.x + SPACE[5], full.min.y), full.max);
        {
            ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
                search(ui, &mut self.query, "Search Help");
                ui.add_space(SPACE[2]);
                let hits = matching(&self.topics, &self.query);
                ScrollArea::vertical().id_salt("help-list").auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(SPACE[0]);
                    if hits.is_empty() { ui.label(RichText::new("No topics match. Try another word.").size(SMALL).color(t.muted)); }
                    let mut group = "";
                    for h in hits {
                        if h.group != group {
                            group = &h.group;
                            ui.add_space(SPACE[2]);
                            ui.label(strong(group, CAPTION).color(t.muted));
                            ui.add_space(SPACE[0]);
                        }
                        let on = h.id == self.at;
                        let g = ui.painter().layout(h.title.clone(), egui::FontId::proportional(BODY), if on { t.text } else { t.muted }, ui.available_width() - 2.0 * SPACE[2]);
                        let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), g.size().y + 2.0 * 6.0), Sense::click());
                        let fill = if on { t.surface2 } else if r.hovered() { t.surface2.gamma_multiply(0.6) } else { egui::Color32::TRANSPARENT };
                        ui.painter().rect_filled(rect, egui::CornerRadius::same(RADIUS_CONTROL), fill);
                        ui.painter().galley(egui::pos2(rect.left() + SPACE[2], rect.top() + 6.0), g, t.text);
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { go = Some(h.id.clone()); }
                    }
                });
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
                let Some(topic) = self.topic().cloned() else { return };
                let mut sa = ScrollArea::vertical().id_salt("help-topic").auto_shrink([false, false]);
                if self.scroll_top { sa = sa.vertical_scroll_offset(0.0); self.scroll_top = false; }
                sa.show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(680.0));
                    ui.label(RichText::new(&topic.group).size(CAPTION).color(t.muted));
                    ui.label(strong(&topic.title, TITLE).color(t.text));
                    ui.add_space(SPACE[3]);
                    for b in &topic.blocks {
                        match b {
                            Block::Para(p) => { ui.label(RichText::new(p).size(BODY).color(t.text)); ui.add_space(SPACE[2]); }
                            Block::Item(term, text) => {
                                Frame::new().inner_margin(Margin { left: SPACE[3] as i8, right: 0, top: 0, bottom: SPACE[1] as i8 }).show(ui, |ui| {
                                    // The term in the semibold face and its text after it, wrapping as one paragraph.
                                    let mut job = egui::text::LayoutJob::default();
                                    let plain = egui::TextFormat { font_id: egui::FontId::proportional(BODY), color: t.text, ..Default::default() };
                                    if let Some(term) = term {
                                        job.append(term, 0.0, egui::TextFormat { font_id: egui::FontId::new(BODY, egui::FontFamily::Name("strong".into())), ..plain.clone() });
                                        if !text.is_empty() { job.append(&format!(": {}", text), 0.0, plain); }
                                    } else {
                                        job.append(text, 0.0, plain);
                                    }
                                    ui.label(job);
                                });
                            }
                        }
                    }
                    let see: Vec<&Topic> = topic.see.iter().filter_map(|id| self.topics.iter().find(|x| &x.id == id)).collect();
                    if !see.is_empty() {
                        ui.add_space(SPACE[3]);
                        ui.label(strong("Related topics", SMALL).color(t.muted));
                        ui.add_space(SPACE[1]);
                        ui.horizontal_wrapped(|ui| {
                            for s in see { if button(ui, Kind::Secondary, None, &s.title).clicked() { go = Some(s.id.clone()); } }
                        });
                    }
                });
            });
        }
        ui.allocate_rect(full, Sense::hover());
        if let Some(id) = go { self.open(&id); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_help_reads_with_unique_ids_and_working_links() {
        let topics = all_topics(&crate::screens::catalog());
        assert!(topics.len() > 20, "{}", topics.len());
        let mut ids: Vec<&str> = topics.iter().map(|t| t.id.as_str()).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate topic ids");
        for t in &topics {
            assert!(!t.blocks.is_empty(), "{} has no text", t.id);
            assert!(!t.group.is_empty(), "{} has no group", t.id);
            for s in &t.see { assert!(topics.iter().any(|x| &x.id == s), "{} links to unknown topic {}", t.id, s); }
        }
        // The pages F1 opens Help for have their own topic.
        for page in ["chat", "files", "models", "lab", "tools", "routines", "plugins", "settings"] { assert!(topics.iter().any(|t| t.id == page), "no topic for page {}", page); }
    }

    #[test]
    fn help_follows_the_house_style() {
        // No emoji, no first person outside chat, no old product name: Help speaks as the software, to you.
        for t in parse(SOURCE) {
            let text = format!("{} {}", t.title, t.text());
            assert!(!text.chars().any(|c| matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF)), "emoji in {}", t.id);
            for w in [" i ", " i'm ", " i'll ", " my ", " me "] { assert!(!format!(" {} ", text).contains(w), "first person {:?} in {}", w, t.id); }
            assert!(!text.contains("replicant"), "Bob's wording in {}", t.id);
        }
    }

    #[test]
    fn parse_reads_groups_words_items_and_links() {
        let t = parse("<!-- note\nmore -->\n# G\n## One {#one}\nwords: alpha beta\nFirst line\nsecond line.\n\n- **Term**: says this\n- plain\nSee also: #two\n## Two\nText.");
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].id.as_str(), t[0].group.as_str(), t[0].words.as_str()), ("one", "G", "alpha beta"));
        assert_eq!(t[0].blocks, vec![Block::Para("First line second line.".into()), Block::Item(Some("Term".into()), "says this".into()), Block::Item(None, "plain".into())]);
        assert_eq!(t[0].see, vec!["two"]);
        assert_eq!(t[1].id, "two");
    }

    #[test]
    fn search_needs_every_word_and_puts_titles_first() {
        let topics = all_topics(&crate::screens::catalog());
        let hits = matching(&topics, "effort");
        assert_eq!(hits[0].id, "effort");
        assert!(matching(&topics, "effort zzzz").is_empty());
        // Old Bob names find the settings reference.
        assert!(matching(&topics, "thinking bubble").iter().any(|t| t.id == "settings-chat"));
    }

    #[test]
    fn the_settings_reference_lists_each_setting_with_its_default() {
        let r = settings_reference(&crate::screens::catalog());
        let tools = r.iter().find(|t| t.id == "settings-tools").expect("tools section");
        let web = tools.blocks.iter().find_map(|b| match b { Block::Item(Some(l), x) if l == "Web search" => Some(x.clone()), _ => None }).expect("web search row");
        assert!(web.ends_with("Default: Off."), "{}", web);
    }

    #[test]
    fn open_ignores_unknown_topics() {
        let mut h = Help::new(parse("# G\n## A {#a}\nx\n## B {#b}\ny"));
        assert_eq!(h.at, "a");
        assert!(h.open("b"));
        assert!(!h.open("nope"));
        assert_eq!(h.at, "b");
    }
}
