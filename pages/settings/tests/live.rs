// Against a running Node brain on a fresh profile (skipped unless LIGHTSMITH_LIVE_BRAIN is set, for example
// http://127.0.0.1:7795; tools/fresh-check.sh starts one). It drives the page's own wiring and the setup.
use lightsmith_page_settings::{client, setup, Call, LocalPrefs, Wiring};
use lightsmith_ui::screens::{catalog, Setup};
use serde_json::{json, Value};

fn base() -> Option<String> { std::env::var("LIGHTSMITH_LIVE_BRAIN").ok() }

fn run(w: &mut Wiring, base: &str, calls: Vec<Call>) {
    let mut queue = calls;
    while let Some(c) = queue.pop() {
        match c {
            Call::Get { route } => { let (_, v) = client::call(base, "GET", &route, None, "").unwrap(); w.on_get(&route, v); }
            Call::Save { key, route, body, privacy_ok } => {
                let value = w.screen.values.get(&key).cloned().unwrap_or(Value::Null);
                let r = client::call(base, "POST", &route, Some(&body), &privacy_ok);
                queue.extend(w.on_saved(&key, value, r));
                if w.privacy.is_some() { queue.extend(w.privacy_done(true)); }
            }
            Call::Post { tag, route, body } => {
                let r = client::call(base, "POST", &route, Some(&body), "");
                queue.extend(match tag.strip_prefix("form:") { Some(key) => w.on_form(key, r), None => w.on_action(tag.trim_start_matches("action:"), r) });
            }
            Call::Panel(p) => { let r = client::call(base, p.method, &p.route, if p.method == "GET" { None } else { Some(&p.body) }, ""); queue.extend(w.on_panel(&p.what, r)); }
        }
    }
}

#[test]
fn setup_finishes_on_a_fresh_profile_and_settings_round_trip() {
    let Some(base) = base() else { eprintln!("LIGHTSMITH_LIVE_BRAIN not set: skipped"); return };
    let (_, s) = client::call(&base, "GET", "/api/settings", None, "").unwrap();
    assert_eq!(s["setupDone"], json!(false), "start from a fresh profile");
    // The 8 cards, filled from the brain.
    let mut st = Setup::default();
    let (_, hw) = client::call(&base, "GET", "/api/hardware", None, "").unwrap();
    let pack = setup::apply_hardware(&mut st, &hw);
    let (_, models) = client::call(&base, "GET", "/api/models", None, "").unwrap();
    let plan = setup::apply_models(&mut st, &models, &pack);
    assert!(!st.model_id.is_empty(), "a model is recommended for {:?}", hw);
    st.name = "Sam".into(); st.web = true; st.voice = true;
    for (route, body, ok) in setup::finish_calls(&st, &plan, &models, "") {
        let (status, v) = client::call(&base, "POST", route, Some(&body), ok).unwrap();
        assert!(client::refusal(status, &v).is_none(), "{} {} -> {} {}", route, body, status, v);
    }
    let (_, s) = client::call(&base, "GET", "/api/settings", None, "").unwrap();
    assert_eq!((s["setupDone"].clone(), s["callMe"].clone(), s["webSearch"].clone()), (json!(true), json!("Sam"), json!(true)));
    let (_, d) = client::call(&base, "GET", "/api/downloads", None, "").unwrap();
    assert!(d.to_string().contains(&st.model_id), "the model download is queued: {}", d);
    let _ = client::call(&base, "POST", "/api/models/cancel", Some(&json!({})), "");
    // Settings: load everything, change one setting on each kind of route, and read it back.
    let mut w = Wiring::new(lightsmith_page_settings::routes::shipped(), catalog(), LocalPrefs::open(None));
    let start = w.start();
    run(&mut w, &base, start);
    let flip = |w: &Wiring, k: &str| json!(!w.screen.values[k].as_bool().unwrap_or(false));
    for k in ["planFirst", "quietHours.on", "moreTools.calculator", "hands.enabled", "textSize"] {
        let v = if k == "textSize" { json!(120) } else { flip(&w, k) };
        w.screen.set(k, v.clone());
        let calls = w.drain();
        run(&mut w, &base, calls);
        assert_eq!(w.screen.values[k], v, "{} round-trips", k);
        assert_eq!(w.screen.notes.get(k).map(|n| n.1.as_str()), Some("Saved."), "{}", k);
    }
    let from = w.screen.values["quietHours.from"].clone();
    assert_eq!(from, json!("22:00"), "saving quietHours.on kept the rest of its object");
}
