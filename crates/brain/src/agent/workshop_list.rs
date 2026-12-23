//! The advanced workshop's workflow list (workshop.js listWorkflows, the workshop_list tool): ComfyUI "Export (API)"
//! files in `inn/workshop`, each with what it makes, how many reference pictures it takes and whether it has a prompt
//! box. Offered while Settings, Advanced workshop is on. Running one (workshop_run) is not here.

use crate::js;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn workshop_dir(inn_dir: &Path) -> PathBuf {
    inn_dir.join("workshop")
}

fn title(n: &Value) -> String {
    js::string_or_empty(n.pointer("/_meta/title"))
}

fn text_key(n: &Value) -> Option<&'static str> {
    ["text", "prompt", "positive", "string", "text_g"].into_iter().find(|k| n.pointer(&format!("/inputs/{k}")).is_some_and(Value::is_string))
}

/// workshop.js promptNodes: whether the workflow has a prompt box (a node titled positive or prompt, or the first text
/// box that isn't the negative one).
fn has_prompt(wf: &Value) -> bool {
    let Some(o) = wf.as_object() else { return false };
    let nodes: Vec<&Value> = o.values().filter(|n| n.get("inputs").is_some_and(|i| js::truthy(Some(i)))).collect();
    let neg = |n: &Value| title(n).to_lowercase().contains("negative");
    let text_class = regex::Regex::new(r"(?i)CLIPTextEncode|TextEncode|PromptText|Text Multiline|String").unwrap();
    nodes.iter().any(|n| {
        let t = title(n).to_lowercase();
        (t.contains("positive") || t.contains("prompt")) && !neg(n) && text_key(n).is_some()
    }) || nodes.iter().any(|n| text_class.is_match(&js::string_or_empty(n.get("class_type"))) && text_key(n).is_some() && !neg(n))
}

/// workshop.js imageInputs: its Load Image nodes.
fn image_inputs(wf: &Value) -> usize {
    let re = regex::Regex::new(r"(?i)^LoadImage").unwrap();
    wf.as_object().into_iter().flatten().filter(|(_, n)| re.is_match(&js::string_or_empty(n.get("class_type"))) && n.pointer("/inputs/image").is_some()).count()
}

/// workshop.js outputKinds: what it saves.
fn output_kinds(wf: &Value) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    let mut add = |k| {
        if !kinds.contains(&k) {
            kinds.push(k);
        }
    };
    let pics = regex::Regex::new(r"(?i)SaveImage|PreviewImage").unwrap();
    let video = regex::Regex::new(r"(?i)VHS_VideoCombine|SaveVideo|SaveAnimated|SaveWEBM").unwrap();
    let audio = regex::Regex::new(r"(?i)SaveAudio").unwrap();
    for n in wf.as_object().into_iter().flatten().map(|(_, n)| n) {
        let c = js::string_or_empty(n.get("class_type"));
        if pics.is_match(&c) {
            add("pictures");
        }
        if video.is_match(&c) {
            add("video");
        }
        if audio.is_match(&c) {
            add("audio");
        }
    }
    kinds
}

/// One line per workflow, as workshop_list answers.
pub fn list(inn_dir: &Path) -> String {
    let dir = workshop_dir(inn_dir);
    let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.to_lowercase().ends_with(".json")).collect();
    names.sort();
    if names.is_empty() {
        return format!("No workflows yet. The user can put ComfyUI \"Export (API)\" files in {}.", js::ps(&dir));
    }
    names
        .iter()
        .map(|f| {
            let name = &f[..f.len() - 5];
            let Some(wf) = js::read_json_strict(&dir.join(f)) else { return format!("- {name}: can't use it (Can't read it (it isn't valid JSON).)") };
            if wf.get("nodes").is_some_and(|v| js::truthy(Some(v))) && wf.get("links").is_some_and(|v| js::truthy(Some(v))) {
                return format!("- {name}: can't use it (This is a normal save, not an API export. In ComfyUI use Workflow > Export (API).)");
            }
            let makes = output_kinds(&wf);
            let pics = image_inputs(&wf);
            format!(
                "- {name}: makes {}{}{}",
                if makes.is_empty() { "something".to_string() } else { makes.join(", ") },
                if pics > 0 { format!(", takes {pics} reference picture(s)") } else { String::new() },
                if has_prompt(&wf) { "" } else { ", no prompt box" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn workflows_are_listed_with_what_they_make() {
        let inn = std::env::temp_dir().join(format!("ls-workshop-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&inn);
        assert!(list(&inn).starts_with("No workflows yet."));
        let d = workshop_dir(&inn);
        std::fs::create_dir_all(&d).unwrap();
        let wf = json!({ "1": { "class_type": "CLIPTextEncode", "inputs": { "text": "a cat" }, "_meta": { "title": "positive" } }, "2": { "class_type": "LoadImage", "inputs": { "image": "x.png" } }, "3": { "class_type": "SaveImage", "inputs": {} } });
        std::fs::write(d.join("portrait.json"), wf.to_string()).unwrap();
        std::fs::write(d.join("saved.json"), json!({ "nodes": [1], "links": [1] }).to_string()).unwrap();
        std::fs::write(d.join("upscale.json"), json!({ "1": { "class_type": "SaveVideo", "inputs": {} } }).to_string()).unwrap();
        assert_eq!(
            list(&inn),
            "- portrait: makes pictures, takes 1 reference picture(s)\n- saved: can't use it (This is a normal save, not an API export. In ComfyUI use Workflow > Export (API).)\n- upscale: makes video, no prompt box"
        );
        let _ = std::fs::remove_dir_all(&inn);
    }
}
