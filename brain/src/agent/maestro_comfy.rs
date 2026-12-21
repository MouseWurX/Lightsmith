// Pictures and clips made by another program on this computer: Maestro (Wan2GP; maestro.js maestroMake and
// brain-making.js viaMaestro) and a ComfyUI workflow (brain-making.js makeImage's ComfyUI part).
//
// Both are servers on this computer. The chat brain lets go of the graphics card first, the job is handed over and
// followed until its files are ready, and each file is copied into the painter's folder, so it stays with the rest of
// what the app made. Stop cancels the job (Maestro) or stops waiting (ComfyUI).
//
// Difference from Bob: ComfyUI must be on this computer too (127.0.0.1 or localhost), as Maestro must. Bob sent the
// workflow to any address set; Lightsmith sends nothing off the computer. Unproven in our lab, as we have yet to test,
// against a real Maestro or ComfyUI: tests/maestro_comfy.rs runs both against stand-in servers.

use super::making::{emit_made_pub, Made, Mk};
use crate::js::{self, truthy};
use crate::painter_run;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long a connection to either server may take to open. Once open, an answer may take as long as it takes.
const CONNECT: Duration = Duration::from_secs(10);

/// "host:port" of a server address on this computer, or None.
fn loopback(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("http://")?;
    let host = rest.split('/').next().unwrap_or("");
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) => (n, p.parse::<u16>().ok()?),
        None => (host, 80),
    };
    matches!(name, "127.0.0.1" | "localhost" | "[::1]").then(|| if name == "[::1]" { format!("[::1]:{port}") } else { format!("127.0.0.1:{port}") })
}

fn get_json(addr: &str, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value, String), String> {
    let b = body.map(|v| serde_json::to_vec(v).unwrap_or_default());
    let (status, raw) = painter_run::local(addr, method, path, b.as_deref(), CONNECT).ok_or_else(|| "fetch failed".to_string())?;
    let text = String::from_utf8_lossy(&raw).to_string();
    let v = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    Ok((status, v, text))
}

fn wait(mk: &Mk, d: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < d {
        if mk.stop.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !mk.stop.load(Ordering::SeqCst)
}

fn painter_dir(mk: &Mk) -> PathBuf {
    PathBuf::from(js::string_or_empty(mk.env.cfg.get("painterDir")))
}

fn ext_or(name: &str, dflt: &str) -> String {
    Path::new(name).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_else(|| dflt.to_string())
}

/// A random whole number below 2^31 (Math.floor(Math.random() * 2 ** 31)), from the chat's random ids.
fn seed(mk: &Mk) -> u64 {
    u64::from_str_radix(&(mk.rand)().chars().filter(char::is_ascii_hexdigit).take(8).collect::<String>(), 16).unwrap_or(0) & 0x7fff_ffff
}

// ---------------------------------------------------------------- Maestro

/// maestro.js maestroUrl: Maestro must be on this computer.
fn maestro_addr(cfg: &Value) -> Result<String, String> {
    let u = js::at(cfg, &["maestro", "url"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "http://127.0.0.1:42003".into());
    loopback(&u).ok_or_else(|| "Maestro has to be on this computer.".to_string())
}

fn maestro_call(addr: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let (status, v, text) = get_json(addr, method, path, body)?;
    if !(200..300).contains(&status) {
        let why = v.get("detail").or_else(|| v.get("error")).filter(|x| truthy(Some(x))).map(|x| js::string(Some(x))).unwrap_or(text);
        return Err(format!("Maestro said {status}: {}", js::slice(&why, 200)));
    }
    Ok(v)
}

/// brain-making.js viaMaestro: a picture ("image") or a clip ("video") made by Maestro.
pub fn via_maestro(mk: &Mk, kind: &str, args: &Value) -> Result<Made, String> {
    let cfg = &mk.env.cfg;
    if !js::at(cfg, &["maestro", "enabled"]).is_some_and(|v| truthy(Some(v))) {
        return Err("Maestro is switched off. I paint and film myself.".into());
    }
    let video = kind == "video";
    let model = js::at(cfg, &["maestro", kind]).map(|v| js::string(Some(v))).unwrap_or_default();
    (mk.emit)(json!({ "type": "announce", "text": format!("Stepping out of the GPU and handing this to Maestro ({model}). {} If Maestro hasn't used this model before, it downloads it first.", if video { "Clips take a few minutes." } else { "Should be quick." }) }));
    let unloaded = (mk.free_card)();
    (mk.state)("painting", if video { "Maestro is filming" } else { "Maestro is painting" });
    (mk.log)(kind, &format!("unloaded {}; Maestro {model}", if unloaded.is_empty() { "nothing".to_string() } else { unloaded.join(", ") }));
    let addr = maestro_addr(cfg)?;
    let fps = js::at(cfg, &["maestro", "fps"]).map(|v| js::number(Some(v))).filter(|n| *n > 0.0).unwrap_or(24.0);
    let num = |k: &str| args.get(k).map(|v| js::number(Some(v))).filter(|n| n.is_finite() && *n > 0.0);
    let w = (num("width").unwrap_or(if video { 864.0 } else { 1024.0 }) / 16.0).round() * 16.0;
    let h = (num("height").unwrap_or(if video { 480.0 } else { 1024.0 }) / 16.0).round() * 16.0;
    let mut body = json!({
        "model_type": model, "prompt": js::slice(&js::string(args.get("prompt")), 2000), "resolution": format!("{}x{}", w as i64, h as i64),
        "seed": seed(mk), "_queue_mode": "now", "_client_submission_id": format!("lightsmith-{}", (mk.rand)()),
    });
    if video {
        body["video_length"] = json!(((num("seconds").unwrap_or(3.0) * fps).round() + 1.0).clamp(17.0, 241.0) as i64);
    } else {
        body["image_mode"] = json!(1);
        body["generation_mode"] = json!("image");
    }
    let sub = maestro_call(&addr, "POST", "/api/v1/generate", Some(&body))?;
    let job = sub.get("job_id").or_else(|| sub.get("id")).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).ok_or("Maestro didn't give me a job number.")?;
    let enc = crate::files::encode_uri_component(&job);
    let cancel = || {
        let _ = maestro_call(&addr, "POST", &format!("/api/v1/cancel/{enc}"), None);
    };
    let deadline = Instant::now() + Duration::from_secs(js::at(cfg, &["maestro", "timeoutSeconds"]).map(|v| js::number(Some(v))).filter(|n| *n > 0.0).unwrap_or(3600.0) as u64);
    while Instant::now() < deadline {
        if !wait(mk, Duration::from_secs(2)) {
            cancel();
            return Err("Stopped.".into());
        }
        let st = match maestro_call(&addr, "GET", &format!("/api/v1/status/{enc}"), None) {
            Ok(s) => s,
            Err(e) if e.contains("404") => continue,
            Err(e) => return Err(e),
        };
        let step = match (st.get("step").filter(|v| truthy(Some(v))), st.get("total_steps").filter(|v| truthy(Some(v)))) {
            (Some(a), Some(b)) => format!(" {}/{}", js::string(Some(a)), js::string(Some(b))),
            _ => match st.get("progress").filter(|v| !v.is_null()).map(|v| js::number(Some(v))) {
                Some(p) => format!(" {}%", (p * if p <= 1.0 { 100.0 } else { 1.0 }).round() as i64),
                None => String::new(),
            },
        };
        let phase = st.get("phase").or_else(|| st.get("status")).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "working".into());
        (mk.state)("painting", &format!("Maestro: {phase}{step}"));
        let status = js::string_or_empty(st.get("status")).to_lowercase();
        if ["error", "fail", "cancel"].iter().any(|w| status.contains(w)) || truthy(st.get("error")) {
            let why = st.get("error").or_else(|| st.get("message")).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or(status.clone());
            return Err(format!("Maestro couldn't finish: {why}{}", if truthy(st.get("oom_info")) { " (out of graphics memory)" } else { "" }));
        }
        let files: Vec<String> = js::concat_list(st.get("output_files")).iter().filter_map(|f| match f {
            Value::String(s) => Some(s.clone()),
            Value::Object(_) => f.get("path").or_else(|| f.get("file")).or_else(|| f.get("name")).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))),
            _ => None,
        }).filter(|s| !s.is_empty()).collect();
        if ["done", "complete", "finish", "success"].iter().any(|w| status.contains(w)) && !files.is_empty() {
            let mut made = Vec::new();
            for f in &files {
                made.push(collect(mk, &addr, f)?);
            }
            for (file, name, is_video) in &made {
                emit_made_pub(mk, json!({ "type": if *is_video { "video" } else { "image" }, "url": format!("/images/{}", crate::files::encode_uri_component(name)), "file": file })).map_err(|e| e.0)?;
            }
            (mk.state)("thinking", "");
            return Ok(Made::Done(Ok(format!("Maestro made {} file(s), saved as {}. The user can see it in the chat.", made.len(), made.iter().map(|m| m.0.clone()).collect::<Vec<_>>().join(", ")))));
        }
    }
    Err("Maestro took too long.".into())
}

/// maestro.js collect: a finished file fetched from Maestro into the painter's folder (or copied from its outputs
/// folder when Maestro won't hand it over). (full path, name, is a clip)
fn collect(mk: &Mk, addr: &str, f: &str) -> Result<(String, String, bool), String> {
    let base = Path::new(f).file_name().map(|b| b.to_string_lossy().to_string()).unwrap_or_else(|| f.to_string());
    let ext = ext_or(&base, ".mp4");
    let day = super::run_tools::ymd(mk.now);
    let name = format!("{day}-maestro-{}{ext}", js::slice(&(mk.rand)(), 8));
    let dest = painter_dir(mk).join(&name);
    let _ = std::fs::create_dir_all(painter_dir(mk));
    let got = painter_run::local(addr, "GET", &format!("/api/v1/file/{}", crate::files::encode_uri_component(&base)), None, CONNECT);
    match got {
        Some((s, body)) if (200..300).contains(&s) => std::fs::write(&dest, body).map_err(|e| e.to_string())?,
        other => {
            let outputs = js::at(&mk.env.cfg, &["maestro", "outputsDir"]).filter(|v| truthy(Some(v))).map(|v| Path::new(&js::string(Some(v))).join(&base));
            let local = std::iter::once(PathBuf::from(f)).chain(outputs).find(|p| js::is_abs(&js::ps(p)) && p.exists());
            let Some(local) = local else { return Err(format!("Maestro says it made {base}, but I couldn't fetch it ({}).", other.map_or("no answer".to_string(), |(s, _)| s.to_string()))) };
            std::fs::copy(&local, &dest).map_err(|e| e.to_string())?;
        }
    }
    let video = [".mp4", ".webm", ".mov", ".mkv", ".avi"].contains(&ext.as_str());
    Ok((js::ps(&dest), name, video))
}

// ---------------------------------------------------------------- ComfyUI

/// Is a ComfyUI workflow set up (comfy.url and a workflow file that is there)?
pub fn comfy_ready(cfg: &Value) -> bool {
    let c = cfg.get("comfy").cloned().unwrap_or(json!({}));
    let wf = js::string_or_empty(c.get("workflowFile"));
    truthy(c.get("url")) && !wf.is_empty() && Path::new(&wf).exists()
}

/// The workflow with the prompt, fresh seeds and the size put in. Err is what Node throws.
pub fn fill_workflow(wf: &mut Value, prompt_node: Option<&str>, prompt: &str, width: Option<f64>, height: Option<f64>, seed: &mut dyn FnMut() -> u64) -> Result<(), String> {
    let id = match prompt_node.filter(|s| !s.is_empty()) {
        Some(id) => Some(id.to_string()).filter(|id| wf.get(id).is_some_and(Value::is_object)),
        None => wf.as_object().and_then(|o| o.iter().find(|(_, n)| n["class_type"] == "CLIPTextEncode").map(|(k, _)| k.clone())),
    };
    let Some(id) = id else { return Err("The ComfyUI workflow has no prompt node I can find.".into()) };
    if !wf[&id]["inputs"].is_object() {
        return Err("Cannot set properties of undefined (setting 'text')".into());
    }
    wf[&id]["inputs"]["text"] = json!(prompt);
    let size = |n: f64| ((n / 64.0).round() * 64.0).clamp(256.0, 2048.0) as i64;
    let latent = regex::Regex::new(r"(?i)EmptyLatentImage|EmptySD3LatentImage|EmptyFlux").unwrap();
    if let Some(o) = wf.as_object_mut() {
        for (_, n) in o.iter_mut() {
            let class = js::string_or_empty(n.get("class_type"));
            let Some(inputs) = n.get_mut("inputs").and_then(Value::as_object_mut) else { continue };
            for k in ["seed", "noise_seed"] {
                if inputs.get(k).is_some_and(Value::is_number) {
                    inputs.insert(k.into(), json!(seed()));
                }
            }
            if latent.is_match(&class) {
                if let Some(w) = width.filter(|w| *w != 0.0 && w.is_finite()) {
                    inputs.insert("width".into(), json!(size(w)));
                }
                if let Some(h) = height.filter(|h| *h != 0.0 && h.is_finite()) {
                    inputs.insert("height".into(), json!(size(h)));
                }
            }
        }
    }
    Ok(())
}

/// brain-making.js makeImage through a ComfyUI workflow.
pub fn via_comfy(mk: &Mk, prompt: &str, width: Option<f64>, height: Option<f64>) -> Result<Made, String> {
    let cfg = &mk.env.cfg;
    let c = cfg.get("comfy").cloned().unwrap_or(json!({}));
    let raw = std::fs::read_to_string(js::string_or_empty(c.get("workflowFile"))).map_err(|e| e.to_string())?;
    let mut wf: Value = serde_json::from_str(&raw).map_err(|e| format!("The ComfyUI workflow file isn't JSON: {e}"))?;
    let node = c.get("promptNodeId").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)));
    fill_workflow(&mut wf, node.as_deref(), prompt, width, height, &mut || seed(mk))?;
    let url = js::string_or_empty(c.get("url"));
    let Some(addr) = loopback(&url) else { return Err("ComfyUI has to be on this computer (an address starting http://127.0.0.1 or http://localhost).".into()) };
    (mk.emit)(json!({ "type": "announce", "text": "Freeing the graphics card so the picture can be made. It takes about half a minute." }));
    let unloaded = (mk.free_card)();
    (mk.state)("painting", "Painting");
    (mk.log)("image", &format!("unloaded {}; painting", if unloaded.is_empty() { "nothing".to_string() } else { unloaded.join(", ") }));
    let (status, q, text) = get_json(&addr, "POST", "/prompt", Some(&json!({ "prompt": wf, "client_id": "lightsmith" })))?;
    if !(200..300).contains(&status) {
        return Err(format!("ComfyUI refused the job ({status}): {}", js::slice(&text, 300)));
    }
    let id = js::string_or_empty(q.get("prompt_id"));
    let deadline = Instant::now() + Duration::from_secs(c.get("timeoutSeconds").map(|v| js::number(Some(v))).filter(|n| *n > 0.0).unwrap_or(300.0) as u64);
    let mut images: Vec<Value> = Vec::new();
    while Instant::now() < deadline {
        if !wait(mk, Duration::from_millis(1500)) {
            return Err("Stopped.".into());
        }
        let (_, h, _) = get_json(&addr, "GET", &format!("/history/{id}"), None)?;
        let entry = &h[&id];
        if entry.pointer("/status/status_str") == Some(&json!("error")) {
            return Err("ComfyUI hit an error while painting.".into());
        }
        if let Some(outs) = entry.get("outputs").and_then(Value::as_object) {
            images = outs.values().flat_map(|o| o.get("images").and_then(Value::as_array).cloned().unwrap_or_default()).collect();
            if !images.is_empty() {
                break;
            }
        }
    }
    if images.is_empty() {
        return Err("ComfyUI didn't finish in time.".into());
    }
    let dir = painter_dir(mk);
    let _ = std::fs::create_dir_all(&dir);
    let mut saved = Vec::new();
    for img in &images {
        let enc = |k: &str, d: &str| crate::files::encode_uri_component(&img.get(k).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| d.to_string()));
        let path = format!("/view?filename={}&subfolder={}&type={}", enc("filename", ""), enc("subfolder", ""), enc("type", "output"));
        let Some((_, buf)) = painter_run::local(&addr, "GET", &path, None, CONNECT) else { return Err("fetch failed".into()) };
        let name = format!("{}-{}{}", super::run_tools::ymd(mk.now), js::slice(&(mk.rand)(), 8), ext_or(&js::string_or_empty(img.get("filename")), ".png"));
        std::fs::write(dir.join(&name), buf).map_err(|e| e.to_string())?;
        emit_made_pub(mk, json!({ "type": "image", "url": format!("/images/{}", crate::files::encode_uri_component(&name)), "file": js::ps(&dir.join(&name)) })).map_err(|e| e.0)?;
        saved.push(name);
    }
    (mk.state)("thinking", "");
    Ok(Made::Done(Ok(format!("Painted {} picture(s), saved in {}: {}. The user can see it in the chat.", saved.len(), js::ps(&dir), saved.join(", ")))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    /// A stand-in server on this computer: each request (method and path, body) is answered by `answer`.
    fn serve(answer: impl Fn(&str, &str) -> (u16, Vec<u8>) + Send + 'static) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { break };
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let req = line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                log.lock().unwrap().push(format!("{req} {}", String::from_utf8_lossy(&body)));
                let (status, out) = answer(&req, &String::from_utf8_lossy(&body));
                let _ = c.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len()).as_bytes());
                let _ = c.write_all(&out);
            }
        });
        (addr, asked)
    }

    fn with_mk(cfg: Value, f: impl FnOnce(&Mk, &std::cell::RefCell<Vec<Value>>)) {
        let env = super::super::Env { cfg, home: crate::Home::new(PathBuf::from("/none/config.json"), None, &json!({})), os: super::super::Os::Linux, home_dir: "/home/me".into(), ram_total: 0, ram_free: 0, can: Default::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |e: Value| events.borrow_mut().push(e);
        let none = std::collections::BTreeMap::new();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let painted = std::cell::RefCell::new(super::super::making::Painted::default());
        let mk = Mk {
            env: &env, way: painter_run::Way { outside: &crate::outside::Real, env: &none }, emit: &emit, state: &|_, _| {}, free_card: &|| vec!["qwen".into()],
            stop: &stop, now: 1_800_000_000_000, rand: &|| "0badc0de1234".into(), log: &|_, _| {}, session: "main", turn_text: "", painted: &painted,
            retry_wait: Duration::from_millis(1), pics: Vec::new(), wants_edit: false, edit_from: None,
        };
        f(&mk, &events);
    }

    #[test]
    fn comfy_paints_through_the_workflow() {
        let dir = std::env::temp_dir().join(format!("ls-comfy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wf = dir.join("wf.json");
        std::fs::write(&wf, r#"{"6":{"class_type":"CLIPTextEncode","inputs":{"text":""}},"3":{"class_type":"KSampler","inputs":{"seed":5}}}"#).unwrap();
        let (addr, asked) = serve(|req, _| match req {
            "POST /prompt" => (200, br#"{"prompt_id":"p1"}"#.to_vec()),
            "GET /history/p1" => (200, br#"{"p1":{"outputs":{"9":{"images":[{"filename":"ComfyUI_0001.png","subfolder":"","type":"output"}]}}}}"#.to_vec()),
            r if r.starts_with("GET /view?") => (200, b"PNGDATA".to_vec()),
            _ => (404, Vec::new()),
        });
        let cfg = json!({ "dataDir": js::ps(&dir), "painterDir": js::ps(&dir.join("made")), "comfy": { "url": format!("http://{addr}"), "workflowFile": js::ps(&wf) } });
        assert!(comfy_ready(&cfg));
        with_mk(cfg, |mk, events| {
            let Made::Done(Ok(t)) = via_comfy(mk, "a fox", None, None).unwrap() else { panic!("not done") };
            assert!(t.starts_with("Painted 1 picture(s), saved in "), "{t}");
            let ev = events.borrow();
            let img = ev.iter().find(|e| e["type"] == "image").expect("an image event");
            assert_eq!(std::fs::read(img["file"].as_str().unwrap()).unwrap(), b"PNGDATA");
        });
        let asked = asked.lock().unwrap().clone();
        assert!(asked[0].starts_with("POST /prompt ") && asked[0].contains(r#""text":"a fox""#) && asked[0].contains(r#""seed":195936478"#), "{asked:?}");
        assert!(asked.iter().any(|a| a.starts_with("GET /view?filename=ComfyUI_0001.png&subfolder=&type=output")), "{asked:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maestro_makes_a_clip_and_says_why_it_failed() {
        let dir = std::env::temp_dir().join(format!("ls-maestro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (addr, asked) = serve(|req, _| match req {
            "POST /api/v1/generate" => (200, br#"{"job_id":"j1"}"#.to_vec()),
            "GET /api/v1/status/j1" => (200, br#"{"status":"done","output_files":[{"path":"/far/away/clip.mp4"}]}"#.to_vec()),
            "GET /api/v1/file/clip.mp4" => (200, b"MP4DATA".to_vec()),
            _ => (404, Vec::new()),
        });
        let cfg = json!({ "dataDir": js::ps(&dir), "painterDir": js::ps(&dir), "maestro": { "enabled": true, "video": "wan", "url": format!("http://{addr}") } });
        with_mk(cfg, |mk, events| {
            let Made::Done(Ok(t)) = via_maestro(mk, "video", &json!({ "prompt": "waves", "seconds": 2 })).unwrap() else { panic!("not done") };
            assert!(t.starts_with("Maestro made 1 file(s), saved as ") && t.contains("-maestro-0badc0de.mp4"), "{t}");
            assert!(events.borrow().iter().any(|e| e["type"] == "video"));
        });
        let asked = asked.lock().unwrap().clone();
        assert!(asked[0].contains(r#""video_length":49"#) && asked[0].contains(r#""resolution":"864x480""#), "{asked:?}");
        let (addr, _) = serve(|req, _| match req {
            "POST /api/v1/generate" => (200, br#"{"id":"j2"}"#.to_vec()),
            _ => (200, br#"{"status":"error","error":"no model","oom_info":true}"#.to_vec()),
        });
        let cfg = json!({ "dataDir": js::ps(&dir), "painterDir": js::ps(&dir), "maestro": { "enabled": true, "image": "flux", "url": format!("http://{addr}") } });
        with_mk(cfg, |mk, _| {
            assert_eq!(via_maestro(mk, "image", &json!({ "prompt": "x" })).err().as_deref(), Some("Maestro couldn't finish: no model (out of graphics memory)"));
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_this_computer() {
        assert_eq!(loopback("http://127.0.0.1:42003"), Some("127.0.0.1:42003".into()));
        assert_eq!(loopback("http://localhost:8188/"), Some("127.0.0.1:8188".into()));
        assert_eq!(loopback("http://192.168.1.5:8188"), None);
        assert_eq!(loopback("https://127.0.0.1:8188"), None);
        assert!(maestro_addr(&json!({ "maestro": { "url": "http://10.0.0.2:42003" } })).is_err());
        assert_eq!(maestro_addr(&json!({})).unwrap(), "127.0.0.1:42003");
    }

    #[test]
    fn the_workflow_gets_the_prompt_seeds_and_size() {
        let mut wf = json!({
            "3": { "class_type": "KSampler", "inputs": { "seed": 1, "steps": 20 } },
            "5": { "class_type": "EmptyLatentImage", "inputs": { "width": 512, "height": 512 } },
            "6": { "class_type": "CLIPTextEncode", "inputs": { "text": "old" } },
            "7": { "class_type": "CLIPTextEncode", "inputs": { "text": "negative" } }
        });
        let mut n = 0;
        fill_workflow(&mut wf, None, "a fox", Some(1000.0), Some(100.0), &mut || { n += 1; 42 }).unwrap();
        assert_eq!(wf["6"]["inputs"]["text"], "a fox");
        assert_eq!(wf["7"]["inputs"]["text"], "negative");
        assert_eq!(wf["3"]["inputs"]["seed"], 42);
        assert_eq!((wf["5"]["inputs"]["width"].clone(), wf["5"]["inputs"]["height"].clone()), (json!(1024), json!(256)));
        assert_eq!(n, 1);
        fill_workflow(&mut wf, Some("7"), "neg", None, None, &mut || 1).unwrap();
        assert_eq!(wf["7"]["inputs"]["text"], "neg");
        assert!(fill_workflow(&mut json!({ "1": { "class_type": "X", "inputs": {} } }), None, "p", None, None, &mut || 1).is_err());
    }
}
