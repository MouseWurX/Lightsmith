//! Lightsmith's Help page. F1 opens it at the topic for the page in front; Find anything (Ctrl+K) lists every topic.
//! The topics are in `crates/ui/help.md`, plus a settings reference made from the settings catalog (`lightsmith_ui::help`).
use lightsmith_shell::{Ctx, Findable, Page, Slot};
use lightsmith_ui::help::{all_topics, Help};
use lightsmith_ui::screens::catalog;

pub const ID: &str = "help";

/// The topic shown when Help is asked about something it has no topic for.
pub const HOME: &str = "start";

pub struct HelpPage { pub screen: Help }

impl HelpPage {
    pub fn new() -> Self { HelpPage { screen: Help::new(all_topics(&catalog())) } }

    /// Opens the topic `id` with the search cleared, or the start topic when there is none by that id.
    pub fn open(&mut self, id: &str) {
        self.screen.query.clear();
        if !self.screen.open(id) { self.screen.open(HOME); }
    }
}

impl Default for HelpPage { fn default() -> Self { Self::new() } }

impl Page for HelpPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Help" }
    fn icon(&self) -> &'static str { "help" }
    fn words(&self) -> &'static str { "f1 guide manual how to documentation support" }
    fn slot(&self) -> Slot { Slot::Footer }
    fn finds(&self) -> Vec<Findable> {
        self.screen.topics.iter().map(|t| Findable { label: t.title.clone(), kind: "Help", words: format!("{} {}", t.words, t.group), key: t.id.clone() }).collect()
    }
    fn open_found(&mut self, key: &str, _cx: &mut Ctx) { self.open(key); }
    fn show(&mut self, ui: &mut egui::Ui, _cx: &mut Ctx) { self.screen.show(ui); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_topic_is_findable_and_unknown_topics_open_the_start() {
        let mut p = HelpPage::new();
        let f = p.finds();
        assert_eq!(f.len(), p.screen.topics.len());
        assert!(f.iter().any(|x| x.key == "effort" && x.kind == "Help"));
        p.screen.query = "zzz".into();
        p.open("effort");
        assert_eq!((p.screen.at.as_str(), p.screen.query.as_str()), ("effort", ""));
        p.open("a-plugin-page");
        assert_eq!(p.screen.at, HOME);
    }
}
