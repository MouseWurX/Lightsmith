// Two devices in one test: "desk" sends, "laptop" receives, over a network made of a function. Bob's
// test/run-bob-net-files-test.js, and what Lightsmith does differently.

use super::*;
use crate::mesh_link::tests::{Fake, Made};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::OnceLock;

const DESK: &str = "100.64.0.1:7777";
const LAPTOP: &str = "100.64.0.2:7777";

/// What the made-up network and devices do.
#[derive(Default)]
struct Faults {
    /// Every piece after this many bytes in all is cut half-way (0: none is).
    drop_after: AtomicU64,
    sent: AtomicU64,
    /// The offer arrives but its answer is lost.
    lose_answer: AtomicBool,
    /// The laptop runs a version that answers 404.
    old: AtomicBool,
    /// Pieces the desk still answers with "gaming".
    gaming: AtomicU32,
    /// Bytes free on the laptop's drive (0: 1 TB).
    free: AtomicU64,
    waited: AtomicU32,
}

struct Two {
    desk: MeshFiles,
    laptop: MeshFiles,
    events: Arc<Mutex<Vec<Value>>>,
    own: Arc<Mutex<Vec<String>>>,
    cfg: [Arc<Made>; 2],
    faults: Arc<Faults>,
    dir: PathBuf,
}
type Slot = Arc<OnceLock<(Arc<Inbox>, Arc<Outbox>)>>;

fn answer(f: &Faults, inbox: &Arc<Inbox>, outbox: &Arc<Outbox>, from: &str, path: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let q: HashMap<String, String> = crate::parse_query(q).into_iter().collect();
    let g = |k: &str| q.get(k).cloned().unwrap_or_default();
    let b: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let (id, tok) = (str_of(&b, "id"), str_of(&b, "token"));
    let r = match p.trim_start_matches("/api/bob-net/files/") {
        "offer" | "offer-folder" if f.old.load(SeqCst) => (404, json!({})),
        x @ ("offer" | "offer-folder") => {
            let r = inbox.receive(&b, from.split(':').next().unwrap(), x == "offer-folder");
            if f.lose_answer.load(SeqCst) {
                return Err("it hung up".into());
            }
            r
        }
        "said" => outbox.said(&id, &tok, &str_of(&b, "what")),
        "stop" => inbox.sender_stopped(&id, &tok),
        "hash" => outbox.hash_answer(&g("id"), &g("token"), g("n").parse().unwrap(), Duration::from_secs(5)),
        "get" => match outbox.piece(&g("id"), &g("token"), g("n").parse().unwrap(), g("at").parse().ok(), g("len").parse().unwrap(), "") {
            Err(no) => no,
            Ok(p) => {
                let mut out = Vec::new();
                outbox.write(p, &mut out).map_err(|e| e.to_string())?;
                let cap = f.drop_after.load(SeqCst);
                if cap > 0 && f.sent.load(SeqCst) + out.len() as u64 > cap {
                    if f.sent.load(SeqCst) >= cap {
                        return Err("couldn't connect".into());
                    }
                    out.truncate(out.len() / 2);
                    f.sent.store(cap, SeqCst);
                }
                f.sent.fetch_add(out.len() as u64, SeqCst);
                return Ok((200, out));
            }
        },
        _ => (404, json!({})),
    };
    Ok((r.0, r.1.to_string().into_bytes()))
}

fn side(dir: &Path, me: &str, other: (&str, &str), made: &Arc<Made>, there: Slot, f: &Arc<Faults>, events: Arc<Mutex<Vec<Value>>>, own: Arc<Mutex<Vec<String>>>) -> Side {
    *made.cfg.lock().unwrap() = json!({ "netFiles": true, "share": { "borrow": { "bobs": [{ "name": other.0, "address": other.1 }] } } });
    let (f2, mine) = (f.clone(), if me == "desk" { DESK } else { LAPTOP });
    let fake = Arc::new(Fake {
        answer: Box::new(move |_, _, path, _, body| {
            let (i, o) = there.get().unwrap();
            answer(&f2, i, o, mine, path, body).map(|(s, b)| (s, vec![], b))
        }),
        trips: HashMap::new(),
        seen: Mutex::default(),
    });
    let m = made.clone();
    let (f1, f3, f4, desk) = (f.clone(), f.clone(), f.clone(), me == "desk");
    let name = me.to_string();
    Side {
        link: Arc::new(Link::new(Box::new(made.clone()), Arc::new(fake))),
        cfg: Box::new(move || m.cfg.lock().unwrap().clone()),
        data_dir: dir.join("data"),
        folder: dir.join(FOLDER),
        models_dir: dir.join("models"),
        broadcast: Box::new(move |v| events.lock().unwrap().push(v)),
        now: Box::new(|| js::now_ms() as i64),
        gaming: Box::new(move || desk && f1.gaming.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok()),
        wifi: Box::new(|_| false),
        free: Box::new(move |_| Some(match f3.free.load(SeqCst) { 0 => 1_000_000_000_000, n => n })),
        catalog: Box::new(|| vec![json!({ "id": "g", "category": "coding", "files": [{ "url": "https://x/y/big.gguf", "bytes": 5000 }] })]),
        add_own: Box::new(move |n, _, mm| own.lock().unwrap().push(format!("{n}|{}", base(Path::new(mm))))),
        my_name: Box::new(move || name.clone()),
        wait: Box::new(move |d, c| {
            if d > Duration::from_secs(1) {
                f4.waited.fetch_add(1, SeqCst);
            }
            nap(d.min(Duration::from_millis(3)), c)
        }),
        hash: crate::hash::sha256_file,
        chunk: 16_000,
        retries: 2,
    }
}

fn two(name: &str) -> Two {
    let dir = std::env::temp_dir().join(format!("ls-mesh-files-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let faults = Arc::<Faults>::default();
    let events = Arc::<Mutex<Vec<Value>>>::default();
    let own = Arc::<Mutex<Vec<String>>>::default();
    let cfg = [0, 1].map(|_| Arc::new(Made { cfg: Mutex::default(), home: vec![] }));
    let (a, b) = (Slot::default(), Slot::default());
    let desk = MeshFiles::new(side(&dir.join("desk"), "desk", ("laptop", LAPTOP), &cfg[0], b.clone(), &faults, Arc::default(), Arc::default()));
    let laptop = MeshFiles::new(side(&dir.join("laptop"), "laptop", ("desk", DESK), &cfg[1], a.clone(), &faults, events.clone(), own.clone()));
    let _ = a.set((desk.inbox.clone(), desk.outbox.clone()));
    let _ = b.set((laptop.inbox.clone(), laptop.outbox.clone()));
    Two { desk, laptop, events, own, cfg, faults, dir }
}

impl Two {
    fn file(&self, name: &str, size: usize) -> PathBuf {
        let p = self.dir.join("from").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, (0..size).map(|i| (i * 7 + i / 251) as u8).collect::<Vec<u8>>()).unwrap();
        p
    }
    fn send(&self, p: &Path) -> Result<String, String> {
        self.desk.outbox.send(LAPTOP, "file", "", &[Out { path: p.into(), ..Out::default() }]).map(|r| r.0)
    }
    fn landed(&self, name: &str) -> PathBuf {
        self.dir.join("laptop").join(FOLDER).join(name)
    }
    fn item(&self, id: &str) -> Value {
        js::concat_list(Some(&self.laptop.inbox.view())).into_iter().find(|x| x["id"] == id).unwrap_or(Value::Null)
    }
    /// Waits for a copy to come to rest, and for the desk to have heard of it.
    fn rest(&self, id: &str) -> Value {
        wait_for(|| Some(self.item(id)).filter(|v| ["done", "paused", "stopped", "failed"].iter().any(|s| v["state"] == *s) && !self.laptop.inbox.runs.lock().unwrap().contains_key(id)))
    }
    fn yes(&self, id: &str) -> Value {
        self.laptop.inbox.answer(id, true).unwrap();
        self.rest(id)
    }
    fn last(&self, what: &str) {
        wait_for(|| (self.desk.outbox.last.lock().unwrap()["what"] == what).then_some(()));
    }
}
impl Drop for Two {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(x) = f() {
            return x;
        }
        assert!(Instant::now() < end, "it never came");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn same_file(a: &Path, b: &Path) -> bool {
    std::fs::read(a).unwrap() == std::fs::read(b).unwrap()
}

#[test]
fn names_that_could_do_harm_are_cleaned_or_refused() {
    assert_eq!((clean_name("../../x.txt").as_str(), clean_name("a\\b\\c.gguf").as_str(), clean_name("notes. ").as_str(), clean_name("a:b?.txt").as_str()), ("x.txt", "c.gguf", "notes", "ab.txt"));
    for bad in ["con.txt", "COM1", "..", "   ", "", "lpt9.log"] {
        assert_eq!(clean_name(bad), "", "{bad}");
    }
    assert_eq!((clean_rel("photos/2026/a.jpg").as_str(), clean_rel("photos\\a.jpg").as_str()), ("photos/2026/a.jpg", "photos/a.jpg"));
    for bad in ["../a", "a/../b", "/etc/x", "a//b", "C:/x", "a/con", "a/b.", ""] {
        assert_eq!(clean_rel(bad), "", "{bad}");
    }
}

#[test]
fn wifi_is_capped_and_a_cable_is_not() {
    assert_eq!((cap_of(&json!({}), true), cap_of(&json!({ "share": { "scutMbps": 300 } }), true), cap_of(&json!({}), false)), (50e6, 37.5e6, 0.0));
    let mut p = Pace::new(1e6);
    assert!(p.after(500_000) > Duration::from_millis(400));
    assert_eq!(Pace::new(0.0).after(1 << 30), Duration::ZERO);
}

#[test]
fn a_file_goes_over_after_yes_and_is_checked() {
    let t = two("yes");
    let src = t.file("holiday.zip", 50_000);
    let id = t.send(&src).unwrap();
    let ask = t.events.lock().unwrap()[0].clone();
    assert_eq!((&ask["type"], &ask["title"], &ask["total"], &ask["from"], &ask["count"]), (&json!("net-file-ask"), &json!("holiday.zip"), &json!(50_000), &json!("desk"), &json!(1)));
    assert!(!t.landed("").exists(), "nothing is written before Yes");
    assert_eq!(t.laptop.inbox.waiting().len(), 1, "a window that opens now gets the card");
    assert!(t.desk.outbox.send(LAPTOP, "file", "", &[Out { path: src.clone(), ..Out::default() }]).unwrap().2, "the same again is the same offer");
    let v = t.yes(&id);
    assert_eq!((v["state"].as_str(), v["done"].as_u64()), (Some("done"), Some(50_000)), "{v}");
    assert!(same_file(&t.landed("holiday.zip"), &src) && !t.landed("holiday.zip.part").exists());
    t.last("done");
    assert_eq!(t.desk.outbox.view(), json!([]));
    assert_eq!(t.events.lock().unwrap().last().unwrap()["state"], "done");
    // The same name again gets a name of its own; No sends nothing.
    let id = t.send(&src).unwrap();
    assert_eq!(t.yes(&id)["state"], "done");
    assert!(t.landed("holiday (2).zip").exists());
    let id = t.send(&t.file("c.zip", 10)).unwrap();
    t.laptop.inbox.answer(&id, false).unwrap();
    t.last("no");
    assert!(!t.landed("c.zip").exists() && t.laptop.inbox.answer(&id, true).is_err(), "a card is answered once");
}

#[test]
fn both_sides_must_have_it_on_and_know_each_other() {
    let t = two("off");
    let src = t.file("a.txt", 9);
    let offer = json!({ "id": "a".repeat(16), "token": "b".repeat(48), "files": [{ "name": "x", "bytes": 1 }] });
    assert_eq!(t.laptop.inbox.receive(&offer, "203.0.113.5", false).0, 403, "a stranger can't offer");
    let mut bad = offer.clone();
    bad["files"] = json!([{ "name": "a.txt", "bytes": 1 }, { "name": "A.TXT", "bytes": 1 }]);
    assert_eq!(t.laptop.inbox.receive(&bad, "100.64.0.1", false).0, 400);
    bad["files"] = json!([{ "name": "x", "bytes": -1 }]);
    assert_eq!(t.laptop.inbox.receive(&bad, "100.64.0.1", false).0, 400);
    t.cfg[1].cfg.lock().unwrap()["netFiles"] = json!(false);
    assert_eq!(t.send(&src).unwrap_err(), off_there("laptop"));
    assert_eq!(t.desk.outbox.view(), json!([]));
    t.cfg[0].cfg.lock().unwrap()["netFiles"] = json!(false);
    assert_eq!(t.send(&src).unwrap_err(), OFF_HERE);
    t.cfg[0].cfg.lock().unwrap()["netFiles"] = json!(true);
    t.faults.old.store(true, SeqCst);
    assert!(t.send(&src).unwrap_err().contains("older version"));
    assert!(t.desk.outbox.send("100.64.0.9:7777", "file", "", &[Out { path: src, ..Out::default() }]).is_err());
}

#[test]
fn an_offer_whose_answer_is_lost_is_taken_back() {
    let t = two("lost");
    t.faults.lose_answer.store(true, SeqCst);
    assert!(t.send(&t.file("a.txt", 9)).unwrap_err().contains("can't be reached"));
    wait_for(|| t.laptop.inbox.waiting().is_empty().then_some(()));
    assert_eq!(t.events.lock().unwrap().last().unwrap()["type"], "net-file-gone");
}

#[test]
fn a_dropped_line_pauses_and_carry_on_finishes_it() {
    let t = two("drop");
    let src = t.file("b.bin", 40_000);
    let id = t.send(&src).unwrap();
    t.faults.drop_after.store(20_000, SeqCst);
    let v = t.yes(&id);
    let part = t.landed("b.bin.part");
    let had = size_of(&part).unwrap();
    assert!(v["state"] == "paused" && str_of(&v, "why").contains("dropped") && had > 16_000 && had < 40_000, "{v} {had}");
    // The app closes and opens: the list is read back, and the copy goes on from where it was.
    let again = MeshFiles::new(Side { ..side(&t.dir.join("laptop"), "laptop", ("desk", DESK), &t.cfg[1], Arc::new(OnceLock::from((t.desk.inbox.clone(), t.desk.outbox.clone()))), &t.faults, Arc::default(), Arc::default()) });
    assert_eq!(again.inbox.view()[0]["state"], "paused");
    t.faults.drop_after.store(0, SeqCst);
    t.faults.sent.store(0, SeqCst);
    again.inbox.resume(&id).unwrap();
    wait_for(|| (again.inbox.view()[0]["state"] == "done").then_some(()));
    assert!(same_file(&t.landed("b.bin"), &src));
    assert_eq!(t.faults.sent.load(SeqCst), 40_000 - had, "only the rest was sent");
}

#[test]
fn a_changed_copy_is_thrown_away() {
    let t = two("bad");
    let id = t.send(&t.file("bad.bin", 40_000)).unwrap();
    t.faults.drop_after.store(20_000, SeqCst);
    t.yes(&id);
    let part = t.landed("bad.bin.part");
    let mut b = std::fs::read(&part).unwrap();
    b[5] ^= 1;
    std::fs::write(&part, b).unwrap();
    t.faults.drop_after.store(0, SeqCst);
    t.laptop.inbox.resume(&id).unwrap();
    let v = t.rest(&id);
    assert!(v["state"] == "paused" && str_of(&v, "why").contains("didn't match"), "{v}");
    assert!(!part.exists() && !t.landed("bad.bin").exists());
}

#[test]
fn ten_gigabytes_always_stay_free() {
    let t = two("room");
    t.faults.free.store(10_000_000_100, SeqCst);
    let id = t.send(&t.file("r.bin", 5_000)).unwrap();
    assert_eq!(t.events.lock().unwrap()[0]["room"], json!(9_999_995_100u64));
    assert!(t.laptop.inbox.answer(&id, true).unwrap_err().contains("Not enough room"));
    assert!(t.item(&id)["state"] == "paused" && !t.landed("r.bin.part").exists());
    t.faults.free.store(0, SeqCst);
    t.laptop.inbox.resume(&id).unwrap();
    assert_eq!(t.rest(&id)["state"], "done", "with room again it carries on");
}

#[test]
fn a_gaming_sender_makes_it_wait() {
    let t = two("gaming");
    t.faults.gaming.store(2, SeqCst);
    let id = t.send(&t.file("g.bin", 9_000)).unwrap();
    assert_eq!(t.yes(&id)["state"], "done");
    assert!(t.faults.waited.load(SeqCst) >= 2);
}

#[test]
fn stop_and_throw_away_work_from_both_sides() {
    let t = two("stop");
    let id = t.send(&t.file("s.bin", 40_000)).unwrap();
    t.faults.drop_after.store(20_000, SeqCst);
    t.yes(&id);
    t.laptop.inbox.stop(&id).unwrap();
    t.last("stopped");
    assert_eq!(t.desk.outbox.view()[0]["state"], "paused", "the sender keeps it for Carry on");
    t.desk.outbox.stop(&id).unwrap();
    wait_for(|| (t.item(&id)["gone"] == true).then_some(()));
    assert!(t.laptop.inbox.resume(&id).is_err());
    t.laptop.inbox.forget(&id);
    wait_for(|| (!t.landed("s.bin.part").exists()).then_some(()));
    assert_eq!(t.laptop.inbox.view(), json!([]));
    // One taken back before anyone answered only takes its card away.
    let id = t.send(&t.file("s2.bin", 40)).unwrap();
    t.desk.outbox.stop(&id).unwrap();
    wait_for(|| t.item(&id).is_null().then_some(()));
    let o = t.desk.outbox.piece(&id, "wrong", 0, Some(0), 10, "");
    assert_eq!(o.err().unwrap().0, 410, "no token, no file");
}

#[test]
fn a_folder_keeps_its_shape_and_finished_files_are_not_copied_twice() {
    let t = two("folder");
    let (a, b) = (t.file("trip/a.txt", 12_000), t.file("trip/days/1/b.txt", 12_000));
    t.file("trip/empty.txt", 0);
    let dir = t.dir.join("from/trip");
    let inside = folder_files(&dir, 10);
    assert_eq!((inside.files.len(), inside.skipped, folder_files(&dir, 1).too_many), (2, 1, true));
    let files: Vec<Out> = inside.files.into_iter().map(|(path, rel)| Out { path, rel, ..Out::default() }).collect();
    let id = t.desk.outbox.send(LAPTOP, "folder", "trip", &files).unwrap().0;
    t.faults.drop_after.store(13_000, SeqCst);
    assert_eq!(t.yes(&id)["state"], "paused");
    assert!(same_file(&t.landed("trip/a.txt"), &a));
    let had = size_of(&t.landed("trip/days/1/b.txt.part")).unwrap_or(0);
    t.faults.drop_after.store(0, SeqCst);
    t.faults.sent.store(0, SeqCst);
    t.laptop.inbox.resume(&id).unwrap();
    let v = t.rest(&id);
    assert!(v["state"] == "done" && v["where"] == js::ps(&t.landed("trip")), "{v}");
    assert!(same_file(&t.landed("trip/days/1/b.txt"), &b));
    assert_eq!(t.faults.sent.load(SeqCst), 12_000 - had);
    // Again: beside the first, never over it.
    let id = t.desk.outbox.send(LAPTOP, "folder", "trip", &files).unwrap().0;
    assert_eq!(t.yes(&id)["state"], "done");
    assert!(t.landed("trip (2)/days/1/b.txt").exists());
}

#[test]
fn a_model_lands_with_its_card_and_picture_reader() {
    let t = two("model");
    let g = t.file("m/mine.gguf", 6_000);
    t.file("m/mmproj-mine.gguf", 700);
    std::fs::write(t.dir.join("from/m/mine.bob.json"), r#"{"mmproj":"mmproj-mine.gguf"}"#).unwrap();
    let files = model_files(&g, None);
    assert_eq!(files.iter().map(|f| f.role.as_str()).collect::<Vec<_>>(), ["gguf", "card", "mmproj"]);
    let id = t.desk.outbox.send(LAPTOP, "brain", "Mine 9B", &files).unwrap().0;
    let v = t.yes(&id);
    let own = t.dir.join("laptop/models").join(OWN_DIR);
    assert!(v["state"] == "done" && v["own"] == true && own.join("mine.gguf").exists() && own.join("mine.bob.json").exists(), "{v}");
    assert_eq!(*t.own.lock().unwrap(), ["Mine 9B|mmproj-mine.gguf"]);
    // One the catalogue knows goes in the catalogue's folder, and isn't copied when it is there already.
    let big = model_files(&t.file("m/big.gguf", 5_000), None);
    for sent in [5_000, 0] {
        t.faults.sent.store(0, SeqCst);
        let id = t.desk.outbox.send(LAPTOP, "brain", "Big", &big).unwrap().0;
        let v = t.yes(&id);
        assert!(v["state"] == "done" && v["own"] == false, "{v}");
        t.last("done");
        assert_eq!(t.faults.sent.load(SeqCst), sent);
        wait_for(|| (t.desk.outbox.view() == json!([])).then_some(()));
    }
    assert!(t.dir.join("laptop/models/coding/big.gguf").exists());
    // A split model goes with every part.
    let first = t.file("s/x-00001-of-00003.gguf", 10);
    t.file("s/x-00002-of-00003.gguf", 10);
    t.file("s/x-00003-of-00003.gguf", 10);
    assert_eq!(model_files(&first, None).len(), 3);
}

#[test]
fn the_routes_tell_a_device_from_this_computer() {
    let dir = std::env::temp_dir().join(format!("ls-mesh-files-routes-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("home/inn/bob")).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let b = Brain::with_machine(crate::Home::new(dir.join("config.json"), Some(dir.join("home")), &json!({})), crate::config::Machine::test());
    let on: Vec<String> = vec!["mesh".into()];
    let ask = |c: Call| (crate::find(&on, &c.method, &c.path).unwrap().handle)(&b, &c);
    let far = |mut c: Call| {
        c.local = false;
        c.from = "100.64.0.9".into();
        c
    };
    assert_eq!(ask(Call::get("/api/bob-net/files/get")).status, 403);
    assert_eq!(ask(far(Call::get("/api/bob-net/files/get"))).status, 410);
    assert_eq!(ask(far(Call::post("/api/bob-net/files/offer", json!({})))).status, 409, "off until switched on");
    assert_eq!(ask(far(Call::get("/api/net-files"))).status, 403);
    let v = ask(Call::get("/api/net-files")).body;
    assert_eq!((&v["on"], &v["inbox"], &v["outbox"], &v["last"]), (&json!(false), &json!([]), &json!([]), &Value::Null));
    let r = ask(Call::post("/api/net-files/send", json!({ "address": LAPTOP, "file": "relative.txt" })));
    assert_eq!((r.status, r.body["error"].as_str()), (400, Some("Pick a file first.")));
    assert_eq!(ask(Call::post("/api/net-files/answer", json!({ "id": "x", "yes": true }))).status, 200);
    let _ = std::fs::remove_dir_all(&dir);
}
