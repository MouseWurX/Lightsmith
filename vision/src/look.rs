//! Reading a Mirage record without caring about every field it has.
//!
//! The record's exact shape is the engine's. Engine 4.2.2 on the desktop answered with the keys scene, objects, regions, text,
//! relations, events and reasoning, boxes on a 0 to 1000 grid per axis (docs/handoffs/mirage-vision.md). These
//! helpers read the parts Lightsmith uses and ignore the rest, so a newer engine that adds fields keeps working.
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
    ["scene", "description", "caption"].iter().find_map(|k| match &record[*k] {
        Value::String(s) => Some(s.as_str()),
        v => ["description", "caption", "summary", "text"].iter().find_map(|f| v[*f].as_str()),
    })
}

/// Every text region, in the engine's order (top to bottom for a page).
pub fn texts(record: &Value) -> Vec<Text> {
    // Text regions with boxes first; a plain string of text last.
    let has_text = |a: &&Vec<Value>| a.iter().any(|t| t.is_string() || t["text"].is_string());
    let list = ["regions", "text", "texts", "ocr"]
        .iter()
        .find_map(|k| record[*k].as_array().or_else(|| record[*k]["regions"].as_array()).filter(has_text));
    let Some(list) = list else {
        return match record["text"].as_str() {
            Some(s) => s.lines().filter(|l| !l.trim().is_empty()).map(|l| Text { text: l.to_string(), bbox: None, score: None }).collect(),
            None => Vec::new(),
        };
    };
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
    fn reads_the_engine_4_2_2_shape() {
        let r = json!({"scene": {"description": "dark blue, digital interface"}, "regions": [{"text": "FUEL 42%", "bbox": [10, 900, 120, 930]}], "text": "FUEL 42%", "objects": [], "relations": [], "events": [], "reasoning": ""});
        assert_eq!(description(&r), Some("dark blue, digital interface"));
        assert_eq!(texts(&r)[0].bbox, Some([10, 900, 120, 930]));
        let plain = json!({"scene": "white, screenshot", "regions": [{"label": "button"}], "text": "File Edit View\nSaved"});
        assert_eq!(description(&plain), Some("white, screenshot"));
        assert_eq!(text_lines(&plain), "File Edit View\nSaved");
    }

    #[test]
    fn a_record_without_text_reads_as_empty() {
        assert!(texts(&json!({"objects": []})).is_empty());
        assert_eq!(description(&json!({})), None);
    }
}
