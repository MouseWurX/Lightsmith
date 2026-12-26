// Pictures of Lightsmith's screens with no window, drawn on the CPU like the app itself:
//   lightsmith-shot OUT_DIR [--light] [--scale 2]
// It writes components.png, settings.png, settings-general.png, setup.png, form-*.png and panel-*.png (the settings forms
// in crates/pages/settings/forms.json and the backup, health and phone panels, with sample values), find.png and help.png,
// for review and for the look checks.
use egui::{Context, RawInput, Rect, Vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use lightsmith_ui::{form, lock_reset, looked_up, panels, people, screens};
use serde_json::json;
use lightsmith_ui::tokens::Theme;
use std::path::PathBuf;

fn shot(r: &mut EguiSoftwareRender, ctx: &Context, size: Vec2, scale: f32, mut draw: impl FnMut(&mut egui::Ui)) -> resvg::tiny_skia::Pixmap {
    let (w, h) = ((size.x * scale) as usize, (size.y * scale) as usize);
    let mut buf = vec![[0u8; 4]; w * h];
    // A few frames: the first one lays out and loads fonts and icons, the later ones draw with them settled.
    // Each frame is a second apart, so fades (a dialog opening) have finished.
    for i in 0..4 {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), size)), time: Some(i as f64), ..Default::default() };
        ctx.set_pixels_per_point(scale);
        let out = ctx.run_ui(input, |ui| draw(ui));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        r.render(&mut BufferMutRef::new(&mut buf, w, h), &prims, &out.textures_delta, out.pixels_per_point);
    }
    let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(&buf) { d.copy_from_slice(&[s[0], s[1], s[2], 255]); }
    pm
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let rest: Vec<String> = args.collect();
    let light = rest.iter().any(|a| a == "--light");
    let scale = rest.iter().position(|a| a == "--scale").and_then(|i| rest.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let t = if light { Theme::light() } else { Theme::dark() };
    let ctx = Context::default();
    lightsmith_ui::install(&ctx, t);
    std::fs::create_dir_all(&out).unwrap();
    // One renderer for every picture: egui sends the font atlas and icons to it once.
    let mut r = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut comp = screens::Gallery::default();
    shot(&mut r, &ctx, Vec2::new(760.0, 720.0), scale, |c| comp.show(c)).save_png(out.join("components.png")).unwrap();
    let mut set = screens::Settings::new(screens::catalog());
    set.section = "performance".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| set.show(c)).save_png(out.join("settings.png")).unwrap();
    set.section = "general".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| set.show(c)).save_png(out.join("settings-general.png")).unwrap();
    let mut setup = screens::Setup::default();
    setup.card = 4;
    setup.hw = screens::Hardware { gpu: "Example GPU".into(), vram_gb: 16.0, ram_gb: 32.0 };
    shot(&mut r, &ctx, Vec2::new(760.0, 560.0), scale, |c| { setup.show(c); }).save_png(out.join("setup.png")).unwrap();
    // The default model is on this computer already: the model card and the review.
    setup.choices = vec![("a".into(), "Example 35B".into(), 0.0), ("b".into(), "Example 9B".into(), 6.6)];
    setup.here = vec!["a".into()];
    setup.choose("a");
    setup.folder = "/data/Lightsmith".into();
    for (card, searching, name) in [(5, false, "setup-model.png"), (8, false, "setup-review.png"), (5, true, "setup-search.png")] {
        setup.card = card;
        setup.searching = searching;
        if searching { setup.here.clear(); }
        shot(&mut r, &ctx, Vec2::new(760.0, 560.0), scale, |c| { setup.show(c); }).save_png(out.join(name)).unwrap();
    }
    // The settings forms, over the section they open from, with sample values.
    let forms: serde_json::Value = serde_json::from_str(include_str!("../../../pages/settings/forms.json")).unwrap();
    let samples = [
        ("presetList", "personalization", json!([{ "name": "Writing coach", "instructions": "Keep answers short and suggest one fix per weak sentence.", "brain": "", "effort": "medium", "temperature": 0.7, "tools": "none" }]), json!({ "brains": ["qwen3-14b"], "groups": [] })),
        ("housekeeping", "data", json!({ "enabled": true, "wakeBrain": false, "chats": { "n": 3, "unit": "months", "mode": "ask" }, "pictures": { "n": 6, "unit": "months", "mode": "ask" }, "extraFolders": [] }), json!({})),
        ("share.borrow.bobs", "devices", json!(null), json!({})),
        ("share.borrow.pick", "devices", json!({ "rules": ["leastBusy", "fastest"], "homeOnly": true, "computersOnly": false, "maxQueue": 2 }), json!({})),
    ];
    for (key, section, value, source) in samples {
        let mut f = form::Form::new(key, forms["forms"][key].clone(), Some(value), "/api/x");
        f.sources.insert("/api/x".into(), source);
        if key == "share.borrow.bobs" { f.items = vec![json!({ "name": "Office PC", "address": "100.64.0.2:7777" })]; }
        set.section = section.into();
        shot(&mut r, &ctx, Vec2::new(960.0, 720.0), scale, |c| { set.show(c); f.show(c.ctx()); }).save_png(out.join(format!("form-{}.png", key))).unwrap();
    }
    // Themes: the custom themes form, then Appearance in high contrast light and in a custom theme.
    let custom = json!([{ "id": "my-ocean", "name": "Ocean", "colors": { "bg": "#e8f4f8", "panel": "#ffffff", "card": "#d9ecf2", "line": "#a9cbd6", "text": "#0b2530", "muted": "#3e5d68", "accent": "#005f73", "good": "#1d7a4f", "warn": "#8a5a00", "bad": "#b3261e" } }]);
    let mut f = form::Form::new("style.custom", forms["forms"]["style.custom"].clone(), Some(custom.clone()), "/api/x");
    set.section = "appearance".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 860.0), scale, |c| { set.show(c); f.show(c.ctx()); }).save_png(out.join("form-style.custom.png")).unwrap();
    for (name, theme) in [("hc-light", Theme::high_contrast_light()), ("ocean", lightsmith_ui::themes::resolve("my-ocean", &custom, true))] {
        lightsmith_ui::set_theme(&ctx, theme);
        shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| set.show(c)).save_png(out.join(format!("theme-{}.png", name))).unwrap();
    }
    lightsmith_ui::set_theme(&ctx, t);
    // The panels: Back up or restore, Health, Pair a phone, with sample answers.
    let now = 1765029900000.0;
    let mut b = panels::Backup::open();
    b.answer("view", Ok((200, json!({ "parts": [{ "id": "chats", "label": "Chats and notes", "what": "Every chat, pin and note." }, { "id": "settings", "label": "Settings", "what": "Everything in Settings." }, { "id": "made", "label": "Files you made", "what": "Images, sounds and documents." }], "keysHere": 4, "minPasscode": 8, "settings": { "auto": true, "every": "week", "keep": 5, "folder": "D:\\Backups" }, "state": { "lastAuto": now - 2.0 * 86400e3, "lastFile": "D:\\Backups\\lightsmith-2026-12-04.zip" } }))));
    b.now = now;
    set.section = "data".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 860.0), scale, |c| { set.show(c); b.show(c.ctx()); }).save_png(out.join("panel-backup.png")).unwrap();
    // People, the passcode lock, Switch user and the lock screen.
    let who = json!({ "on": true, "ownerName": "Pat", "current": "main", "currentName": "", "lockOn": true, "max": 8, "minLength": 4, "list": [{ "id": "a", "name": "Sam", "passcode": true }, { "id": "b", "name": "Lee", "passcode": false }] });
    let mut p = people::People::open();
    p.answer("view", Ok((200, who.clone())));
    shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); p.show(c.ctx()); }).save_png(out.join("panel-people.png")).unwrap();
    let mut l = people::Lock::open(true);
    l.answer("view", Ok((200, json!({ "passcodeSet": false, "minLength": 6 }))));
    shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); l.show(c.ctx()); }).save_png(out.join("panel-lock.png")).unwrap();
    let mut sw = people::SwitchUser::open(who.clone());
    sw.pick("a", true);
    shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); sw.show(c.ctx()); }).save_png(out.join("switch-user.png")).unwrap();
    let mut ls = people::LockScreen::default();
    ls.answer("state", Ok((200, json!({ "people": who["list"] }))));
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| ls.show(c)).save_png(out.join("lock-screen.png")).unwrap();
    // Forgot it?: a device that keeps a spare key, and a code already sent.
    ls.forgot = Some(lock_reset::Forgot { view: json!({ "spare": true, "keptBy": ["Laptop"], "email": true, "encrypt": true, "minLength": 4 }), ..Default::default() });
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| ls.show(c)).save_png(out.join("lock-forgot.png")).unwrap();
    ls.forgot = Some(lock_reset::Forgot { view: json!({ "email": true, "encrypt": true, "codeSent": true, "via": "email", "to": "p...@example.com", "minLength": 4 }), ..Default::default() });
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| ls.show(c)).save_png(out.join("lock-forgot-code.png")).unwrap();
    let mut pr = lock_reset::PasscodeReset::open();
    pr.answer("view", Ok((200, json!({ "keptBy": [{ "name": "Laptop" }], "offerUntil": 0 }))));
    pr.answer("spares", Ok((200, json!({ "kept": [{ "id": "a", "bob": "Desktop", "address": "a", "asking": true }], "bobs": [{ "name": "Handheld", "address": "b" }] }))));
    shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); pr.show(c.ctx()); }).save_png(out.join("panel-passcode-reset.png")).unwrap();
    let mut h = panels::Health::open();
    h.answer("view", Ok((200, json!({ "checks": [
        { "label": "Engine", "level": "ok", "says": "Lamplight is running and answering." },
        { "label": "Graphics memory", "level": "warn", "says": "14.9 of 16 GB in use. A second model will not fit.", "fix": { "id": "unload", "label": "Unload idle models" } },
        { "label": "Disk space", "level": "info", "says": "212 GB free on the models drive." },
        { "label": "Recent errors", "level": "bad", "says": "2 downloads failed in the last hour.", "lines": ["qwen3-14b: connection reset"], "fix": { "id": "retry", "label": "Retry downloads" } } ] }))));
    set.section = "advanced".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 720.0), scale, |c| { set.show(c); h.show(c.ctx()); }).save_png(out.join("panel-health.png")).unwrap();
    let mut ph = panels::Phone::open();
    ph.answer("view", Ok((200, json!({ "enabled": true, "live": true, "hosts": ["100.64.0.5"], "found": ["100.64.0.5"], "port": 7795, "passcodeSet": true, "homeNet": false, "firewall": { "os": "win", "ruleHere": true } }))));
    ph.answer("change", Ok((200, json!({ "passcode": "483920" }))));
    ph.note = Default::default();
    set.section = "devices".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 860.0), scale, |c| { set.show(c); ph.show(c.ctx()); }).save_png(out.join("panel-phone.png")).unwrap();
    let mut dv = panels::Devices::open();
    dv.answer("find", Ok((200, json!({ "tailscale": true, "home": true, "here": true, "offline": ["Laptop"], "bobs": [
        { "bob": true, "pair": 2, "name": "Office PC", "address": "192.168.1.20:7777", "via": "home", "paired": true },
        { "bob": true, "pair": 2, "name": "Den", "address": "100.64.0.2:7777", "via": "tailscale", "pairing": { "state": "waiting", "code": "4821" } },
        { "bob": false, "why": "door", "name": "Studio", "address": "100.64.0.9:7777", "via": "tailscale" } ] }))));
    dv.answer("pair", Ok((200, json!({ "pairing": { "100.64.0.2:7777": { "state": "waiting", "code": "4821" } }, "cards": [{ "id": "a1", "name": "Workshop", "address": "192.168.1.31:7777", "number": "7306" }] }))));
    dv.out.clear();
    dv.asking = true;
    shot(&mut r, &ctx, Vec2::new(960.0, 900.0), scale, |c| { set.show(c); dv.show(c.ctx()); }).save_png(out.join("panel-devices.png")).unwrap();
    let mut ms = lightsmith_ui::mesh_status::MeshStatus::open();
    ms.answer("check", Ok((200, json!({ "wifiWas": true, "lenders": [
        { "name": "Handheld", "address": "100.64.0.2:7777", "ok": true, "brain": "Qwen 4 35B", "ctx": 32768, "speed": 41, "ms": 6, "jobs": ["pictures", "web", "think"], "jobsBusy": "", "lendCard": true, "scut": true },
        { "name": "Laptop", "address": "100.64.0.3:7777", "ok": false, "why": "not reachable", "jobs": [] }] }))));
    ms.answer("lent", Ok((200, json!({ "to": "Handheld", "powers": { "hands": true, "autonomy": false, "screen": false } }))));
    ms.answer("links", Ok((200, json!({ "text": "This computer has a network port (in use, 1 Gbit/s), Wi-Fi (in use, 143 Mbit/s). It has no USB4 port, so a USB-C to USB-C cable can't carry the Mesh here, even from a port that does video or charging.\nHandheld: a network cable, 0.6 ms a trip; also Wi-Fi, 12 ms a trip. The quickest is used: a network cable.\nThat is as fast as it gets." }))));
    ms.answer("wifi", Ok((200, json!({ "ok": true, "text": "This computer's Wi-Fi is on 5 GHz, channel 44, signal -58 dBm, 866 Mbit/s. Your router offers no other band under this name.", "wifiWas": true }))));
    ms.answer("log", Ok((200, json!({ "text": "" }))));
    set.section = "devices".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 1240.0), scale, |c| { set.show(c); ms.show(c.ctx()); }).save_png(out.join("panel-mesh-status.png")).unwrap();
    // Files between devices: the panel, and the cards the window shows over every page.
    let copy = |id: &str, title: &str, kind: &str, state: &str, why: &str, done: f64| json!({ "type": "net-file", "id": id, "from": "Laptop", "kind": kind, "title": title, "state": state, "why": why, "total": 18.4e9, "done": done, "rate": 112e6, "where": "", "own": false, "gone": false });
    let mut mf = lightsmith_ui::mesh_files::MeshFiles::open();
    mf.answer("view", Ok((200, json!({ "on": true, "door": true, "bobs": [{ "name": "Laptop", "address": "100.64.0.6:7777" }], "brains": [{ "id": "q", "name": "Qwen3.8 27B", "bytes": 13.1e9 }],
        "inbox": [copy("1", "Holiday photos", "folder", "paused", "The line to Laptop dropped (timeout).", 7.9e9)],
        "outbox": [{ "id": "2", "to": "Laptop", "kind": "brain", "title": "Qwen3.8 27B", "state": "sending", "total": 13.1e9, "sent": 6.2e9 }] }))));
    mf.path = "D:\\Video\\interview.mp4".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 860.0), scale, |c| { set.show(c); mf.show(c.ctx()); }).save_png(out.join("panel-mesh-files.png")).unwrap();
    let mut mc = lightsmith_ui::mesh_files::Cards::default();
    mc.on_event(&json!({ "type": "net-file-ask", "id": "3", "from": "Laptop", "kind": "brain", "title": "Qwen3.8 27B", "total": 13.1e9, "count": 2, "files": [{ "name": "Qwen3.8-27B-IQ3_S.gguf", "bytes": 12.2e9 }, { "name": "mmproj-Qwen3.8-27B.gguf", "bytes": 0.9e9 }], "room": 212e9 }));
    mc.on_event(&copy("4", "interview.mp4", "file", "copying", "", 7.9e9));
    shot(&mut r, &ctx, Vec2::new(960.0, 720.0), scale, |c| { set.show(c); mc.show(c.ctx()); }).save_png(out.join("mesh-file-cards.png")).unwrap();
    let mut sv = panels::Serverless::open();
    sv.answer("view", Ok((200, json!({ "on": true, "keyFound": true, "caps": { "month": 50 }, "spentText": "$3.42", "storageText": "$7.77 a month for storage",
        "endpoints": [{ "id": "a1b2c3d4", "name": "Flash-Next", "model": "Qwen3.8-Flash-Next-Q4_K_M", "endpointId": "abc123xyz", "cardName": "141 GB card", "price": "about $6.99 an hour while it works, plus $7.77 a month for storage", "inSlot": true }] }))));
    sv.answer("status:a1b2c3d4", Ok((200, json!({ "ok": true, "state": "starting", "words": "Starting: RunPod is finding a card." }))));
    sv.adding = true;
    sv.making = true;
    sv.draft = panels::EndpointDraft { name: "Flash-Next".into(), image: "ghcr.io/owner/lightsmith-lamplight-worker:1".into(), model: "Qwen3.8-Flash-Next".into(), card: "141".into(), per_hour: "6.99".into(), storage: "7.77".into(), volume: "vol_example".into(), model_path: "/runpod-volume/flash-next-q4.gguf".into(), ..Default::default() };
    set.section = "models".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 900.0), scale, |c| { set.show(c); sv.show(c.ctx()); }).save_png(out.join("panel-serverless.png")).unwrap();
    // Accounts and bots: Telegram waiting to be paired, Discord with a request and a kick waiting, email, calendars, web
    // services and the password check.
    {
        use lightsmith_ui::connect_panels as connect;
        set.section = "connectors".into();
        let mut tg = connect::Telegram::open();
        tg.answer("telegram", Ok((200, json!({ "enabled": true, "tokenFound": true, "status": "on", "botName": "@my_lightsmith_bot", "pairCode": "482913", "approve": true }))));
        shot(&mut r, &ctx, Vec2::new(960.0, 860.0), scale, |c| { set.show(c); tg.show(c.ctx()); }).save_png(out.join("panel-telegram.png")).unwrap();
        let mut dc = connect::Discord::open();
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64 - 180000.0;
        dc.answer("discord", Ok((200, json!({ "enabled": true, "tokenFound": true, "status": "on", "botName": "Lightsmith", "wake": "hey lightsmith*", "channels": ["100000000000000001"], "dmEnabled": true, "paired": true, "ownerName": "Pat",
            "unlisted": [{ "id": "100000000000000002", "name": "art" }], "mod": { "enabled": true, "waiting": [{ "id": "a1", "kind": "kick", "name": "Sam", "why": "third warning" }], "flags": [{ "id": "b2", "name": "Alex", "text": "a message", "why": "unclear link" }], "log": [{ "at": at, "what": "warned", "name": "Sam" }] } }))));
        dc.answer("room", Ok((200, json!({ "connected": true, "channels": [{ "id": "100000000000000001", "name": "general" }], "lines": [{ "id": "1", "kind": "ask", "at": at, "name": "Sam", "whereName": "general", "text": "Draw a lighthouse at dusk.", "state": "waiting" }] }))));
        shot(&mut r, &ctx, Vec2::new(960.0, 1700.0), scale, |c| { set.show(c); dc.show(c.ctx()); }).save_png(out.join("panel-discord.png")).unwrap();
        let mut em = connect::Email::open();
        em.answer("email", Ok((200, json!({ "user": "pat@example.com", "host": "imap.example.com", "port": 993, "folder": "INBOX", "sendHost": "smtp.example.com", "sendPort": 465, "sendAuto": true, "passwordSaved": true, "readOn": true, "test": "Reading works. 4 messages today." }))));
        shot(&mut r, &ctx, Vec2::new(960.0, 860.0), scale, |c| { set.show(c); em.show(c.ctx()); }).save_png(out.join("panel-email.png")).unwrap();
        set.section = "tools".into();
        let more = json!({ "calendar": true, "webApi": true, "calendars": [{ "id": "c1", "name": "Work", "kind": "link", "linkSaved": true }], "apis": [{ "id": "a1", "name": "weather", "base": "https://api.example.com", "keySaved": true }] });
        let mut cal = connect::Calendars::open();
        cal.answer("more", Ok((200, more.clone())));
        shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); cal.show(c.ctx()); }).save_png(out.join("panel-calendars.png")).unwrap();
        let mut ws = connect::WebServices::open();
        ws.answer("more", Ok((200, more)));
        shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); ws.show(c.ctx()); }).save_png(out.join("panel-web-services.png")).unwrap();
        let mut pw = connect::PasswordCheck::open();
        pw.answer("settings", Ok((200, json!({ "hands": { "enabled": true, "security": { "on": true } } }))));
        pw.result = (lightsmith_ui::widgets::Status::Bad, "Seen 12,345 times in known breaches. Stop using it, and change it wherever you did.".into());
        shot(&mut r, &ctx, Vec2::new(960.0, 560.0), scale, |c| { set.show(c); pw.show(c.ctx()); }).save_png(out.join("panel-password.png")).unwrap();
    }
    let mut rg = panels::Rented::open();
    rg.answer("view", Ok((200, json!({ "caps": { "month": 20, "job": 3, "minutes": 60 }, "current": "r1", "spentText": "$1.12",
        "cards": [{ "id": "48", "name": "48 GB card", "perHour": 1.2 }], "recent": [], "leftover": [{ "id": "pod7", "serviceName": "RunPod", "perHour": 0.7 }],
        "running": [{ "rental": "r1", "minutes": 4, "usd": "$0.08", "starting": false }],
        "services": [{ "id": "openrouter", "name": "OpenRouter", "kind": "answer", "keyEnv": "OPENROUTER_API_KEY", "keyFound": false }, { "id": "runpod", "name": "RunPod (a machine by the minute)", "kind": "machine", "keyEnv": "RUNPOD_API_KEY", "keyFound": true, "enabled": true }],
        "rentals": [{ "id": "r1", "service": "runpod", "serviceName": "RunPod (a machine by the minute)", "kind": "machine", "name": "Qwen 35B", "model": "owner/repo/model-Q8.gguf", "cardsText": "48 GB card", "price": "about $1.20 an hour plus the minutes it takes to start", "ready": { "ok": true } }] }))));
    shot(&mut r, &ctx, Vec2::new(960.0, 1100.0), scale, |c| { set.show(c); rg.show(c.ctx()); }).save_png(out.join("panel-rented.png")).unwrap();
    let mut hd = panels::Heads::open();
    let co = |id: &str, name: &str, on: bool, page: &str, model: &str, spent: f64| json!({ "id": id, "name": name, "on": on, "keySaved": on, "keyPage": page, "keyFile": "", "model": model, "models": if model.is_empty() { json!([]) } else { json!([model]) }, "limit": 20, "spent": spent });
    hd.answer("view", Ok((200, json!({ "github": false, "services": [co("claude", "Claude", true, "platform.claude.com", "claude-opus-5-6", 3.42), co("openai", "OpenAI", false, "platform.openai.com", "gpt-6.2-sol", 0.0), co("gemini", "Gemini", false, "aistudio.google.com", "", 0.0)] }))));
    shot(&mut r, &ctx, Vec2::new(960.0, 1000.0), scale, |c| { set.show(c); hd.show(c.ctx()); }).save_png(out.join("panel-heads.png")).unwrap();
    // The knowledge library: two packs (one benchmark), sources with one downloading and one installed.
    // Looked-up pages, one of each status.
    let mut lu = looked_up::LookedUp::open();
    lu.answer("looked", Ok((200, json!({ "on": true, "held": null, "entries": [
        { "id": "a", "url": "https://www.example.org/eiffel", "title": "Eiffel Tower", "parts": [{ "digest": "It is 330 metres tall, about as high as an 81-storey building.", "read": "2026-12-23", "status": "confirmed", "checkAgain": "", "due": false, "others": [{ "url": "https://towers.example.net/list", "agrees": true }] }] },
        { "id": "b", "url": "https://shop.example.com/lamp", "title": "Desk lamp", "parts": [{ "digest": "The desk lamp costs $42.", "read": "2026-12-10", "status": "unverified", "checkAgain": "2026-12-17", "due": true, "others": [] }] },
        { "id": "c", "url": "https://rivers.example.org/long", "title": "Example River", "parts": [{ "digest": "The river is 312 km long.", "read": "2026-12-22", "status": "disputed", "checkAgain": "", "due": false, "others": [{ "url": "https://maps.example.net/river", "agrees": false }] }] }
    ] }))));
    shot(&mut r, &ctx, Vec2::new(960.0, 760.0), scale, |c| { set.show(c); lu.show(c.ctx()); }).save_png(out.join("panel-looked-up.png")).unwrap();
    let mut lib = panels::Library::open();
    lib.answer("packs", Ok((200, json!({ "lookup": true, "embedModel": "embed-small", "packs": [
        { "id": "wikipedia-physics", "name": "Wikipedia: physics", "kind": "reference", "facts": 412880, "built": "2026-12-07", "licence": "CC BY-SA 4.0", "on": true, "meaning": { "model": "embed-small", "count": 412880 } },
        { "id": "benchmark-sets", "name": "Benchmark sets", "kind": "benchmark", "facts": 698, "built": "2026-12-07", "licence": "Each set's own terms; kept on this computer", "on": false } ] }))));
    lib.answer("sources", Ok((200, json!({ "sources": [
        { "id": "wikipedia-physics", "name": "Wikipedia: physics", "size": "about 310 MB download", "helps": "GPQA Diamond, Humanity's Last Exam", "licence": "CC BY-SA 4.0", "credit": "Wikipedia contributors, packed by Kiwix", "about": "Wikipedia's articles on the subject, without pictures.", "installed": true },
        { "id": "wikipedia-chemistry", "name": "Wikipedia: chemistry", "size": "about 130 MB download", "helps": "GPQA Diamond, Humanity's Last Exam", "licence": "CC BY-SA 4.0", "credit": "Wikipedia contributors, packed by Kiwix", "about": "Wikipedia's articles on the subject, without pictures.", "installed": false, "job": { "state": "busy", "says": "Downloading 1 of 1: Wikipedia" } },
        { "id": "constants-tables", "name": "Physical constants and the periodic table", "size": "under 1 MB download", "helps": "GPQA Diamond, MATH-500", "licence": "Public domain (NIST, PubChem)", "credit": "NIST CODATA; PubChem", "about": "Every CODATA constant and every element.", "installed": false } ] }))));
    lib.folder = "E:\\Books".into();
    set.section = "tools".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 900.0), scale, |c| { set.show(c); lib.show(c.ctx()); }).save_png(out.join("panel-library.png")).unwrap();
    // Find anything over an empty window, with a query typed, and Help at the Effort topic.
    let topics = lightsmith_ui::help::all_topics(&screens::catalog());
    let mut items: Vec<lightsmith_ui::find::Item> = [("chat", "Chat"), ("lab", "Lab"), ("help", "Help"), ("plugins", "Plugins"), ("settings", "Settings")]
        .iter().map(|(id, t)| lightsmith_ui::find::Item::page(id, t, "")).collect();
    for s in screens::catalog()["settings"].as_array().unwrap() {
        items.push(lightsmith_ui::find::Item { label: s["label"].as_str().unwrap_or("").into(), kind: "Setting".into(), words: format!("{} {}", s["description"].as_str().unwrap_or(""), s["was"].as_str().unwrap_or("")), page: "settings".into(), key: String::new() });
    }
    for t in &topics { items.push(lightsmith_ui::find::Item { label: t.title.clone(), kind: "Help".into(), words: t.words.clone(), page: "help".into(), key: t.id.clone() }); }
    let mut find = lightsmith_ui::find::Find::default();
    find.open(items);
    find.query = "read".into();
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| { find.is_open = true; let _ = find.show(c.ctx()); }).save_png(out.join("find.png")).unwrap();
    let mut help = lightsmith_ui::help::Help::new(topics);
    help.open("effort");
    let bg = t.background;
    shot(&mut r, &ctx, Vec2::new(960.0, 640.0), scale, |c| {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(bg).inner_margin(egui::Margin::same(24))).show_inside(c, |ui| help.show(ui));
    }).save_png(out.join("help.png")).unwrap();
    println!("Wrote components.png, settings.png, settings-general.png, setup.png, the form pictures, find.png and help.png to {}", out.display());
}
