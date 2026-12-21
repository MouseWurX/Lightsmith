//! The advanced workshop's workshop_run tool (brain-making.js runWorkshop, workshop.js runWorkflow): a ComfyUI workflow
//! from inn/workshop (an "Export (API)" file) with the prompt, a negative prompt, the reference pictures (its Load
//! Image nodes) and a fresh seed filled in, run on ComfyUI on this computer (127.0.0.1 only; the port can change), and
//! what it saved brought into the painter folder and the chat. The chat brain lets go of the card first.
//!
//! Reference pictures are found as the picture tools find them (making.rs pick_refs), and the eyes' description of
//! each is added to the prompt (withLooks).

use super::making::{self, Mk};
use super::workshop_list::workshop_dir;
use super::Built;
use crate::js;
use crate::painter_run::{local, split_http};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

fn port(cfg: &Value) -> u16 {
    let n = js::number(cfg.pointer("/workshop/port"));
    if n.is_finite() && n >= 1.0 && n <= 65535.0 { n as u16 } else { 8188 }
}

/// A workflow file's nodes.
struct Workflow {
    wf: Value,
}

/// workshop.js findWorkflow: by name, then by a name containing it. Err is the words for a missing or unusable one.
fn find(inn: &Path, name: &str) -> Result<Workflow, String> {
    let dir = workshop_dir(inn);
    let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.to_lowercase().ends_with(".json")).map(|f| f[..f.len() - 5].to_string()).collect();
    names.sort();
    let q = name.trim().to_lowercase();
    let hit = names.iter().find(|n| n.to_lowercase() == q).or_else(|| names.iter().find(|n| n.to_lowercase().contains(&q)));
    let Some(hit) = hit else {
        return Err(format!("There's no workshop workflow called {name}. I have: {}.", if names.is_empty() { "none yet".to_string() } else { names.join(", ") }));
    };
    let Some(wf) = js::read_json_strict(&dir.join(format!("{hit}.json"))) else { return Err(format!("{hit}: Can't read it (it isn't valid JSON).")) };
    if js::truthy(wf.get("nodes")) && js::truthy(wf.get("links")) {
        return Err(format!("{hit}: This is a normal save, not an API export. In ComfyUI use Workflow > Export (API)."));
    }
    Ok(Workflow { wf })
}

fn title(n: &Value) -> String {
    js::string_or_empty(n.pointer("/_meta/title")).to_lowercase()
}

fn text_key(n: &Value) -> Option<&'static str> {
    ["text", "prompt", "positive", "string", "text_g"].into_iter().find(|k| n.pointer(&format!("/inputs/{k}")).is_some_and(Value::is_string))
}

/// workshop.js promptNodes: (positive, negative) as (node id, input key).
fn prompt_nodes(wf: &Value) -> (Option<(String, &'static str)>, Option<(String, &'static str)>) {
    let text_class = regex::Regex::new(r"(?i)CLIPTextEncode|TextEncode|PromptText|Text Multiline|String").unwrap();
    let nodes: Vec<(&String, &Value)> = wf.as_object().into_iter().flatten().filter(|(_, n)| js::truthy(n.get("inputs"))).collect();
    let neg = |n: &Value| title(n).contains("negative");
    let pos = nodes
        .iter()
        .find(|(_, n)| (title(n).contains("positive") || title(n).contains("prompt")) && !neg(n) && text_key(n).is_some())
        .or_else(|| nodes.iter().find(|(_, n)| text_class.is_match(&js::string_or_empty(n.get("class_type"))) && text_key(n).is_some() && !neg(n)));
    let negative = nodes.iter().find(|(_, n)| neg(n) && text_key(n).is_some());
    let pick = |x: Option<&(&String, &Value)>| x.and_then(|(id, n)| text_key(n).map(|k| ((*id).clone(), k)));
    (pick(pos), pick(negative))
}

/// The files a finished job saved: (filename, subfolder, type, kind).
fn outputs_of(outputs: &Value) -> Vec<(String, String, String, &'static str)> {
    let all: Vec<&Value> = outputs.as_object().into_iter().flatten().map(|(_, o)| o).collect();
    let mut files = Vec::new();
    let vid = regex::Regex::new(r"(?i)\.(webm|mp4|gif)$").unwrap();
    for o in &all {
        for (key, kind) in [("images", ""), ("gifs", "video"), ("videos", "video"), ("audio", "audio")] {
            for f in o.get(key).and_then(Value::as_array).into_iter().flatten() {
                let name = js::string_or_empty(f.get("filename"));
                let kind = if kind.is_empty() { if vid.is_match(&name) { "video" } else { "image" } } else { kind };
                let ty = js::string_or_empty(f.get("type"));
                if ty != "temp" || all.len() == 1 {
                    files.push((name, js::string_or_empty(f.get("subfolder")), ty, kind));
                }
            }
        }
    }
    files
}

/// A multipart upload of one picture to ComfyUI (POST /upload/image): the name it was stored under.
fn upload(port: u16, file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let boundary = format!("----lightsmith{}", js::string(Some(&json!(js::now_ms() as u64))));
    let fname = format!("bob-{}", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n", fname.replace('"', "")).into_bytes();
    body.extend_from_slice(&bytes);
    body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n--{boundary}--\r\n").as_bytes());
    let addr = format!("127.0.0.1:{port}");
    let send = || -> Option<(u16, Vec<u8>)> {
        let mut s = std::net::TcpStream::connect_timeout(&addr.parse().ok()?, Duration::from_secs(5)).ok()?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
        s.write_all(format!("POST /upload/image HTTP/1.1\r\nHost: {addr}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).ok()?;
        s.write_all(&body).ok()?;
        let mut got = Vec::new();
        let _ = s.read_to_end(&mut got);
        split_http(&got)
    };
    match send() {
        Some((200..=299, b)) => Ok(js::string_or_empty(serde_json::from_slice::<Value>(&b).unwrap_or(Value::Null).get("name"))),
        Some((st, _)) => Err(format!("ComfyUI wouldn't take the reference picture ({st}).")),
        None => Err("ComfyUI wouldn't take the reference picture (fetch failed).".into()),
    }
}

/// workshop_run { workflow, prompt, negative, reference }.
pub fn run(mk: &Mk, args: &Value) -> Built<Result<String, String>> {
    let refs = match making::pick_refs(mk.env, args.get("reference"))? {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let workflow = js::string_or_empty(args.get("workflow"));
    (mk.emit)(json!({ "type": "announce", "text": format!("Stepping out of the GPU and running the \"{workflow}\" workflow in ComfyUI.") }));
    let unloaded = (mk.free_card)();
    (mk.state)("painting", &format!("Workshop: {workflow}"));
    (mk.log)("workshop", &format!("unloaded {}; ComfyUI {workflow}", if unloaded.is_empty() { "nothing".to_string() } else { unloaded.join(", ") }));
    let made = run_workflow(mk, &workflow, args, &refs);
    let made = match made {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    for (file, name, kind) in &made {
        (mk.emit)(json!({ "type": kind, "url": format!("/images/{}", crate::files::encode_uri_component(name)), "file": file }));
    }
    (mk.state)("thinking", "");
    Ok(Ok(format!("The workshop made {} file(s): {}. The user can see them in the chat.", made.len(), made.iter().map(|(f, _, _)| f.as_str()).collect::<Vec<_>>().join(", "))))
}

/// workshop.js runWorkflow: [(file, name, kind)] saved in the painter folder.
fn run_workflow(mk: &Mk, name: &str, args: &Value, refs: &[making::Ref]) -> Result<Vec<(String, String, &'static str)>, String> {
    let cfg = &mk.env.cfg;
    if cfg.pointer("/workshop/enabled") != Some(&Value::Bool(true)) {
        return Err("ComfyUI workflows are switched off (Models and settings, Settings).".into());
    }
    let w = find(&mk.env.home.inn_dir, name)?;
    let mut wf = w.wf;
    let port = port(cfg);
    let addr = format!("127.0.0.1:{port}");
    if local(&addr, "GET", "/system_stats", None, Duration::from_secs(3)).is_none() {
        return Err(format!("ComfyUI isn't running on this replicant matrix (port {port}). Start it in Pinokio, then ask me again."));
    }
    let (pos, neg) = prompt_nodes(&wf);
    let prompt = js::string_or_empty(args.get("prompt"));
    if !prompt.is_empty() {
        if let Some((id, k)) = pos {
            wf[&id]["inputs"][k] = json!(js::slice(&making::with_looks(&prompt, refs), 4000));
        }
    }
    let negative = js::string_or_empty(args.get("negative"));
    if !negative.is_empty() {
        if let Some((id, k)) = neg {
            wf[&id]["inputs"][k] = json!(js::slice(&negative, 2000));
        }
    }
    let re = regex::Regex::new(r"(?i)^LoadImage").unwrap();
    let slots: Vec<String> = wf.as_object().into_iter().flatten().filter(|(_, n)| re.is_match(&js::string_or_empty(n.get("class_type"))) && n.pointer("/inputs/image").is_some()).map(|(id, _)| id.clone()).collect();
    for (i, id) in slots.iter().enumerate() {
        if let Some(r) = refs.get(i) {
            wf[id]["inputs"]["image"] = json!(upload(port, Path::new(&r.path))?);
        }
    }
    if let Some(o) = wf.as_object_mut() {
        for n in o.values_mut() {
            for k in ["seed", "noise_seed"] {
                if n.pointer(&format!("/inputs/{k}")).is_some_and(Value::is_number) {
                    let r = crate::agent::live::random_bytes(4).iter().fold(0u32, |a, b| (a << 8) | u32::from(*b)) & 0x7fff_ffff;
                    n["inputs"][k] = json!(r);
                }
            }
        }
    }
    let body = serde_json::to_vec(&json!({ "prompt": wf, "client_id": "bob" })).unwrap_or_default();
    let (st, answer) = local(&addr, "POST", "/prompt", Some(&body), Duration::from_secs(5)).ok_or_else(|| "ComfyUI refused the job (fetch failed).".to_string())?;
    if !(200..300).contains(&st) {
        return Err(format!("ComfyUI refused the job ({st}): {}", js::slice(&String::from_utf8_lossy(&answer), 300)));
    }
    let id = js::string_or_empty(serde_json::from_slice::<Value>(&answer).unwrap_or(Value::Null).get("prompt_id"));
    let t0 = Instant::now();
    let limit = js::number(cfg.pointer("/workshop/timeoutSeconds"));
    let limit = Duration::from_secs(if limit.is_finite() && limit > 0.0 { limit as u64 } else { 1800 });
    let mut outputs = None;
    while t0.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(1500));
        if mk.stop.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = local(&addr, "POST", "/interrupt", None, Duration::from_secs(5));
            return Err("Stopped.".into());
        }
        (mk.state)("painting", &format!("Workshop: {name} ({} s)", t0.elapsed().as_secs()));
        let Some((_, h)) = local(&addr, "GET", &format!("/history/{id}"), None, Duration::from_secs(5)) else { continue };
        let h: Value = serde_json::from_slice(&h).unwrap_or(Value::Null);
        let entry = &h[&id];
        if entry.pointer("/status/status_str").and_then(Value::as_str) == Some("error") {
            let msg = entry.pointer("/status/messages").and_then(Value::as_array).into_iter().flatten().find(|m| m[0] == "execution_error").map(|m| m[1].clone());
            return Err(format!("ComfyUI hit an error{}.", msg.map(|m| format!(" in {}: {}", js::string_or_empty(m.get("node_type")), js::slice(&js::string(m.get("exception_message")), 200))).unwrap_or_default()));
        }
        let done = entry.pointer("/status/completed") == Some(&Value::Bool(true));
        let some = entry.get("outputs").and_then(Value::as_object).is_some_and(|o| !o.is_empty()) && entry.pointer("/status/status_str").and_then(Value::as_str) == Some("success");
        if done || some {
            outputs = Some(entry.get("outputs").cloned().unwrap_or(Value::Null));
            break;
        }
    }
    let Some(outputs) = outputs else { return Err("ComfyUI didn't finish in time.".into()) };
    let dir = js::string_or_empty(cfg.get("painterDir"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut made = Vec::new();
    for (filename, sub, ty, kind) in outputs_of(&outputs).into_iter().take(12) {
        let enc = crate::files::encode_uri_component;
        let path = format!("/view?filename={}&subfolder={}&type={}", enc(&filename), enc(&sub), enc(if ty.is_empty() { "output" } else { &ty }));
        let Some((_, buf)) = local(&addr, "GET", &path, None, Duration::from_secs(5)) else { return Err("ComfyUI didn't hand back what it made.".into()) };
        let ext = Path::new(&filename).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_else(|| ".png".into());
        let ext: String = ext.chars().filter(|c| *c == '.' || c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
        let nm = format!("{}-{}{ext}", js::slice(&js::iso_time(mk.now as f64), 10), js::slice(&(mk.rand)(), 8));
        let file = Path::new(&dir).join(&nm);
        std::fs::write(&file, buf).map_err(|e| e.to_string())?;
        made.push((js::ps(&file), nm, kind));
    }
    if made.is_empty() {
        return Err("The workflow ran but saved nothing. It needs a Save Image, Save Video or Save Audio node.".into());
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_boxes_and_outputs_are_found() {
        let wf = json!({ "1": { "class_type": "CLIPTextEncode", "inputs": { "text": "a" }, "_meta": { "title": "Negative" } }, "2": { "class_type": "CLIPTextEncode", "inputs": { "text": "b" } } });
        let (p, n) = prompt_nodes(&wf);
        assert_eq!(p, Some(("2".into(), "text")));
        assert_eq!(n, Some(("1".into(), "text")));
        let out = json!({ "9": { "images": [{ "filename": "a.png", "subfolder": "", "type": "output" }, { "filename": "b.webm", "type": "output" }] }, "10": { "images": [{ "filename": "t.png", "type": "temp" }] } });
        let f = outputs_of(&out);
        assert_eq!(f.iter().map(|x| (x.0.as_str(), x.3)).collect::<Vec<_>>(), vec![("a.png", "image"), ("b.webm", "video")]);
    }
}
