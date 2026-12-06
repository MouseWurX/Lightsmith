//! Reading a Mirage record without caring about every field it has.
//!
//! The record's exact shape is the engine's (see docs/handoffs/mirage-vision.md for one in full). These helpers read
//! the parts Lightsmith uses and ignore the rest, so a newer engine that adds fields keeps working.
use serde_json::Value;

/// One piece of text found in the picture, with its box on the 0 to 1000 scale when the engine gave one.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub bbox: Option<[u16; 4]>,
    pub score: Option<f32>,
}

fn bbox(v: &Value) -> Option<[u16; 4]> {
    let a = v.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut b = [0u16; 4];
    for (i, n) in a.iter().enumerate() {
        b[i] = n.as_f64()?.clamp(0.0, 1000.0) as u16;
    }
    Some(b)
}

/// The scene description, if the record has one.
pub fn description(record: &Value) -> Option<&str> {
    ["description", "scene", "caption"].iter().find_map(|k| match &record[*k] {
        Value::String(s) => Some(s.as_str()),
        v => v["description"].as_str(),
    })
}

/// Every text region, in the engine's order (top to bottom for a page).
pub fn texts(record: &Value) -> Vec<Text> {
    let list = ["text", "texts", "ocr"].iter().find_map(|k| record[*k].as_array().or_else(|| record[*k]["regions"].as_array()));
    let Some(list) = list else { return Vec::new() };
    list.iter()
        .filter_map(|t| {
            let text = t.as_str().or_else(|| t["text"].as_str())?.to_string();
            Some(Text { text, bbox: bbox(&t["bbox"]).or_else(|| bbox(&t["box"])), score: t["score"].as_f64().map(|s| s as f32) })
        })
        .collect()
}

/// All the text as lines, for a prompt or a log.
pub fn text_lines(record: &Value) -> String {
    texts(record).into_iter().map(|t| t.text).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_text_and_description() {
        let r = json!({"description": "a cockpit", "text": [{"text": "SHIELDS 87%", "bbox": [1, 2, 3, 2000], "score": 0.9}, {"text": "FUEL 42%"}]});
        assert_eq!(description(&r), Some("a cockpit"));
        let t = texts(&r);
        assert_eq!(t[0].bbox, Some([1, 2, 3, 1000]));
        assert_eq!(t[1].bbox, None);
        assert_eq!(text_lines(&r), "SHIELDS 87%\nFUEL 42%");
    }

    #[test]
    fn a_record_without_text_reads_as_empty() {
        assert!(texts(&json!({"objects": []})).is_empty());
        assert_eq!(description(&json!({})), None);
    }
}
