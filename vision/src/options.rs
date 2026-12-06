//! What to ask the model for in one pass. Every field is optional: an empty `Options` asks for everything.
//!
//! The keys are the ones Cactus's `cactus_describe` reads (sections, fields, conf, mask_format, form). Language and
//! keywords travel beside them, as the engine takes them as their own arguments.
use serde_json::{json, Map, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// Parts of the record to make, such as "objects" or "text". Empty: all of them.
    pub sections: Vec<String>,
    /// Per-object fields, such as "bbox", "score" or "mask". Empty: the engine's default.
    pub fields: Vec<String>,
    /// Lowest score an object or text region needs to be kept.
    pub conf: Option<f32>,
    /// How masks come back, such as "polygons".
    pub mask_format: Option<String>,
    /// Small questions to answer from the picture (a choice, a bounded count, a short text, a box reference).
    pub form: Option<Value>,
    /// Language of the scene description, such as "en" or "de".
    pub language: Option<String>,
    /// Words to look for, one per line when sent.
    pub keywords: Vec<String>,
}

impl Options {
    /// Text only: what screen reading and a game HUD need, with nothing else made.
    pub fn text_only() -> Options {
        Options { sections: vec!["text".into()], ..Options::default() }
    }

    /// The JSON the engine reads (language and keywords left out; see [`Options::keywords_text`]).
    pub fn engine_json(&self) -> Value {
        let mut m = Map::new();
        if !self.sections.is_empty() {
            m.insert("sections".into(), json!(self.sections));
        }
        if !self.fields.is_empty() {
            m.insert("fields".into(), json!(self.fields));
        }
        if let Some(c) = self.conf {
            m.insert("conf".into(), json!(c));
        }
        if let Some(f) = &self.mask_format {
            m.insert("mask_format".into(), json!(f));
        }
        if let Some(f) = &self.form {
            m.insert("form".into(), f.clone());
        }
        Value::Object(m)
    }

    pub fn keywords_text(&self) -> Option<String> {
        if self.keywords.is_empty() { None } else { Some(self.keywords.join("\n")) }
    }

    /// The whole set as one JSON object, as it crosses the helper's pipe.
    pub fn to_wire(&self) -> Value {
        json!({ "options": self.engine_json(), "language": self.language, "keywords": self.keywords_text() })
    }

    pub fn from_wire(v: &Value) -> Options {
        let strings = |k: &str| -> Vec<String> {
            v["options"][k].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
        };
        let o = &v["options"];
        Options {
            sections: strings("sections"),
            fields: strings("fields"),
            conf: o["conf"].as_f64().map(|c| c as f32),
            mask_format: o["mask_format"].as_str().map(String::from),
            form: o.get("form").cloned(),
            language: v["language"].as_str().map(String::from),
            keywords: v["keywords"].as_str().map(|k| k.lines().map(String::from).collect()).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_options_ask_for_everything() {
        assert_eq!(Options::default().engine_json(), json!({}));
    }

    #[test]
    fn options_survive_the_pipe() {
        let o = Options {
            sections: vec!["text".into(), "objects".into()],
            fields: vec!["bbox".into()],
            conf: Some(0.5),
            mask_format: Some("polygons".into()),
            form: Some(json!({"ship_state": {"choice": ["docked", "flying"]}})),
            language: Some("en".into()),
            keywords: vec!["shields".into(), "fuel".into()],
        };
        assert_eq!(Options::from_wire(&o.to_wire()), o);
        assert_eq!(o.keywords_text().as_deref(), Some("shields\nfuel"));
    }
}
