//! Before and after maps (src/lab_maps.rs, src/lab_maps_pic.rs) on small made-up GGUF files: a cut that kept a different
//! number of experts on each layer, a heal, files in parts, and the routes. No model is run and nothing is downloaded.

use lightsmith_brain::lab_gguf::{header_bytes, TensorSpec, W};
use lightsmith_brain::lab_maps::{in_words, keep_rows, make, numbers, rounding, Ask, OTHERS};
use lightsmith_brain::lab_maps_pic::{picture, scale};
use lightsmith_brain::lab_cut::Signal;
use lightsmith_brain::{Brain, Call, Home, Machine};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const COLS: usize = 32;
const ROWS: usize = 16;
const EXPERTS: usize = 6;

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ls-maps-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Steady made-up weights: the same for the same tensor, expert and row.
fn row(seed: usize) -> Vec<f32> {
    let mut x = (seed as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (0..COLS)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 40) as f32 / (1u64 << 24) as f32) - 0.5
        })
        .collect()
}

type T = (String, Vec<u64>, Vec<f32>);

/// A model of `keep.len()` layers. Each layer keeps the named experts (none: a dense layer), filled up to `pad` places with empty ones;
/// `off` moves every kept expert's weights by that share of their size.
fn model(keep: &[Vec<usize>], pad: usize, off: f32) -> Vec<T> {
    let mut out = vec![];
    for (l, k) in keep.iter().enumerate() {
        let name = |n: &str| format!("blk.{l}.{n}.weight");
        let flat = |tag: usize, rows: usize| (0..rows).flat_map(|r| row(l * 1_000_000 + tag * 10_000 + r)).collect::<Vec<f32>>();
        out.push((name("attn_q"), vec![COLS as u64, ROWS as u64], flat(90, ROWS)));
        if k.is_empty() {
            out.push((name("ffn_up"), vec![COLS as u64, ROWS as u64], flat(91, ROWS)));
            continue;
        }
        let slots = k.len().max(pad);
        for (t, n) in ["ffn_up_exps", "ffn_down_exps"].iter().enumerate() {
            let mut d: Vec<f32> = k.iter().flat_map(|e| (0..ROWS).flat_map(move |r| row(l * 1_000_000 + t * 10_000 + e * 100 + r))).map(|x| x * (1.0 + off)).collect();
            d.resize(slots * ROWS * COLS, 0.0);
            out.push((name(n), vec![COLS as u64, ROWS as u64, slots as u64], d));
        }
        let mut d: Vec<f32> = k.iter().flat_map(|e| row(l * 1_000_000 + 950_000 + e)).collect();
        d.resize(slots * COLS, 0.0);
        out.push((name("ffn_gate_inp"), vec![COLS as u64, slots as u64], d));
    }
    out
}

fn write(path: &Path, layers: usize, experts: usize, tensors: &[T]) {
    let kv: Vec<(String, W)> = vec![
        ("general.architecture".into(), W::Str("qwen3moe".into())),
        ("qwen3moe.block_count".into(), W::U32(layers as u32)),
        ("qwen3moe.expert_count".into(), W::U32(experts as u32)),
    ];
    let mut at = 0u64;
    let specs: Vec<TensorSpec> = tensors
        .iter()
        .map(|(n, d, v)| {
            let s = TensorSpec { name: n.clone(), dims: d.clone(), kind: 0, offset: at };
            at += (v.len() as u64 * 4).div_ceil(32) * 32;
            s
        })
        .collect();
    let mut b = header_bytes(&kv, &specs);
    b.resize(b.len().div_ceil(32) * 32, 0);
    for t in tensors {
        b.extend(t.2.iter().flat_map(|x| x.to_le_bytes()));
        b.resize(b.len().div_ceil(32) * 32, 0);
    }
    std::fs::write(path, b).unwrap();
}

/// Layer 1 has no experts; the cut kept 4, 2 and 5 of 6.
fn all() -> Vec<Vec<usize>> {
    vec![(0..EXPERTS).collect(), vec![], (0..EXPERTS).collect(), (0..EXPERTS).collect()]
}
fn kept() -> Vec<Vec<usize>> {
    vec![vec![0, 2, 3, 5], vec![], vec![1, 4], vec![0, 1, 2, 4, 5]]
}

/// The original, the cut model (its weights as they were) and the healed one (moved by a tenth).
fn three(dir: &Path) -> Ask {
    let f = |n: &str| dir.join(n);
    write(&f("first.gguf"), 4, EXPERTS, &model(&all(), 0, 0.0));
    write(&f("cut.gguf"), 4, 5, &model(&kept(), 0, 0.0));
    write(&f("healed.gguf"), 4, 5, &model(&kept(), 0, 0.1));
    Ask { original: f("first.gguf"), cut: Some(f("cut.gguf")), healed: Some(f("healed.gguf")), keep: None }
}

fn run(a: &Ask) -> Result<Value, String> {
    make(a, &mut |_| {}, &Signal::default())
}

/// What the three files above must give, however the kept experts were found.
fn check(m: &Value) {
    assert_eq!(m["expertsBefore"], json!([6, 0, 6, 6]));
    assert_eq!(m["kept"]["cut"], json!([4, 0, 2, 5]));
    for (l, k) in kept().iter().enumerate() {
        let before = m["change"]["cut"][l].as_array().unwrap();
        assert_eq!(before.len(), if k.is_empty() { 0 } else { EXPERTS });
        for e in 0..before.len() {
            let is = |x: &Value, v: f64| x.as_f64().is_some_and(|x| (x - v).abs() < 2e-3);
            let (c, h, a) = (&before[e], &m["change"]["healed"][l][e], &m["change"]["heal"][l][e]);
            if k.contains(&e) {
                assert!(is(c, 0.0) && is(h, 0.1) && is(a, 0.1), "layer {l} expert {e}: {c} {h} {a}");
                let s = |w: &str| m["strength"][w][l][e].as_f64().unwrap();
                assert!((s("cut") - s("original")).abs() < 1e-3 && (s("healed") / s("original") - 1.1).abs() < 1e-3);
            } else {
                assert!(c.is_null() && h.is_null() && a.is_null() && m["strength"]["original"][l][e].is_number());
            }
        }
    }
    // Attention, the dense layer and the router's kept rows are the same in all three.
    for (i, k) in OTHERS.iter().enumerate() {
        let n = numbers(&m["others"]["healed"][i]);
        assert!(!n.is_empty() && n.iter().all(|x| *x == 0.0), "{k}: {n:?}");
    }
}

#[test]
fn a_cut_with_a_different_number_kept_on_each_layer() {
    let d = temp("uneven");
    let mut a = three(&d);
    // Worked out from the weights alone.
    check(&run(&a).unwrap());
    // From a keep list, in any order, with or without rows for the layers that have no experts.
    a.keep = Some(keep_rows(&json!([[5, 0, 3, 2], null, [4, 1], [0, 1, 2, 5, 4]])));
    check(&run(&a).unwrap());
    a.keep = Some(keep_rows(&json!([[0, 2, 3, 5], [1, 4], [0, 1, 2, 4, 5]])));
    check(&run(&a).unwrap());
    // Empty places after the kept ones, as some makers leave them, need the list.
    write(&d.join("cut.gguf"), 4, 6, &model(&kept(), 6, 0.0));
    let m = run(&a).unwrap();
    assert_eq!((&m["kept"]["cut"], &m["kept"]["healed"]), (&json!([4, 0, 2, 5]), &json!([4, 0, 2, 5])));
    check(&m);
    let words = in_words(&m).join(" ");
    assert!(words.contains("kept 11 of 18 experts, between 2 and 5 on each layer") && words.contains("exactly the original's") && words.contains("The heal alone moved them by 10%"), "{words}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_list_or_a_file_that_does_not_belong_is_refused() {
    let d = temp("wrong");
    let mut a = three(&d);
    a.keep = Some(keep_rows(&json!([[1, 2, 3, 4], [], [0, 5], [0, 1, 2, 3, 4]])));
    let e = run(&a).err();
    // Most of these name the wrong expert: some of layer 3's are right, so the middle one tells.
    assert!(e.as_deref().is_some_and(|e| e.contains("nothing like the original")), "{e:?}");
    a.keep = Some(keep_rows(&json!([[1, 2, 3, 9], [], [0, 5], [0, 1, 2, 3, 4]])));
    assert!(run(&a).unwrap_err().contains("doesn't fit layer 0"));
    a.keep = None;
    // Another model of the same shape.
    write(&d.join("first.gguf"), 4, EXPERTS, &model(&all(), 0, 0.0).into_iter().map(|(n, s, v)| (n, s, v.into_iter().rev().collect())).collect::<Vec<_>>());
    assert!(run(&a).unwrap_err().contains("Give the cut's keep list"));
    let s = Signal::default();
    s.abort();
    let b = three(&d);
    assert_eq!(make(&b, &mut |_| {}, &s).unwrap_err(), "You stopped it.");
    assert!(run(&Ask { cut: None, healed: None, ..b }).unwrap_err().contains("Pick the cut"));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn files_in_parts_are_read_as_one() {
    let d = temp("parts");
    let mut a = three(&d);
    let t = model(&all(), 0, 0.0);
    let part = |i: usize| d.join(format!("first-0000{i}-of-00003.gguf"));
    write(&part(1), 4, EXPERTS, &t[..3]);
    write(&part(2), 4, EXPERTS, &t[3..9]);
    a.original = part(1);
    assert!(run(&a).unwrap_err().contains("first-00003-of-00003.gguf isn't beside it"));
    write(&part(3), 4, EXPERTS, &t[9..]);
    check(&run(&a).unwrap());
    // Any part will do.
    a.original = part(2);
    check(&run(&a).unwrap());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn pictures_share_one_scale() {
    let d = temp("pics");
    let mut m = run(&three(&d)).unwrap();
    m["name"] = json!("Made up");
    let (lo, hi) = scale(&m, "change");
    assert!(lo == 0.0 && (hi - 0.1).abs() < 2e-3, "{lo} {hi}");
    let mut seen = vec![];
    for (what, dark) in [("change", false), ("change", true), ("strength", false), ("strength", true)] {
        let p = picture(&m, what, dark);
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(p[16..20].try_into().unwrap()), 2400);
        assert!(!seen.contains(&p));
        seen.push(p);
    }
    assert!(rounding(16) > rounding(18) && rounding(18) > rounding(39) && rounding(30) == 0.0);
    std::fs::remove_dir_all(d).unwrap();
}

fn call(b: &Brain, method: &str, path: &str, body: Value, local: bool) -> (u16, Value) {
    let c = if method == "GET" { Call::get(path) } else { Call::post(path, body) };
    let on: Vec<String> = lightsmith_brain::groups().iter().map(|g| g.to_string()).collect();
    let r = (lightsmith_brain::find(&on, method, path).unwrap().handle)(b, &Call { local, ..c });
    (r.status, r.body)
}

#[test]
fn the_routes_make_keep_and_delete_a_map() {
    let d = temp("routes");
    let a = three(&d);
    let home_dir = d.join("home");
    std::fs::create_dir_all(&home_dir).unwrap();
    let home = Home::new(d.join("config.json"), Some(home_dir.clone()), &json!({}));
    let b = Brain::with_machine(home, Machine { home_dir, ..Machine::test() });
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let ask = json!({ "original": p(&a.original), "cut": p(a.cut.as_ref().unwrap()), "healed": p(a.healed.as_ref().unwrap()), "name": "My coder" });
    assert_eq!(call(&b, "POST", "/api/lab/maps/make", ask.clone(), false).0, 403);
    assert!(call(&b, "POST", "/api/lab/maps/make", json!({ "original": "nothing.gguf", "cut": "x" }), true).1["error"].as_str().unwrap().contains("isn't a GGUF file"));
    let same = json!({ "original": ask["original"], "cut": ask["original"] });
    assert!(call(&b, "POST", "/api/lab/maps/make", same, true).1["error"].as_str().unwrap().contains("same file"));
    // Beside the cut file: a list with the kept experts of each layer.
    std::fs::write(d.join("cut-keep.json"), json!({ "layers": [[0, 2, 3, 5], [], [1, 4], [0, 1, 2, 4, 5]] }).to_string()).unwrap();
    let (code, r) = call(&b, "POST", "/api/lab/maps/make", ask, true);
    assert_eq!(code, 200, "{r}");
    let t0 = Instant::now();
    let v = loop {
        let v = call(&b, "GET", "/api/lab/maps", Value::Null, true).1;
        if v["making"].is_null() {
            break v;
        }
        assert!(t0.elapsed() < Duration::from_secs(120));
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(v["failed"], "", "{v}");
    let m = &v["maps"][0];
    assert_eq!((m["name"].as_str(), m["names"]["cut"].as_str()), (Some("My coder"), Some("cut")));
    let pics = m["pictures"].as_array().unwrap();
    assert!(pics.len() == 4 && pics.iter().all(|x| Path::new(x["file"].as_str().unwrap()).is_file()));
    check(&serde_json::from_slice(&std::fs::read(Path::new(m["dir"].as_str().unwrap()).join("map.json")).unwrap()).unwrap());
    assert_ne!(call(&b, "POST", "/api/lab/maps/delete", json!({ "id": "../maps" }), true).0, 200);
    assert_eq!(call(&b, "POST", "/api/lab/maps/delete", json!({ "id": m["id"] }), true).0, 200);
    assert_eq!(call(&b, "GET", "/api/lab/maps", Value::Null, true).1["maps"], json!([]));
    assert!(a.original.is_file());
    std::fs::remove_dir_all(d).unwrap();
}

/// Not a test: a picture at the size of a real model, to look at. LIGHTSMITH_MAPS_OUT=<folder> cargo test -p
/// lightsmith-brain --test lab_maps -- --ignored sample
#[test]
#[ignore]
fn sample_pictures() {
    let out = PathBuf::from(std::env::var("LIGHTSMITH_MAPS_OUT").expect("LIGHTSMITH_MAPS_OUT"));
    for (name, layers, experts, every) in [("wide", 41usize, 256usize, 1usize), ("gaps", 52, 128, 2)] {
        let r = |a: usize, b: usize, c: usize| row(a * 7919 + b * 31 + c)[5] as f64 + 0.5;
        let has = |l: usize| l % every == 0 && l > 0;
        let grid = |f: &dyn Fn(usize, usize) -> Option<f64>| json!((0..layers).map(|l| if has(l) { (0..experts).map(|e| f(l, e)).collect::<Vec<_>>() } else { vec![] }).collect::<Vec<_>>());
        let gone = |l: usize, e: usize| r(l, e, 1) < 0.2 + 0.4 * l as f64 / layers as f64;
        let cut = grid(&|l, e| (!gone(l, e)).then_some(0.0));
        let healed = grid(&|l, e| (!gone(l, e)).then(|| 0.02 + 0.1 * r(l, e, 2) * l as f64 / layers as f64));
        let strength = |s: usize| grid(&move |l, e| (s == 0 || !gone(l, e)).then(|| 0.7 + 0.6 * r(l, e, 3) + if s == 2 { 0.05 } else { 0.0 }));
        let strip = |k: f64| json!([(0..layers).map(|l| Some(k * r(l, 0, 4))).collect::<Vec<_>>(), (0..layers).map(|l| (!has(l)).then(|| k * r(l, 1, 4))).collect::<Vec<_>>(), (0..layers).map(|l| has(l).then(|| k * r(l, 2, 4))).collect::<Vec<_>>()]);
        let m = json!({ "name": "Made-up sample 35B-A3B", "layers": layers, "experts": experts, "expertsBefore": (0..layers).map(|l| if has(l) { experts } else { 0 }).collect::<Vec<_>>(),
            "kept": { "cut": [1] }, "rounding": { "original": 0.0, "cut": 0.18 }, "types": {}, "strength": { "original": strength(0), "cut": strength(1), "healed": strength(2) },
            "change": { "cut": cut, "healed": healed.clone(), "heal": healed }, "others": { "cut": strip(0.0), "healed": strip(0.05), "heal": strip(0.05) } });
        for (what, dark) in [("change", false), ("change", true), ("strength", false)] {
            std::fs::write(out.join(format!("{name}-{what}-{dark}.png")), picture(&m, what, dark)).unwrap();
        }
    }
}

/// Not a test: the time for three files shaped like a real model's, stretched and empty, so it counts everything but the
/// drive. cargo test --release -p lightsmith-brain --test lab_maps -- --ignored --nocapture full_size
#[test]
#[ignore]
fn full_size_time() {
    // (layers with experts, experts, tensors of (row length, rows))
    let shapes: [(&str, usize, u64, &[(&str, u64, u64)]); 3] = [
        ("Qwen 4 35B-A3B", 41, 256, &[("gate", 2048, 512), ("up", 2048, 512), ("down", 512, 2048)]),
        ("Cascade 3 30B-A3B", 23, 128, &[("up", 2688, 1856), ("down", 1856, 2688)]),
        ("NemoChonk Nano 95B-A7B", 28, 512, &[("up", 768, 4096), ("down", 4096, 768)]),
    ];
    for (name, layers, experts, slabs) in shapes {
        let d = temp("full");
        let file = |n: &str, e: u64| {
            let mut at = 0u64;
            let mut specs = vec![];
            for l in 0..layers {
                for (t, cols, rows) in slabs {
                    specs.push(TensorSpec { name: format!("blk.{l}.ffn_{t}_exps.weight"), dims: vec![*cols, *rows, e], kind: 30, offset: at });
                    at += cols * rows * e * 2;
                }
            }
            lightsmith_brain::lab_gguf::write_fixture(&d.join(n), &[], &specs, at + (1 << 20)).unwrap();
            d.join(n)
        };
        let kept = experts * 3 / 4;
        let a = Ask { original: file("a.gguf", experts), cut: Some(file("b.gguf", kept)), healed: Some(file("c.gguf", kept)), keep: Some(vec![(0..kept as usize).collect(); layers]) };
        let t = Instant::now();
        let m = run(&a).unwrap();
        println!("{name}: {} rows from three files in {:.1} s", m["rows"], t.elapsed().as_secs_f64());
        std::fs::remove_dir_all(d).unwrap();
    }
}
