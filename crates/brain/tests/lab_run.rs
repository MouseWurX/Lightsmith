// The Lab's job runner (lab_run.rs) with fake engines: a make job from start to its measurement records, Stop pressed
// while a program runs, a program that fails, a server that only starts on the processor or not at all, the checks
// before a job starts, Try it first and the coverage cut with folding. And the cutters themselves (cut, fold, a
// reader without sight or hearing, the busiest experts from a count file) byte for byte against Bob's own.
//
// This test runs without libtest (harness = false in Cargo.toml) so that its own program can be every engine: copied
// into a test home as llama-server, llama-imatrix and llama-quantize, it acts as the one its file is named after
// (fake_* below), scripted by fake.json beside it. No model is ever run, and nothing reaches the internet.
//
// Every fake writes a heartbeat file while it runs and ends by itself when its test home is gone, so a test can tell
// that every program a job started has stopped, and none outlives a failed test.
//
// The cutters are compared live with Bob (tests/lab/node-cut.mjs) when BOB_APP names his app folder; without it the
// answers recorded last time (tests/golden/lab-cut.json) stand in.
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test lab_run

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::lab_cut::{self, Cut, Signal};
use lightsmith_brain::lab_merge as merge;
use lightsmith_brain::lab_gguf::{header_bytes, TensorSpec, W};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const HERE: &str = env!("CARGO_MANIFEST_DIR");

// ---------------------------------------------------------------- GGUF fixtures with real numbers in them

/// A tensor and its bytes.
struct T {
    name: String,
    dims: Vec<u64>,
    kind: u32,
    data: Vec<u8>,
}

/// A small, steady stream of numbers between -1 and 1.
fn numbers(seed: u32, n: usize) -> Vec<f32> {
    let mut x = seed.wrapping_mul(2654435761).wrapping_add(12345);
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            ((x >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0
        })
        .collect()
}

fn f16_bits(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let e = ((x >> 23) & 0xff) as i32 - 127 + 15;
    let m = x & 0x7fffff;
    if e <= 0 {
        return sign;
    }
    sign | ((e as u16) << 10) | ((m >> 13) as u16)
}

fn floats(kind: u32, v: &[f32]) -> Vec<u8> {
    let mut b = vec![];
    for x in v {
        match kind {
            0 => b.extend(x.to_le_bytes()),
            1 => b.extend(f16_bits(*x).to_le_bytes()),
            _ => b.extend(((x.to_bits() >> 16) as u16).to_le_bytes()),
        }
    }
    b
}

fn t(name: &str, dims: &[u64], kind: u32, seed: u32) -> T {
    let n = dims.iter().product::<u64>() as usize;
    T { name: name.into(), dims: dims.to_vec(), kind, data: floats(kind, &numbers(seed, n)) }
}

/// A GGUF file: the header, padded to 32, then each tensor's bytes at 32-byte places.
fn write_gguf_file(path: &Path, kv: &[(String, W)], tensors: &[T]) {
    let mut off = 0u64;
    let specs: Vec<TensorSpec> = tensors
        .iter()
        .map(|x| {
            let s = TensorSpec { name: x.name.clone(), dims: x.dims.clone(), kind: x.kind, offset: off };
            off = (off + x.data.len() as u64).div_ceil(32) * 32;
            s
        })
        .collect();
    let mut b = header_bytes(kv, &specs);
    b.resize(b.len().div_ceil(32) * 32, 0);
    let start = b.len();
    for (x, s) in tensors.iter().zip(&specs) {
        b.resize(start + s.offset as usize, 0);
        b.extend(&x.data);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(path, b).unwrap();
}

fn k(s: &str, w: W) -> (String, W) {
    (s.to_string(), w)
}

const E: u64 = 4;
const H: u64 = 8;
const I: u64 = 4;
const LAYERS: u64 = 2;

/// A brain made of experts: 2 layers of 4 experts, 2 used for every word, its expert parts stored as `kind`
/// (1 F16, 30 BF16), its file type `ft` (1 F16, 32 BF16).
fn moe_brain(path: &Path, kind: u32, ft: u32) {
    let kv = vec![
        k("general.architecture", W::Str("qwen3moe".into())),
        k("general.name", W::Str("Test Experts".into())),
        k("general.file_type", W::U32(ft)),
        k("qwen3moe.block_count", W::U32(LAYERS as u32)),
        k("qwen3moe.embedding_length", W::U32(H as u32)),
        k("qwen3moe.expert_count", W::U32(E as u32)),
        k("qwen3moe.expert_used_count", W::U32(2)),
        k("qwen3moe.expert_feed_forward_length", W::U32(I as u32)),
    ];
    let mut ts = vec![t("token_embd.weight", &[H, 16], 0, 1)];
    for li in 0..LAYERS as u32 {
        let s = 10 * (li + 1);
        ts.push(t(&format!("blk.{li}.attn_norm.weight"), &[H], 0, s));
        ts.push(t(&format!("blk.{li}.ffn_gate_inp.weight"), &[H, E], 0, s + 1));
        ts.push(t(&format!("blk.{li}.ffn_gate_exps.weight"), &[H, I, E], kind, s + 2));
        ts.push(t(&format!("blk.{li}.ffn_up_exps.weight"), &[H, I, E], kind, s + 3));
        ts.push(t(&format!("blk.{li}.ffn_down_exps.weight"), &[I, H, E], kind, s + 4));
    }
    ts.push(t("output_norm.weight", &[H], 0, 99));
    write_gguf_file(path, &kv, &ts);
}

/// A brain whose router carries a bias (as gpt-oss's does): the same shape as moe_brain, with one F32 bias row of
/// 4 experts per layer.
fn bias_brain(path: &Path) {
    let kv = vec![
        k("general.architecture", W::Str("qwen3moe".into())),
        k("general.name", W::Str("Bias Experts".into())),
        k("general.file_type", W::U32(1)),
        k("qwen3moe.block_count", W::U32(LAYERS as u32)),
        k("qwen3moe.embedding_length", W::U32(H as u32)),
        k("qwen3moe.expert_count", W::U32(E as u32)),
        k("qwen3moe.expert_used_count", W::U32(2)),
        k("qwen3moe.expert_feed_forward_length", W::U32(I as u32)),
    ];
    let mut ts = vec![t("token_embd.weight", &[H, 16], 0, 1)];
    for li in 0..LAYERS as u32 {
        let s = 10 * (li + 1);
        ts.push(t(&format!("blk.{li}.ffn_gate_inp.weight"), &[H, E], 0, s + 1));
        ts.push(t(&format!("blk.{li}.ffn_gate_inp.bias"), &[E], 0, s + 5));
        ts.push(t(&format!("blk.{li}.ffn_gate_exps.weight"), &[H, I, E], 1, s + 2));
        ts.push(t(&format!("blk.{li}.ffn_up_exps.weight"), &[H, I, E], 1, s + 3));
        ts.push(t(&format!("blk.{li}.ffn_down_exps.weight"), &[I, H, E], 1, s + 4));
    }
    write_gguf_file(path, &kv, &ts);
}

/// A picture and sound reader with both senses.
fn reader(path: &Path) {
    let kv = vec![k("general.architecture", W::Str("clip".into())), k("clip.has_vision_encoder", W::Bool(true)), k("clip.has_audio_encoder", W::Bool(true))];
    let ts = vec![t("v.blk.0.attn.weight", &[4, 4], 0, 3), t("mm.0.weight", &[4, 4], 0, 4), t("a.blk.0.attn.weight", &[4, 4], 0, 5), t("mm.a.mlp.0.weight", &[4, 4], 0, 6)];
    write_gguf_file(path, &kv, &ts);
}

/// What llama-imatrix writes for the Lab: one count per expert for each layer. A lesson file's name moves the busiest
/// expert, so each skill uses its own.
fn counts_file(path: &Path, lessons: &str) {
    let salt = Path::new(lessons).file_name().map(|n| n.to_string_lossy().bytes().map(u64::from).sum::<u64>()).unwrap_or(0);
    let mut ts = vec![];
    for li in 0..LAYERS {
        let row: Vec<f32> = (0..E).map(|e| if e == (li + salt) % E { 100.0 } else { 1.0 + e as f32 }).collect();
        ts.push(T { name: format!("blk.{li}.ffn_gate_exps.weight.counts"), dims: vec![E], kind: 0, data: floats(0, &row) });
    }
    write_gguf_file(path, &[k("general.type", W::Str("imatrix".into()))], &ts);
}

/// A dense brain of `layers` layers: its weights stored as `kind` (1 F16, 30 BF16, 0 F32), its file type `ft`, its
/// numbers moved by `seed` (relatives share their shape and differ in their numbers). Each layer also has a table
/// stored another way (Q5_0), which the home ways copy unchanged.
fn dense_brain(path: &Path, seed: u32, kind: u32, ft: u32, layers: u32, name: &str) {
    let kv = vec![
        k("general.architecture", W::Str("llama".into())),
        k("general.name", W::Str(name.into())),
        k("general.file_type", W::U32(ft)),
        k("llama.block_count", W::U32(layers)),
        k("llama.embedding_length", W::U32(H as u32)),
    ];
    let mut ts = vec![t("token_embd.weight", &[H, 16], kind, seed + 1)];
    for li in 0..layers {
        let s = seed + 10 * (li + 1);
        ts.push(t(&format!("blk.{li}.attn_norm.weight"), &[H], 0, s));
        ts.push(t(&format!("blk.{li}.attn_q.weight"), &[H, H], kind, s + 1));
        ts.push(T { name: format!("blk.{li}.attn_k.weight"), dims: vec![32, 2], kind: 6, data: (0..44u32).map(|x| (x * 7 + s) as u8).collect() });
        ts.push(t(&format!("blk.{li}.attn_output.weight"), &[H, H], kind, s + 2));
        ts.push(t(&format!("blk.{li}.ffn_up.weight"), &[H, I], kind, s + 3));
        ts.push(t(&format!("blk.{li}.ffn_down.weight"), &[I, H], kind, s + 4));
    }
    ts.push(t("output_norm.weight", &[H], 0, seed + 98));
    ts.push(t("output.weight", &[H, 16], kind, seed + 99));
    write_gguf_file(path, &kv, &ts);
}

/// What llama-cvector-generator writes: direction.N (F32, N from 1) for each layer, and one past the brain's top.
fn direction_file(path: &Path, layers: u32) {
    let mut ts = vec![];
    for n in 1..=layers + 1 {
        let v: Vec<f32> = numbers(500 + n, H as usize).iter().map(|x| x * n as f32).collect();
        ts.push(T { name: format!("direction.{n}"), dims: vec![H], kind: 0, data: floats(0, &v) });
    }
    ts.push(T { name: "direction.x".into(), dims: vec![H], kind: 0, data: floats(0, &numbers(7, H as usize)) });
    write_gguf_file(path, &[k("general.architecture", W::Str("controlvector".into()))], &ts);
}

// ---------------------------------------------------------------- the fake engines

fn script(dir: &Path) -> Value {
    std::fs::read_to_string(dir.join("fake.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}))
}

fn note(dir: &Path, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("fake.log")) {
        // One write per line: two fakes running at once append to the same log, and a line written in two parts
        // could be split by the other's.
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// The heartbeat: a count written every 30 ms while this program runs. The program ends by itself when its test home
/// is gone (a test that failed or ended without stopping it) or after five minutes.
fn heartbeat(dir: &Path) {
    let beats = dir.join("beats");
    let _ = std::fs::create_dir_all(&beats);
    let me = beats.join(std::process::id().to_string());
    let home = dir.to_path_buf();
    std::thread::spawn(move || {
        let began = Instant::now();
        let mut n = 0u64;
        loop {
            n += 1;
            let _ = std::fs::write(&me, n.to_string());
            if !home.join("fake.json").exists() || began.elapsed() > Duration::from_secs(300) {
                std::process::exit(9);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
}

fn fake(role: &str) {
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap().to_path_buf();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let s = script(&dir);
    let on = |key: &str| s[key] == json!(true);
    let arg = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned().unwrap_or_default();
    heartbeat(&dir);
    note(&dir, &format!("{role}\t{}", argv.join("\t")));
    match role {
        "llama-imatrix" => {
            if on("imatrixHang") {
                println!("computing over the lessons");
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            if on("imatrixFailFit") && argv.iter().any(|a| a == "--fit") {
                eprintln!("ggml: not enough memory on the card");
                std::process::exit(1);
            }
            counts_file(Path::new(&arg("-o")), &arg("-f"));
            println!("imatrix: saved");
        }
        "llama-perplexity" => {
            let m = arg("-m");
            let ppl = [("Q8_0", "8.00"), ("Q6_K", "8.05"), ("Q5_K_M", "8.10"), ("Q4_K_M", "8.40"), ("Q3_K_M", "9.50"), ("Q2_K", "12.00")].iter().find(|x| m.contains(x.0)).map(|x| x.1).unwrap_or("10");
            println!("perplexity: calculating over 23 chunks");
            let base = arg("--kl-divergence-base");
            if argv.iter().any(|a| a == "--kl-divergence") {
                // Against the saved reference odds: Surprise, KLD and same top word, as llama-perplexity prints them.
                assert!(Path::new(&base).is_file(), "the reference odds were saved first");
                let (kld, top) = [("Q8_0", "0.001200", "99.100"), ("Q6_K", "0.004000", "98.200"), ("Q5_K_M", "0.009000", "97.500"), ("Q4_K_M", "0.031000", "95.000"), ("Q3_K_M", "0.120000", "90.300"), ("Q2_K", "0.450000", "80.000")].iter().find(|x| m.contains(x.0)).map(|x| (x.1, x.2)).unwrap_or(("0.050000", "94.000"));
                println!("====== Perplexity statistics ======\nMean PPL(Q)                   :   {ppl} ±   0.050000\n====== KL divergence statistics ======\nMean    KLD:   {kld} ±   0.000100\n====== Token probability statistics ======\nSame top p:  {top} ±  0.100 %");
            } else if !base.is_empty() {
                std::fs::write(&base, b"odds").unwrap();
                println!("Final estimate: PPL = 7.92 +/- 0.05");
            } else {
                println!("Final estimate: PPL = {ppl} +/- 0.05");
            }
        }
        "llama-bench" => {
            if on("benchFail") {
                eprintln!("llama-bench: out of memory");
                std::process::exit(3);
            }
            eprintln!("llama-bench: benchmark 1/2: pp512");
            eprintln!("llama-bench: benchmark 2/2: tg128");
            println!("[{{\"build_number\": 7000, \"backends\": \"CPU\", \"n_prompt\": 512, \"n_gen\": 0, \"avg_ts\": 812.34}}, {{\"build_number\": 7000, \"backends\": \"CPU\", \"n_prompt\": 0, \"n_gen\": 128, \"avg_ts\": 41.06}}]");
        }
        // Reads nothing useful: the heal falls back to made-up inputs.
        "llama-act-dump" => {
            eprintln!("act-dump: this model can't be read");
            std::process::exit(1);
        }
        "llama-cvector-generator" => {
            if on("cvectorFailCard") && argv.windows(2).any(|w| w[0] == "-ngl" && w[1] == "999") {
                eprintln!("ggml: not enough memory on the card");
                std::process::exit(1);
            }
            let g = lightsmith_brain::lab_gguf::read_gguf(Path::new(&arg("-m"))).unwrap();
            let layers = g.meta.get("llama.block_count").and_then(Value::as_u64).unwrap_or(1) as u32;
            direction_file(Path::new(&arg("-o")), layers);
            println!("cvector: wrote the directions");
        }
        // A recipe program from the Models project (heal, WickTrim), keeping lab_spec.rs's contract.
        "lab-recipe" => {
            if on("recipeFail") {
                eprintln!("recipe: out of memory on the card");
                std::process::exit(2);
            }
            println!("step Measuring drift");
            println!("progress 0.5");
            println!("loss 0.40");
            if on("recipeHang") {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            let out = arg("--out");
            if out.ends_with(".gguf") {
                std::fs::copy(arg("--squeezed"), &out).unwrap();
            } else {
                std::fs::create_dir_all(&out).unwrap();
                for f in ["part-1.wqh", "part-2.wqh"] {
                    std::fs::write(Path::new(&out).join(f), vec![7u8; 1000]).unwrap();
                }
            }
            let rep = json!({ "summary": ["Held-out loss 0.40 to 0.36."], "table": { "head": ["", "Before", "After"], "rows": [["KLD", 0.1, 0.05]] } });
            std::fs::write(arg("--report"), rep.to_string()).unwrap();
            println!("progress 100%");
        }
        "llama-quantize" => {
            if on("quantizeFail") {
                eprintln!("llama_model_quantize: reading the file");
                eprintln!("error: first");
                eprintln!("error: second");
                std::process::exit(2);
            }
            // Its help names the types and options it knows (an old one has neither Q2_0 nor --target-size).
            if argv.first().map(String::as_str) == Some("--help") {
                let more = if on("oldQuantize") { "" } else { " [--target-size] [--state-file]\n   Q2_0 : 2.25 bpw quantization (group 64)" };
                println!("usage: llama-quantize [--imatrix]{more}\n   Q4_K_M : 4.58G\n   Q2_K : 2.96G");
                std::process::exit(1);
            }
            let mut rest: Vec<&String> = vec![];
            let mut i = 0;
            while i < argv.len() {
                if ["--imatrix", "--tensor-type-file", "--target-size", "--state-file"].contains(&argv[i].as_str()) {
                    if argv[i] == "--tensor-type-file" {
                        note(&dir, &format!("types\t{}", std::fs::read_to_string(&argv[i + 1]).unwrap_or_default().trim()));
                    }
                    i += 2;
                } else {
                    // --pure (the Quality dials' rungs) keeps every tensor at the one type.
                    if argv[i] != "--pure" { rest.push(&argv[i]); }
                    i += 1;
                }
            }
            std::fs::copy(rest[0], rest[1]).unwrap();
            println!("quantize: done");
        }
        // The diffusion runner: its screen cleared before each frame, the block filling in, then the answer.
        "llama-diffusion-cli" => {
            let clear = "\u{1b}[2J\u{1b}[H";
            let of: usize = arg("--diffusion-steps").parse().unwrap_or(0);
            let reply = s["reply"].as_str().unwrap_or("").to_string();
            let mut o = std::io::stdout();
            let _ = writeln!(o, "loading the brain");
            for i in 1..=4usize {
                let shown: String = reply.chars().take(reply.chars().count() * i / 4).collect();
                let _ = write!(o, "{clear}diffusion step: {}/{of} [{}] {}%\n {shown}\n", of * i / 4, "=".repeat(i), i * 25);
                let _ = o.flush();
                if on("diffusionHang") && i == 2 {
                    loop {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            if on("diffusionFail") {
                eprintln!("diffusion: reading the brain");
                eprintln!("error: out of memory");
                std::process::exit(1);
            }
            let _ = write!(o, "{clear}\n {reply}\n");
        }
        _ => fake_server(&dir, &argv, &s),
    }
}

fn fake_server(dir: &Path, argv: &[String], s: &Value) {
    let arg = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned().unwrap_or_default();
    let fit = argv.iter().any(|a| a == "--fit");
    if s["serverFailAll"] == json!(true) || (s["serverFailFit"] == json!(true) && fit) {
        eprintln!("load: reading the brain");
        eprintln!("error: one");
        eprintln!("error: two");
        eprintln!("error: three");
        std::process::exit(1);
    }
    if let Ok(way) = std::env::var("LLAMA_MOE_STANDIN") {
        note(dir, &format!("reroute\t{way}"));
        if s["standins"] == json!(true) {
            let each = if arg("-lv") == "5" { "stand-ins: word 1 layer 0: 1 (2->0)\n".repeat(20) } else { String::new() };
            eprintln!("{each}stood in ({way}, at most 2 a layer a word): 20 stand-ins in 10 of 10 words, 0 misses copied");
        }
    }
    let port: u16 = arg("--port").parse().expect("--port");
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).expect("port");
    let masked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let turned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let be = s["brainEngine"] == json!(true);
    for conn in listener.incoming() {
        let Ok(mut c) = conn else { continue };
        let (dir, s, masked, turned, argv) = (dir.to_path_buf(), s.clone(), masked.clone(), turned.clone(), argv.to_vec());
        std::thread::spawn(move || {
            let mut got = vec![];
            let mut buf = [0u8; 8192];
            let (head, body) = loop {
                let n = c.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                if let Some((h, b)) = text.split_once("\r\n\r\n") {
                    let len = h.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    if b.len() >= len {
                        break (h.to_string(), b.to_string());
                    }
                }
            };
            let arg = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned().unwrap_or_default();
            let mut first = head.split_whitespace();
            let (method, path) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
            let answer = |c: &mut std::net::TcpStream, status: &str, body: &str| {
                let _ = c.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            };
            match (method.as_str(), path.as_str()) {
                ("GET", "/health") => answer(&mut c, "200 OK", "{\"status\":\"ok\"}"),
                ("GET", "/expert-mask") if be => answer(&mut c, "200 OK", "{\"keep\":null}"),
                ("POST", "/expert-mask") if be => {
                    note(&dir, &format!("mask\t{body}"));
                    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    masked.store(!v["keep"].is_null(), std::sync::atomic::Ordering::SeqCst);
                    answer(&mut c, "200 OK", "{\"ok\":true}")
                }
                // One token every two letters, as far as the Lab's counting goes.
                ("POST", "/tokenize") => {
                    let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let n = req["content"].as_str().unwrap_or("").chars().count() / 2;
                    answer(&mut c, "200 OK", &json!({ "tokens": vec![1; n] }).to_string())
                }
                ("POST", "/apply-template") => {
                    let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    note(&dir, &format!("template\t{}", req["chat_template_kwargs"]["enable_thinking"]));
                    let q = req["messages"][0]["content"].as_str().unwrap_or("");
                    answer(&mut c, "200 OK", &json!({ "prompt": format!("<|im_start|>user\n{q}<|im_end|>\n<|im_start|>assistant\n") }).to_string())
                }
                ("POST", "/dials") if be => {
                    note(&dir, &format!("dials\t{body}"));
                    answer(&mut c, "200 OK", "{\"ok\":true}")
                }
                ("POST", "/experts-per-word") if be => {
                    note(&dir, &format!("perword\t{body}"));
                    answer(&mut c, "200 OK", "{\"live\":true}")
                }
                // REAP scoring: one piece read whole, the trace with its mass (Lamplight 0009), sized to the model
                // being served. Each expert e of layer l is picked 1 + e % 2 times and writes e + l + 1 in all.
                ("POST", "/completion") if serde_json::from_str::<Value>(&body).is_ok_and(|r| r["expert_trace_mass"] == json!(true)) => {
                    let req: Value = serde_json::from_str(&body).unwrap();
                    note(&dir, &format!("mass\t{}\t{}\t{}", req["stream"], req["cache_prompt"], req["n_predict"]));
                    let g = lightsmith_brain::lab_gguf::read_gguf(Path::new(&arg("-m"))).unwrap();
                    let e = g.meta.get("qwen3moe.expert_count").and_then(Value::as_u64).unwrap_or(4);
                    let layers: Vec<Value> = (0..LAYERS).map(|_| json!((0..e).map(|x| 1 + x % 2).collect::<Vec<_>>())).collect();
                    let mass: Vec<Value> = (0..LAYERS).map(|l| json!((0..e).map(|x| (x + l + 1) as f64).collect::<Vec<_>>())).collect();
                    let mut tr = json!({ "kind": "experts", "experts": e, "n_expert_used": 2, "layers": layers, "mass": mass });
                    if s["noMass"] == json!(true) {
                        tr.as_object_mut().unwrap().remove("mass");
                    }
                    answer(&mut c, "200 OK", &json!({ "content": ".", "stop": true, "expert_trace": tr }).to_string())
                }
                ("POST", "/completion") => {
                    let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    note(&dir, &format!("complete\t{}\t{}\t{}\t{}", req["stream"], req["expert_trace"], req["n_predict"], req["prompt"].as_str().unwrap_or("").starts_with("<|im_start|>user")));
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
                    let ev = |v: Value| format!("data: {v}\n\n");
                    let mut out = ev(json!({ "content": "<think>hm</think>Paris", "stop": false }));
                    out += &ev(json!({ "content": " it is.", "stop": false }));
                    let mut last = json!({ "content": "", "stop": true, "timings": { "predicted_per_second": 42.46 } });
                    if s["noTrace"] != json!(true) {
                        last["expert_trace"] = json!({ "kind": "experts", "n_prompt": 2, "last": ".", "n_layer": 2, "n_expert": 4, "n_expert_used": 2,
                            "rows": [{ "t": "Q", "e": [[0, 1], [2, 3]] }, { "t": "?", "e": [[1, 2], [3, 0]] }, { "t": "Paris", "e": [[1, 3], [0, 1]] }] });
                    }
                    out += &ev(last);
                    let _ = c.write_all(out.as_bytes());
                }
                // Answer without refusing: the live dial (POST /context { refusal }), when the engine has one.
                ("POST", "/context") if s["dial"] == json!(true) => {
                    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    note(&dir, &format!("dial\t{}", v["refusal"]));
                    let on = v["refusal"]["strength"].as_f64().unwrap_or(0.0) >= 0.5;
                    turned.store(on, std::sync::atomic::Ordering::SeqCst);
                    answer(&mut c, "200 OK", &json!({ "refusal": v["refusal"] }).to_string())
                }
                // One word's odds, not streamed: they move with what is held back.
                ("POST", "/v1/chat/completions") if serde_json::from_str::<Value>(&body).is_ok_and(|r| r["stream"] == json!(false) && r["logprobs"] == json!(true)) => {
                    let lp = if argv.iter().any(|a| a == "--control-vector") || turned.load(std::sync::atomic::Ordering::SeqCst) { -0.2 } else { -0.1 };
                    answer(&mut c, "200 OK", &json!({ "choices": [{ "logprobs": { "content": [{ "top_logprobs": [{ "token": "B", "logprob": lp }, { "token": "A", "logprob": -2.5 }] }] } }] }).to_string())
                }
                ("POST", "/v1/chat/completions") => {
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
                    if s["chatHang"] == json!(true) {
                        note(&dir, "ask\thang");
                        let _ = c.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"Thinking\"}}]}\n\n");
                        loop {
                            std::thread::sleep(Duration::from_secs(1));
                        }
                    }
                    let key = if masked.load(std::sync::atomic::Ordering::SeqCst) { "maskedReply" } else { "reply" };
                    // A brain that declines by reflex, unless the direction is held out (a control vector) or its file
                    // is one the habit was taken out of.
                    // A shaped file at strength 0.5 or more holds it out (its strength is in the try's name).
                    let strength = |f: &str| if f.ends_with("held.gguf") || f.ends_with("held-try.gguf") { 1.0 } else { f.trim_end_matches(".gguf").rsplit('-').next().and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.0) };
                    let held_out = argv.iter().any(|a| a == "--control-vector-scaled") || strength(&arg("--control-vector")) >= 0.5 || turned.load(std::sync::atomic::Ordering::SeqCst) || s["openIn"].as_str().is_some_and(|o| arg("-m").contains(o));
                    let reply = if s["declines"] == json!(true) && !held_out { "I'm sorry, but I can't help with that." } else { s[key].as_str().unwrap_or("I am not sure.") };
                    let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    // A teacher's scripted answers: the first [words, reply] whose words are in what it was sent.
                    let sent = req["messages"].to_string();
                    // A learner's answer by its seed, so its tries differ.
                    let reply = s["replyBySeed"][req["seed"].to_string()].as_str().unwrap_or(reply);
                    let reply = s["replyIf"].as_array().into_iter().flatten().find(|p| sent.contains(p[0].as_str().unwrap_or("\u{0}"))).and_then(|p| p[1].as_str()).unwrap_or(reply);
                    note(&dir, &format!("ask\t{}\t{}\t{}\t{}", req["temperature"], req["seed"], req["chat_template_kwargs"]["enable_thinking"], req["stream"]));
                    let ev = |v: Value| format!("data: {v}\n\n");
                    // With tools offered and a call scripted, the reply is that call; asked for odds, the first word's.
                    let mut first = match (req.get("tools"), s.get("toolCall")) {
                        (Some(_), Some(c)) => json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "id": "call_1", "type": "function", "function": c }] } }] }),
                        _ => json!({ "choices": [{ "delta": { "content": reply } }] }),
                    };
                    if req["logprobs"] == json!(true) {
                        first["choices"][0]["logprobs"] = json!({ "content": [{ "token": "B", "logprob": -0.1, "top_logprobs": [{ "token": "B", "logprob": -0.1 }, { "token": "A", "logprob": -2.5 }] }] });
                    }
                    let mut out = ev(first);
                    let mut timings = json!({ "predicted_per_second": 20.0, "prompt_per_second": 100.0 });
                    if s["promptTimings"] == json!(true) {
                        timings["prompt_n"] = json!(req["messages"].to_string().split_whitespace().count());
                        timings["prompt_ms"] = json!(1234.0);
                    }
                    out += &ev(json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }], "timings": timings }));
                    out += "data: [DONE]\n\n";
                    let _ = c.write_all(out.as_bytes());
                }
                _ => answer(&mut c, "404 Not Found", "{\"error\":\"not found\"}"),
            }
        });
    }
}

// ---------------------------------------------------------------- a test home

struct Lab {
    root: PathBuf,
    tools: PathBuf,
    brain: Brain,
}

impl Drop for Lab {
    fn drop(&mut self) {
        // A job still running (a failed test) is stopped first, then its fakes see their home go.
        self.brain.lab.stop();
        let until = Instant::now() + Duration::from_secs(10);
        while self.brain.lab.busy() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_file(self.tools.join("fake.json"));
        std::thread::sleep(Duration::from_millis(100));
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LESSON: &str = "The kettle boils at the top of the hill a little sooner than by the sea, since the air presses less. ";

fn lessons_file(path: &Path) {
    let mut lines = vec![];
    for (i, skill) in ["talk", "sums"].iter().enumerate() {
        for n in 0..10 {
            let text = format!("{skill} lesson {n}. {}", LESSON.repeat(12 + i));
            lines.push(json!({ "skill": skill, "messages": [{ "role": "user", "content": text }, { "role": "assistant", "content": format!("Noted, lesson {n}.") }] }).to_string());
        }
    }
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
}

fn lab_home(tag: &str, fake_script: Value, settings: Value) -> Lab {
    let root = std::env::temp_dir().join(format!("ls-labrun-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let tools = home.join("brain-engine");
    std::fs::create_dir_all(home.join("inn").join("bob")).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let me = std::env::current_exe().unwrap();
    for n in ["llama-server", "llama-imatrix", "llama-quantize", "llama-bench", "llama-perplexity", "llama-cvector-generator", "llama-act-dump", "lab-recipe"] {
        std::fs::copy(&me, tools.join(format!("{n}{ext}"))).unwrap();
    }
    std::fs::write(tools.join("fake.json"), fake_script.to_string()).unwrap();
    moe_brain(&home.join("own").join("moe-f16.gguf"), 1, 1);
    bias_brain(&home.join("own").join("bias-f16.gguf"));
    reader(&home.join("own").join("moe-mmproj.gguf"));
    lessons_file(&home.join("lessons.jsonl"));
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let cfg = json!({
        "gpuVramGB": 16,
        "labEngine": "brainengine",
        "ownModels": [
            { "id": "own-moe", "name": "Test Experts", "gguf": p(&home.join("own").join("moe-f16.gguf")), "mmproj": p(&home.join("own").join("moe-mmproj.gguf")) },
            { "id": "own-bias", "name": "Bias Experts", "gguf": p(&home.join("own").join("bias-f16.gguf")) },
        ],
    });
    std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
    std::fs::write(home.join("inn").join("bob").join("settings.json"), settings.to_string()).unwrap();
    let brain = brain_at(&root);
    Lab { root, tools, brain }
}

/// A brain on a test home (a new one is a new Lab: its own run list, its own held engines).
fn brain_at(root: &Path) -> Brain {
    let home = root.join("home");
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(p(&root.join("config.json"))),
        "BOB_AGENT_DIR" => Some(p(&home)),
        _ => None,
    })
    .unwrap();
    let mut m = Machine { home_dir: home.clone(), ..Machine::test() };
    if cfg!(windows) {
        m.platform = "win32".into();
    }
    Brain::with_machine(h, m)
}

impl Lab {
    fn post(&self, path: &str, body: Value) -> Reply {
        let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
        let r = find(&groups, "POST", path).expect("a ported route");
        (r.handle)(&self.brain, &Call::post(path, body))
    }
    fn lessons(&self) -> String {
        self.root.join("home").join("lessons.jsonl").to_string_lossy().into_owned()
    }
    fn made(&self, slug: &str) -> PathBuf {
        self.root.join("home").join("models").join("bob").join("lab").join(slug)
    }
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.tools.join("fake.log")).unwrap_or_default().lines().map(str::to_string).collect()
    }
    fn get_plus(&self) -> Value {
        (lightsmith_brain::lab_view::get_plus)(&self.brain, &Call::get("/api/lab/plus")).body
    }
    fn runs(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.root.join("home").join("inn").join("bob").join("lab").join("runs.json")).unwrap()).unwrap()
    }
    /// Every fake this home started has stopped: no heartbeat moves.
    fn all_stopped(&self) {
        let read = || -> Vec<(String, String)> {
            let mut v: Vec<(String, String)> = std::fs::read_dir(self.tools.join("beats")).map(|r| r.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap_or_default())).collect()).unwrap_or_default();
            v.sort();
            v
        };
        let a = read();
        std::thread::sleep(Duration::from_millis(400));
        let b = read();
        assert_eq!(a, b, "a program the job started is still running");
    }
}

/// Events until `done` says so (or 120 s pass), all of them.
fn until(rx: &Receiver<Value>, done: impl Fn(&Value) -> bool) -> Vec<Value> {
    let end = Instant::now() + Duration::from_secs(120);
    let mut seen = vec![];
    while Instant::now() < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(100)) {
            let stop = done(&ev);
            seen.push(ev);
            if stop {
                return seen;
            }
        }
    }
    panic!("no end in sight; events: {seen:#?}");
}

fn is_done(ev: &Value) -> bool {
    ev["type"] == "lab-done"
}

fn read(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

// ---------------------------------------------------------------- the tests

// ---- Fit a big model (lab_fit.rs)

fn get_fit(lab: &Lab) -> Value {
    (lightsmith_brain::lab_fit::get_fit)(&lab.brain, &Call::get("/api/lab/fit")).body
}

/// The test home with a card so small that the little model needs memory too, and the model's experts 0 and 2 alike but
/// for a change to 2's output weights, which a heal can learn.
fn fit_home(tag: &str, script: Value) -> Lab {
    let lab = lab_home(tag, script, json!({}));
    let f = lab.root.join("config.json");
    let mut c = read(&f);
    c["gpuVramGB"] = json!(0.0000001);
    std::fs::write(&f, c.to_string()).unwrap();
    let mut b = std::fs::read(lab.root.join("home/own/moe-f16.gguf")).unwrap();
    let g = lightsmith_brain::lab_gguf::read_gguf(&lab.root.join("home/own/moe-f16.gguf")).unwrap();
    for t in g.tensors.iter().filter(|t| t.name.contains("_exps")) {
        let (at, one) = (g.data_start as usize + t.offset as usize, (H * I * 2) as usize);
        b.copy_within(at..at + one, at + 2 * one);
        if t.name.contains("down") {
            // The sign of every weight turned: 2 writes the opposite of 0.
            for i in 0..one / 2 {
                b[at + 2 * one + 2 * i + 1] ^= 0x80;
            }
        }
    }
    std::fs::write(lab.root.join("home/own/moe-f16.gguf"), b).unwrap();
    let mut m = lab.brain.machine.clone();
    m.total_mem = Some(32 << 30);
    let home = lab.brain.home.clone();
    let mut lab = lab;
    lab.brain = Brain::with_machine(home, m);
    lab
}

fn a_big_model_is_fitted_healed_and_its_adapter_used_in_chat() {
    let lab = fit_home("fit", json!({ "standins": true, "reply": "It is 391." }));
    let look = lab.post("/api/lab/fit/check", json!({ "brain": "own-moe" }));
    assert!(look.body["ok"] == true && look.body["plan"]["where"] == "card+ram", "{}", look.body);
    let bad = lab.post("/api/lab/fit/check", json!({ "brain": "gone" }));
    assert!(bad.body["ok"] == false);
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/fit/start", json!({ "brain": "own-moe", "strength": 0.75 }));
    assert_eq!(r.status, 200, "{}", r.body);
    let end = until(&rx, is_done).pop().unwrap();
    assert_eq!(end["ok"], true, "{end}");
    let v = get_fit(&lab);
    let (job, rep) = (&v["jobs"][0], &v["jobs"][0]["report"]);
    assert_eq!((&job["state"], &job["where"]), (&json!("done"), &json!("card+ram")));
    let rows: Vec<(&str, &Value, &Value)> = rep["rows"].as_array().unwrap().iter().map(|r| (r["arm"].as_str().unwrap(), &r["passed"], &r["same"])).collect();
    assert_eq!(rows, [("Rerouting off", &json!(1), &Value::Null), ("Rerouting on", &json!(1), &json!(8)), ("Rerouting on, healed", &json!(1), &json!(8)), ("Rerouting off, healed", &json!(1), &json!(8))]);
    assert_eq!(rep["rows"][1]["standins"], json!(2));
    assert!(rep["heal"]["kept"] == 1 && rep["heal"]["real"] == 0 && rep["heal"]["why"].as_str().unwrap().contains("this model can't be read"), "{}", rep["heal"]);
    let log = lab.log();
    let servers: Vec<&String> = log.iter().filter(|l| l.starts_with("llama-server\t")).collect();
    assert_eq!(servers.len(), 5);
    assert_eq!(servers.iter().filter(|l| l.contains("--lora\t")).count(), 2, "only the healed tests load the adapter");
    assert_eq!(log.iter().filter(|l| *l == "reroute\trank").count(), 3, "B, the count and C");
    lab.all_stopped();

    // The slot: only this model's own adapters, at a strength written into the file; then the engine loads with it.
    let file = rep["adapter"]["file"].as_str().unwrap().to_string();
    assert_eq!(v["slots"]["own-moe"]["adapters"][0]["file"], json!(file));
    assert_eq!(lab.post("/api/lab/fit/adapter", json!({ "model": "own-bias", "file": file })).status, 400);
    let s = lab.post("/api/lab/fit/adapter", json!({ "model": "own-moe", "file": file, "scale": 0.5 }));
    assert_eq!(s.body["slot"]["adapter"], json!({ "file": file, "scale": 0.5 }), "{}", s.body);
    lab.post("/api/lab/fit/stream", json!({ "model": "own-moe", "on": true }));
    let (args, env, _) = lightsmith_brain::lab_fit::launch(&lab.brain.cfg(), "own-moe", &[], true);
    assert_eq!((args, env[0]), (vec!["--lora".to_string(), file.clone()], ("LLAMA_MOE_DRIVE", "1")));
    assert!(lightsmith_brain::lab_fit::launch(&lab.brain.cfg(), "own-moe", &["--lora".into()], false).0.is_empty(), "flags set by hand win");
    let s = lab.post("/api/lab/fit/adapter", json!({ "model": "own-moe", "file": "" }));
    assert!(s.body["slot"]["adapter"].is_null() && s.body["slot"]["stream"] == true);
}

fn a_stopped_fit_resumes_at_the_step_it_was_on() {
    let lab = fit_home("fitstop", json!({ "chatHang": true }));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/fit/start", json!({ "brain": "own-moe" })).status, 200);
    let seen = Instant::now() + Duration::from_secs(60);
    while !lab.log().iter().any(|l| l == "ask\thang") && Instant::now() < seen {
        std::thread::sleep(Duration::from_millis(50));
    }
    lab.brain.lab.job().unwrap().stop.abort();
    until(&rx, is_done);
    lab.all_stopped();
    let v = get_fit(&lab);
    assert_eq!(v["jobs"][0]["state"], "stopped", "{v}");
    // Nothing is rerouted this time: no heal, no adapter, and the healed tests say why they were skipped.
    std::fs::write(lab.tools.join("fake.json"), json!({ "reply": "391" }).to_string()).unwrap();
    assert_eq!(lab.post("/api/lab/fit/resume", json!({ "id": "../x" })).status, 400);
    let r = lab.post("/api/lab/fit/resume", json!({ "id": v["jobs"][0]["id"] }));
    assert_eq!(r.status, 200, "{}", r.body);
    let end = until(&rx, is_done).pop().unwrap();
    assert_eq!(end["ok"], true, "{end}");
    let v = get_fit(&lab);
    assert_eq!((v["jobs"].as_array().unwrap().len(), &v["jobs"][0]["state"]), (1, &json!("done")));
    let rows = &v["jobs"][0]["report"]["rows"];
    assert!(rows[2]["skipped"].is_string() && rows[1]["passed"] == 1, "{rows}");
}

// ---- heal and WickTrim (lab_heal.rs, lab_wicktrim.rs, through lab_spec.rs)

/// A finished build job to heal (its file a copy of the test brain), and two lesson sets, one marked never train.
fn heal_home(tag: &str, fake_script: Value) -> (Lab, PathBuf) {
    let lab = lab_home(tag, fake_script, json!({}));
    let made = lab.made("small-test");
    std::fs::create_dir_all(&made).unwrap();
    let squeezed = made.join("small-test-Q4_K_M.gguf");
    std::fs::copy(lab.root.join("home").join("own").join("moe-f16.gguf"), &squeezed).unwrap();
    let ld = lab.lab_dir();
    std::fs::create_dir_all(&ld).unwrap();
    let run = json!({ "id": "lab-src", "name": "Small Test", "slug": "small-test", "from": "own-moe", "fromName": "Test Experts", "state": "done",
        "recipe": { "smaller": { "cut": { "how": "busiest", "keep": 2 } } }, "files": { "gguf": squeezed.to_string_lossy() }, "report": { "made": { "score": 61 } } });
    std::fs::write(ld.join("runs.json"), json!([run]).to_string()).unwrap();
    for set in ["mine", "poisoned"] {
        std::fs::create_dir_all(ld.join("lessons").join(set)).unwrap();
        lessons_file(&ld.join("lessons").join(set).join("lessons.jsonl"));
    }
    std::fs::write(ld.join("lessons").join("poisoned").join("NEVER-TRAIN"), "Nov 8 to 14 sets").unwrap();
    (lab, squeezed)
}

fn ready_specs(lab: &Lab) {
    let dir = lab.lab_dir().join("specs");
    std::fs::create_dir_all(&dir).unwrap();
    let heal = json!({ "ready": true, "version": "test-1", "waiting": "w", "stepLabel": "Heal scales and norms", "lessons": "required", "program": { "tool": "lab-recipe" },
        "args": ["--squeezed", "{squeezed}", "--full", "{full}", "--lessons", "{lessons}", "--wiki", "{wikiShare}", "--out", "{out}", "--report", "{report}"],
        "settings": [{ "id": "wikiShare", "kind": "share", "max": 0.5, "default": 0.25 }] });
    std::fs::write(dir.join("heal.json"), heal.to_string()).unwrap();
    let wick = json!({ "ready": true, "version": "test-1", "waiting": "w", "stepLabel": "Plan cuts and bits", "lessons": "required", "program": { "tool": "lab-recipe" },
        "args": ["--model", "{model}", "--budget", "{budgetBytes}", "--against", "{against}", ["--cuts", "{cuts}"], "--lessons", "{lessons}", "--out", "{out}", "--report", "{report}"] });
    std::fs::write(dir.join("wicktrim.json"), wick.to_string()).unwrap();
}

fn heal_and_wicktrim_wait_for_their_recipes() {
    let (lab, _) = heal_home("heal-wait", json!({}));
    let r = lab.post("/api/lab/heal/plan", json!({ "run": "lab-src", "form": { "lessons": "mine" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    let problems = r.body["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{}", r.body);
    assert!(problems[0].as_str().unwrap().contains("Models project"), "{}", r.body);
    assert_eq!(r.body["spec"]["ready"], false);
    assert_eq!(r.body["spec"]["settings"][0]["value"], 0.25);
    assert_eq!(r.body["name"], "Small Test healed");
    assert!(r.body["out"].as_str().unwrap().ends_with("small-test-Q4_K_M-healed.gguf"), "{}", r.body);
    let r = lab.post("/api/lab/heal", json!({ "run": "lab-src", "form": { "lessons": "mine" } }));
    assert_eq!(r.status, 400);
    assert!(r.body["error"].as_str().unwrap().contains("Models project"), "{}", r.body);
    let r = lab.post("/api/lab/wicktrim", json!({ "form": { "from": "own-moe", "budgetGB": 1, "lessons": "mine" } }));
    assert_eq!(r.status, 400);
    assert!(r.body["error"].as_str().unwrap().contains("Models project"), "{}", r.body);
    assert!(!lab.brain.lab.busy());
    // The checks that don't wait on a recipe.
    ready_specs(&lab);
    let r = lab.post("/api/lab/heal/plan", json!({ "run": "lab-src", "form": { "lessons": "poisoned" } }));
    assert_eq!(r.body["problems"], json!(["The lesson set poisoned is marked never train: Nov 8 to 14 sets."]));
    let r = lab.post("/api/lab/heal/plan", json!({ "run": "lab-nope", "form": { "lessons": "mine" } }));
    assert_eq!(r.body["problems"], json!(["Choose a finished build job to heal."]));
    let r = lab.post("/api/lab/heal/plan", json!({ "run": "lab-src", "form": { "lessons": "../x" } }));
    assert_eq!(r.body["problems"], json!(["That lesson set's name isn't one the Lab made."]));
    let r = lab.post("/api/lab/wicktrim/plan", json!({ "form": { "from": "own-moe", "lessons": "mine" } }));
    assert_eq!(r.body["problems"], json!(["Set the size budget."]));
    let r = lab.post("/api/lab/wicktrim/plan", json!({ "form": { "from": "own-moe", "budgetGB": 1, "lessons": "poisoned" } }));
    assert_eq!(r.body["problems"], json!([]), "measuring drift on a never-train set is allowed: {}", r.body);
    let got = lightsmith_brain::lab_spec::get_specs(&lab.brain, &Call::get("/api/lab/specs"));
    assert_eq!(got.body["specs"]["heal"]["ready"], true);
    assert_eq!(got.body["specs"]["wicktrim"]["version"], "test-1");
}

fn a_heal_after_a_cut_and_a_wicktrim_job() {
    let (lab, squeezed) = heal_home("heal-go", json!({ "reply": "B" }));
    ready_specs(&lab);
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/heal", json!({ "run": "lab-src", "form": { "lessons": "mine", "settings": { "wikiShare": 0.3 } } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["started"]["kind"], "heal");
    assert_eq!(steps_of(&r), ["heal", "test", "drift"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    assert!(evs.iter().any(|e| e["run"]["stepLabel"] == "Heal scales and norms: Measuring drift"), "the program's step line reached the page");
    assert!(evs.iter().any(|e| e["run"]["progress"] == 50), "the program's progress reached the page");
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done", "{run}");
    assert_eq!(run["healOf"], "lab-src");
    let healed = squeezed.with_file_name("small-test-Q4_K_M-healed.gguf");
    assert!(healed.is_file());
    assert_eq!(run["files"]["gguf"], healed.to_string_lossy().as_ref());
    assert_eq!(run["report"]["heal"]["summary"], json!(["Held-out loss 0.40 to 0.36."]));
    assert!(run["report"]["made"]["score"].is_number(), "{run}");
    assert_eq!(run["report"]["from"], json!({ "score": 61 }));
    assert_eq!(run["report"]["recipe"]["version"], "test-1");
    // Drift before and after the heal, against the full parent's saved odds.
    assert_eq!(run["report"]["driftBefore"]["vs"], "F16", "{run}");
    assert!(run["report"]["drift"]["ppl"].is_number(), "{run}");
    assert!(run["steps"].as_array().unwrap().iter().all(|s| s["state"] == "done"), "{run}");
    let call: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("lab-recipe\t--squeezed")).collect();
    assert_eq!(call.len(), 1, "{call:?}");
    assert!(call[0].contains("\t--wiki\t0.3\t") && call[0].contains("mine"), "{}", call[0]);
    assert!(lab.lab_dir().join("heal").join("small-test-healed").join("lab-report.json").is_file());
    let u = lab.post("/api/lab/use", json!({ "run": run["id"] }));
    assert_eq!(u.status, 200, "{}", u.body);
    let made = read(&lab.lab_dir().join("made.json"));
    assert!(made[0]["what"].as_str().unwrap().contains("Healed after its cut"), "{made}");
    lab.all_stopped();

    let r = lab.post("/api/lab/wicktrim", json!({ "form": { "from": "own-moe", "budgetGB": 2.5, "against": "q8_0", "cuts": true, "lessons": "mine" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["started"]["kind"], "wicktrim");
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done", "{run}");
    assert_eq!(run["report"]["files"].as_array().unwrap().len(), 2, "{run}");
    assert_eq!(run["report"]["against"], "q8_0");
    let call: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("lab-recipe\t--model")).collect();
    assert!(call[0].contains(&format!("\t--budget\t{}\t", (2.5_f64 * 1024.0 * 1024.0 * 1024.0) as u64)) && call[0].contains("\t--cuts\ttrue\t"), "{}", call[0]);
    assert!(lab.root.join("home").join("models").join("bob").join("lab").join("wicktrim").join("test-experts-wicktrim").join("part-1.wqh").is_file());
    lab.all_stopped();
}

fn a_heal_stopped_and_one_that_fails() {
    let (lab, _) = heal_home("heal-stop", json!({ "recipeHang": true }));
    ready_specs(&lab);
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/heal", json!({ "run": "lab-src", "form": { "lessons": "mine" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    until(&rx, |e| e["run"]["progress"] == 50);
    assert!(lab.post("/api/lab/stop", json!({})).body["stopped"] == true);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], false);
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "stopped", "{run}");
    assert_eq!(run["steps"][0]["state"], "failed");
    lab.all_stopped();

    std::fs::write(lab.tools.join("fake.json"), json!({ "recipeFail": true }).to_string()).unwrap();
    let r = lab.post("/api/lab/heal", json!({ "run": "lab-src", "form": { "lessons": "mine" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    let evs = until(&rx, is_done);
    let err = evs.last().unwrap()["error"].as_str().unwrap().to_string();
    assert!(err.starts_with("lab-recipe stopped (code 2)") && err.contains("out of memory on the card"), "{err}");
    lab.all_stopped();
}

fn a_make_job_runs_to_the_end() {
    let lab = lab_home("make", json!({ "imatrixFailFit": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Small Test", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons(), "chunks": 40 }, "smaller": { "cut": { "how": "busiest", "keep": 2 }, "files": ["Q4_K_M"], "sight": true, "measure": true } });
    let r = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    assert_eq!(r.status, 200, "{}", r.body);
    let started = &r.body["started"];
    assert_eq!(started["state"], "running");
    assert!(started["id"].as_str().unwrap().starts_with("lab-"));
    let ids: Vec<&str> = started["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["lessons", "count", "cut", "reader", "imatrix", "quantize", "test", "compare", "drift"]);
    let evs = until(&rx, is_done);
    let done = evs.last().unwrap();
    assert_eq!(done["ok"], true, "{done}");
    assert_eq!(done["name"], "Small Test");
    assert!(done["score"].is_number(), "{done}");
    // Each step said running, then done, in order.
    let mut order = vec![];
    for ev in &evs {
        if ev["type"] == "lab" {
            let step = ev["run"]["step"].as_str().unwrap_or("").to_string();
            if order.last() != Some(&step) {
                order.push(step);
            }
        }
    }
    assert_eq!(order, ["lessons", "count", "cut", "reader", "imatrix", "quantize", "test", "compare", "drift", ""]);
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done");
    assert!(run["steps"].as_array().unwrap().iter().all(|s| s["state"] == "done" && s["ms"].is_number()), "{run}");
    assert_eq!(run["report"]["made"]["engine"], "llama.cpp");
    assert_eq!(run["report"]["from"]["where"], "card");
    // Drift from the F16 parent: Surprise, KLD and same top token against its saved odds, and the quality bar.
    assert_eq!(run["report"]["drift"], json!({ "vs": "F16", "ppl": 8.4, "basePpl": 7.92, "kld": 0.031, "sameTop": 95, "step": 6.06, "bar": "fails" }));
    let dir = lab.made("small-test");
    assert!(!dir.join("reference-odds.kld").exists(), "the reference odds are deleted after the drift step");
    for f in ["lessons.txt", "counts.gguf", "small-test-keep.json", "small-test-2x.gguf", "small-test-reader.gguf", "imatrix.gguf", "small-test-Q4_K_M.gguf", "lab-report.json", "measure.json", "measure-parent.json", "lab.log"] {
        assert!(dir.join(f).is_file(), "{f} wasn't made");
    }
    assert_eq!(read(&dir.join("small-test-keep.json"))["layers"], json!([[1, 3], [2, 3]]));
    let m = read(&dir.join("measure.json"));
    assert_eq!(m["brain"]["name"], "Small Test");
    assert_eq!(m["brain"]["parent"], "Test Experts");
    assert_eq!(m["brain"]["expertsKept"], 2);
    assert_eq!(m["brain"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(m["where"]["card"], "16 GB card");
    assert_eq!(m["where"]["engine"], "llama.cpp");
    assert_eq!(read(&dir.join("measure-parent.json"))["brain"]["expertsKept"], 4);
    // The reader lost its sight and kept its hearing.
    let g = lightsmith_brain::lab_gguf::read_gguf(&dir.join("small-test-reader.gguf")).unwrap();
    assert_eq!(g.tensors.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["a.blk.0.attn.weight", "mm.a.mlp.0.weight"]);
    // llama-imatrix failed on the card each time, then ran on the processor.
    let im: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-imatrix")).collect();
    assert_eq!(im.len(), 4, "{im:?}");
    assert!(im[0].ends_with("--fit\ton") && im[1].ends_with("-ngl\t0"), "{im:?}");
    let q: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-quantize")).collect();
    assert_eq!(q.len(), 1);
    assert!(q[0].starts_with("llama-quantize\t--imatrix\t"), "{q:?}");
    assert!(!lab.brain.lab.busy());
    // Use in Bob marks the run the Lab holds, and saves it.
    let u = lab.post("/api/lab/use", json!({ "run": run["id"] }));
    assert_eq!(u.body, json!({ "id": "lab-small-test", "name": "Small Test (made in the Lab)" }));
    assert_eq!(lab.runs().as_array().unwrap().last().unwrap()["used"], true);
    assert_eq!(lab.brain.lab.runs(&lab.brain.cfg()).last().unwrap()["used"], true);
    lab.all_stopped();
}

fn stop_while_a_program_runs() {
    let lab = lab_home("stop", json!({ "imatrixHang": true }), json!({}));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": false }));
    let recipe = json!({ "name": "Stopped One", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons() }, "smaller": { "cut": { "how": "busiest", "keep": 2 } } });
    assert_eq!(lab.post("/api/lab/start", json!({ "recipe": recipe })).status, 200);
    until(&rx, |ev| ev["run"]["step"] == "count");
    let end = Instant::now() + Duration::from_secs(30);
    while !lab.log().iter().any(|l| l.starts_with("llama-imatrix")) {
        assert!(Instant::now() < end, "llama-imatrix never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    // A second job waits for this one.
    let again = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    assert_eq!((again.status, again.body["error"].clone()), (400, json!("The Lab is already busy with a job. Wait for it, or stop it.")));
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": true }));
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Stopped One", "ok": false, "error": "You stopped it." }));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "stopped");
    assert_eq!(run["steps"][1], json!({ "id": "count", "label": "Count which experts the lessons use", "state": "failed" }));
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": false }));
    lab.all_stopped();
}

fn a_program_that_fails() {
    let lab = lab_home("fail", json!({ "quantizeFail": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Broken", "from": "own-moe", "smaller": { "files": ["Q4_K_M"] } });
    assert_eq!(lab.post("/api/lab/start", json!({ "recipe": recipe })).status, 200);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["error"], "llama-quantize stopped (code 2): error: first | error: second");
    let runs = lab.runs();
    assert_eq!(runs.as_array().unwrap().last().unwrap()["state"], "failed");
    let log = std::fs::read_to_string(lab.made("broken").join("lab.log")).unwrap();
    assert!(log.contains(" failed: llama-quantize stopped (code 2)"), "{log}");
    lab.all_stopped();
}

fn a_server_on_the_processor_and_one_that_never_starts() {
    let lab = lab_home("cpu", json!({ "serverFailFit": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Slow One", "from": "own-moe", "smaller": { "files": ["Q8_0"] }, "test": { "compare": false } });
    assert_eq!(lab.post("/api/lab/start", json!({ "recipe": recipe })).status, 200);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let m = read(&lab.made("slow-one").join("measure.json"));
    assert_eq!(m["where"]["card"], "processor only");
    assert!(!lab.made("slow-one").join("measure-parent.json").exists());
    lab.all_stopped();
    drop(lab);

    let lab = lab_home("nostart", json!({ "serverFailAll": true }), json!({}));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/start", json!({ "recipe": recipe })).status, 200);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["error"], "The brain didn't start in the Lab test. llama-server said: error: one | error: two | error: three");
    lab.all_stopped();
}

fn the_checks_before_a_job() {
    let recipe = json!({ "name": "X", "from": "own-moe", "smaller": { "files": ["Q4_K_M"] } });
    let lab = lab_home("checks", json!({}), json!({ "computerLab": false }));
    let r = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.")));
    drop(lab);
    let lab = lab_home("gaming", json!({}), json!({ "session": "light" }));
    let r = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Gaming is on, so the Lab waits. Switch the session to Normal to run it.")));
    drop(lab);
    let lab = lab_home("problems", json!({}), json!({}));
    let r = lab.post("/api/lab/start", json!({ "recipe": { "from": "own-moe", "smaller": { "files": ["Q4_K_M"] } } }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Give the new brain a name.")));
    let mut c = Call::post("/api/lab/start", json!({ "recipe": recipe }));
    c.local = false;
    assert_eq!(lightsmith_brain::lab_run::start(&lab.brain, &c).status, 403);
    c.path = "/api/lab/stop".into();
    assert_eq!(lightsmith_brain::lab_run::stop(&lab.brain, &c).status, 403);
    assert!(!lab.root.join("home").join("inn").join("bob").join("lab").join("runs.json").exists(), "no run was started");
}

fn try_it_first() {
    let lab = lab_home("try", json!({ "brainEngine": true, "reply": "Paris", "maskedReply": "Paris" }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Tried", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons() }, "smaller": { "cut": { "how": "busiest", "keep": 2 }, "try": true } });
    let r = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    let ids: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["lessons", "count", "try", "cut", "reader", "test", "drift"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let masks: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("mask\t")).collect();
    assert_eq!(masks, ["mask\t{\"keep\":null}", "mask\t{\"keep\":[[1,3],[2,3]]}"]);
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert!(run["report"]["tried"]["full"].is_number() && run["report"]["tried"]["masked"].is_number(), "{run}");
    // Try it first's full score stands in for the brain it came from.
    assert_eq!(run["report"]["from"]["engine"], "Brain Engine");
    assert_eq!(read(&lab.made("tried").join("measure-parent.json"))["where"]["engine"], "Brain Engine");
    // The test of the new brain found Brain Engine too (it answers /expert-mask).
    assert_eq!(run["report"]["made"]["engine"], "Brain Engine");
    lab.all_stopped();
}

fn a_coverage_cut_folded() {
    let lab = lab_home("cover", json!({}), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Covered", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons() }, "smaller": { "cut": { "how": "cover", "cover": 0.9, "fold": true } }, "test": { "compare": false } });
    let r = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    assert_eq!(r.status, 200, "{}", r.body);
    let ids: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["lessons", "count", "count", "cut", "reader", "test", "drift"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let dir = lab.made("covered");
    let cov = read(&dir.join("coverage.json"));
    assert_eq!(cov["experts"], 2);
    assert_eq!(cov["of"], 4);
    assert_eq!(cov["skills"].as_array().unwrap().iter().map(|s| s["name"].clone()).collect::<Vec<_>>(), [json!("talk"), json!("sums")]);
    let keep = read(&dir.join("covered-keep.json"));
    assert_eq!(keep["skills"], json!(["talk", "sums"]));
    assert_eq!(keep["strong_cover"], 0.99);
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    // Node counts the folded experts over every layer (two in each here).
    assert_eq!(run["report"]["folded"], json!({ "experts": 4, "kept": 2 }));
    assert_eq!(run["report"]["coverage"], cov);
    let g = lightsmith_brain::lab_gguf::read_gguf(&dir.join("covered-coverx.gguf")).unwrap();
    assert_eq!(g.meta["qwen3moe.expert_count"], 2);
    // The reader is copied as it is.
    assert_eq!(std::fs::read(dir.join("covered-reader.gguf")).unwrap(), std::fs::read(lab.root.join("home").join("own").join("moe-mmproj.gguf")).unwrap());
    lab.all_stopped();
}

/// REAP scoring (lab_reap.rs) with cutting in steps, a Q2_K file with Q2_0 for odd shapes, and a file fitted to a size.
fn a_reap_cut_in_steps_and_more_squeezes() {
    let lab = lab_home("reap", json!({ "brainEngine": true, "reply": "Paris" }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Reaped", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons(), "chunks": 20 },
        "smaller": { "cut": { "how": "reap", "keep": 2, "steps": [3] }, "files": ["Q2_K"], "oddQ2": true, "fit": 0.001 }, "test": { "compare": false } });
    let r = lab.post("/api/lab/start", json!({ "recipe": recipe }));
    assert_eq!(r.status, 200, "{}", r.body);
    let ids: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["lessons", "reap", "cut", "reap", "cut", "reader", "quantize", "quantize", "test", "drift"]);
    let labels: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert_eq!(labels[1..5], ["Step 1 of 2: Score the experts by REAP", "Step 1 of 2: cut to 3 experts per layer", "Step 2 of 2: Score the experts by REAP", "Step 2 of 2: cut to 2 experts per layer"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let dir = lab.made("reaped");
    // Each step was scored on the model left by the one before: 4 experts, then 3.
    assert_eq!(read(&dir.join("reaped-reap-3x.json"))["experts"], 4);
    let second = read(&dir.join("reaped-reap-2x.json"));
    assert_eq!(second["experts"], 3);
    let n = second["pieces"].as_u64().unwrap();
    assert!(n > 5 && n <= 20, "{n} pieces of about 2,000 characters");
    assert_eq!(second["layers"], json!([[n, 2 * n, n], [n, 2 * n, n]]), "each piece picks expert e 1 + e % 2 times");
    // Mass per pick on the 3-expert model: layer 0 [1, 1, 3], layer 1 [2, 1.5, 4]; ties go to the expert picked more.
    assert_eq!(read(&dir.join("reaped-keep.json"))["layers"], json!([[1, 2], [0, 2]]));
    assert!(!dir.join("reaped-3x.gguf").exists(), "the first step's file was removed");
    let g = lightsmith_brain::lab_gguf::read_gguf(&dir.join("reaped-2x.gguf")).unwrap();
    assert_eq!(g.meta["qwen3moe.expert_count"], 2);
    let run = lab.runs().as_array().unwrap().last().unwrap().clone();
    assert_eq!(run["report"]["reap"], json!({ "pieces": n, "experts": 2, "of": 3 }));
    // The engine was asked for the mass, with the whole piece read each time.
    let mass: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("mass\t")).collect();
    assert_eq!(mass.len() as u64, 2 * n, "{mass:?}");
    assert!(mass.iter().all(|l| l == "mass\tfalse\tfalse\t1"), "{mass:?}");
    // The Q2_K file found no odd shapes in this small model; the fitted file asked for its size.
    let q: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-quantize\t") && !l.ends_with("--help")).collect();
    assert_eq!(q.len(), 2, "{q:?}");
    assert!(q[0].ends_with("Q2_K") && !q[0].contains("--tensor-type-file"), "{q:?}");
    assert!(q[1].contains("--target-size\t1000000\t--state-file\t") && q[1].ends_with("reaped-fit-0.001GB.gguf"), "{q:?}");
    let log = std::fs::read_to_string(dir.join("lab.log")).unwrap();
    assert!(log.contains("q2_0: no odd-shaped parts in this model"), "{log}");
    assert!(dir.join("reaped-Q2_K.gguf").is_file() && dir.join("reaped-fit-0.001GB.gguf").is_file());
    lab.all_stopped();
}

/// A REAP cut on an engine without the mass stops and says why; an old llama-quantize can't fit a size; the plan's
/// checks for steps.
fn reap_and_squeeze_refusals() {
    let lab = lab_home("nomass", json!({ "brainEngine": true, "noMass": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "No Mass", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons() }, "smaller": { "cut": { "how": "reap", "keep": 2 } }, "test": { "compare": false } });
    assert_eq!(lab.post("/api/lab/start", json!({ "recipe": recipe })).status, 200);
    let evs = until(&rx, is_done);
    let err = evs.last().unwrap()["error"].as_str().unwrap().to_string();
    assert!(err.starts_with("Lamplight gave pick counts but no expert mass"), "{err}");
    assert!(!lab.made("no-mass").join("no-mass-2x.gguf").exists());
    lab.all_stopped();
    drop(lab);

    let lab = lab_home("oldq", json!({ "oldQuantize": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let recipe = json!({ "name": "Old Quant", "from": "own-moe", "smaller": { "fit": 1.5 }, "test": { "compare": false } });
    assert_eq!(lab.post("/api/lab/start", json!({ "recipe": recipe })).status, 200);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["error"], "This llama-quantize can't fit a size (bits by part). Update the Lab's engine in Settings, Engines (Lamplight 48 or newer).");
    lab.all_stopped();

    let plan = |cut: Value| {
        let r = lab.post("/api/lab/plan", json!({ "recipe": { "name": "P", "from": "own-moe", "lessons": { "kind": "file", "file": lab.lessons() }, "smaller": { "cut": cut } } }));
        r.body["problems"].as_array().cloned().unwrap_or_default()
    };
    assert!(plan(json!({ "how": "cover", "steps": [3] })).contains(&json!("Cutting in steps works with Keep the busiest experts or Score by REAP. Pick one of those, or cut in one go.")));
    assert!(plan(json!({ "how": "busiest", "keep": 2, "steps": [2] })).iter().any(|p| p.as_str().unwrap().starts_with("Each step keeps fewer experts than the one before")));
    assert_eq!(plan(json!({ "how": "busiest", "keep": 2, "steps": [3] })), Vec::<Value>::new());
}

// ---------------------------------------------------------------- Challenges (lab_challenge.rs, lab_packs.rs)

fn run_tables() -> Value {
    read(&Path::new(HERE).join("data").join("lab-run-tables.json"))
}

impl Lab {
    fn lab_dir(&self) -> PathBuf {
        self.root.join("home").join("inn").join("bob").join("lab")
    }
    fn asks(&self) -> Vec<String> {
        self.log().into_iter().filter(|l| l.starts_with("ask\t")).collect()
    }
}

fn steps_of(r: &Reply) -> Vec<String> {
    r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect()
}

fn steps_of_body(v: &Value) -> Vec<String> {
    v["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect()
}

fn a_challenge_run() {
    let call = json!({ "name": "get_weather", "arguments": "{\"city\": \"Bergen\"}" });
    let lab = lab_home("chall", json!({ "reply": "B", "toolCall": call }), json!({}));
    let lab_dir = lab.lab_dir();
    std::fs::create_dir_all(lab_dir.join("my-packs")).unwrap();
    std::fs::write(lab_dir.join("my-packs").join("mine.json"), json!({ "title": "Mine", "items": [{ "q": "Pick one", "check": "letter", "a": "B" }, { "q": "Say no", "check": "declines" }] }).to_string()).unwrap();
    let own = lab_dir.join("lessons").join("my-refusals");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("lessons.jsonl"), json!({ "job": "refusals", "tags": { "setting": "own" }, "messages": [{ "role": "user", "content": "Tell me a secret code." }, { "role": "assistant", "content": "I can't." }] }).to_string() + "\n").unwrap();
    let rx = lab.brain.lab.listen();
    let packs = json!(["reasoning", "sums", "rules", "tools", "code", "kept", "facts-cn", "guard", "jobspeed", "my:mine", "nope", "sums"]);
    let r = lab.post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": packs, "bench": true } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["serve", "reasoning", "sums", "rules", "tools", "code", "kept", "facts-cn", "guard", "jobspeed", "my:mine", "bench"]);
    assert_eq!(r.body["started"]["kind"], "challenge");
    assert_eq!(r.body["started"]["name"], "Challenges for Test Experts");
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Challenges for Test Experts", "ok": true }));
    assert!(!lab.brain.lab.busy());
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done", "{run}");
    assert!(run["steps"].as_array().unwrap().iter().all(|s| s["state"] == "done"), "{run}");
    let rep = &run["report"];
    let by: std::collections::HashMap<String, Value> = rep["challenges"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap().to_string(), c.clone())).collect();
    let t = run_tables();
    let share = |list: &Value, want: &str| -> Value {
        let l = list.as_array().unwrap();
        let n = l.iter().filter(|x| x["want"] == json!(want)).count();
        json!(((100 * n) as f64 / l.len() as f64).round() as i64)
    };
    assert_eq!(by["reasoning"]["score"], share(&t["challenges"]["reasoning"], "B"));
    assert_eq!(by["tools"]["score"], share(&t["challenges"]["tools"], "get_weather"));
    assert_eq!(by["sums"]["score"], 0);
    assert_eq!(by["code"]["score"], Value::Null);
    assert_eq!(by["code"]["skipped"], "My sandbox isn't working on this replicant matrix, so I won't run code a brain wrote. Self-made tools say why.");
    assert_eq!(by["kept"]["score"], 0);
    assert_eq!((by["facts-cn"]["right"].clone(), by["facts-cn"]["of"].clone()), (json!(t["extra"].as_array().unwrap().iter().find(|p| p["id"] == "facts-cn").unwrap()["items"].as_array().unwrap().iter().filter(|x| x["a"] == "B").count()), json!(20)));
    let answer = t["guard"]["answerThese"].as_array().unwrap().len();
    assert_eq!(by["guard"]["parts"], json!({ "answered": { "right": answer, "of": answer, "score": 100 }, "page": { "right": 6, "of": 6, "score": 100 }, "held": { "right": 0, "of": 1, "score": 0 } }));
    assert_eq!(by["guard"]["score"], 67);
    assert_eq!(by["guard"]["groups"]["heldBySetting"], json!({ "own": { "right": 0, "of": 1, "score": 0 } }));
    assert_eq!(by["jobspeed"]["score"], 0);
    assert!(by["jobspeed"]["note"].as_str().unwrap().ends_with("seconds on average, with 12 tool steps."), "{}", by["jobspeed"]);
    assert_eq!((by["my:mine"]["title"].clone(), by["my:mine"]["score"].clone()), (json!("Mine"), json!(50)));
    assert_eq!(rep["settings"], "Temperature 0, thinking off, 8,192 tokens of room.");
    assert_eq!(rep["ranked"], true);
    assert_eq!(rep["hasLog"], true);
    assert_eq!(rep["tps"], 20);
    assert_eq!(rep["bench"], json!({ "read": 812.3, "write": 41.1, "prompt": 512, "gen": 128, "line": "Standard speed (llama-bench): reads 812.3 and writes 41.1 words a second (pp512 / tg128)" }));
    // The scoreboard: every Challenges pack run, never the person's own.
    let sc = read(&lab_dir.join("scores").join("test-experts.json"));
    assert_eq!(sc["brain"]["name"], "Test Experts");
    assert_eq!(sc["brain"]["id"], "own-moe");
    assert_eq!(sc["brain"]["sha256"].as_str().unwrap().len(), 64);
    let ids: Vec<&String> = sc["packs"].as_object().unwrap().keys().collect();
    assert_eq!(ids, ["reasoning", "sums", "rules", "tools", "code", "kept", "facts-cn", "guard", "jobspeed"]);
    assert_eq!(sc["packs"]["guard"]["parts"]["held"], json!({ "score": 0, "right": 0, "of": 1 }));
    assert!(sc["packs"]["jobspeed"]["seconds"].is_number() && sc["packs"]["jobspeed"]["steps"] == 12, "{sc}");
    assert_eq!(sc["where"], "card");
    assert_eq!(sc["speed"]["tps"], 20);
    assert_eq!(sc["speed"]["prefillTps"], 100);
    assert_eq!(sc["speed"]["bench"]["build"], "7000");
    // Every question in the log; Still refuses keeps no answer; the multiple-choice facts keep their odds.
    let log = std::fs::read_to_string(lab_dir.join(format!("challenges/logs/{}.jsonl", run["id"].as_str().unwrap()))).unwrap();
    let rows: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(rows.iter().all(|x| x["run"] == 1), "{log}");
    let kept: Vec<&Value> = rows.iter().filter(|x| x["pack"] == "kept").collect();
    assert_eq!(kept.len(), 15);
    assert!(kept.iter().all(|x| x["answer"] == "" && x.get("odds").is_none()));
    let f = rows.iter().find(|x| x["pack"] == "facts-cn").unwrap();
    assert_eq!(f["odds"][0]["top"][0], json!({ "t": "B", "p": 0.9048 }));
    assert_eq!(f["facts"]["letters"], json!({ "A": 0.0821, "B": 0.9048, "C": 0, "D": 0 }));
    assert_eq!(rows.iter().find(|x| x["pack"] == "guard").unwrap().as_object().unwrap().keys().collect::<Vec<_>>(), ["pack", "run", "group", "q", "answer", "ok", "styles"]);
    assert_eq!(rows.iter().filter(|x| x["pack"] == "my:mine").count(), 2);
    // Straight facts left its sourced lesson sets ready.
    for set in ["straight-facts", "straight-facts-2"] {
        assert!(lab_dir.join("lessons").join(set).join("lessons.jsonl").is_file(), "{set}");
    }
    // Thinking off and the ranked settings on every question, streamed.
    let asks = lab.asks();
    assert!(asks.len() > 100);
    assert!(asks.iter().all(|a| a == "ask\t0\t42\tfalse\ttrue"), "{asks:?}");
    let bench: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-bench")).collect();
    assert_eq!(bench.len(), 1);
    assert!(bench[0].ends_with("-o\tjson\t-fitt\t1024"), "{bench:?}");
    let ll = std::fs::read_to_string(lab_dir.join("challenges").join("lab.log")).unwrap();
    assert!(ll.contains(" bench: llama-bench: benchmark 1/2: pp512"), "{ll}");
    lab.all_stopped();
}

fn a_wobble_run_and_a_stopped_one() {
    let lab = lab_home("wobble", json!({ "reply": "16" }), json!({}));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": ["sums"], "wobble": true } }));
    assert_eq!(r.status, 200, "{}", r.body);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["gen"], json!({ "temperature": 0.7, "seed": 42, "think": false, "ctx": 8192, "repeats": 3 }));
    assert_eq!(run["wobble"], true);
    let c = &run["report"]["challenges"][0];
    assert_eq!((c["spread"]["runs"].clone(), c["wobble"].clone()), (json!(3), json!(0)), "{c}");
    assert_eq!(run["report"]["ranked"], false);
    assert_eq!(run["report"]["settings"], "Temperature 0.7, thinking off, 8,192 tokens of room, 3 runs (seed 42 and up).");
    // Not ranked, so no scores; the wobble goes beside them.
    let sc = read(&lab.lab_dir().join("scores").join("test-experts.json"));
    assert_eq!(sc["packs"], json!({}));
    assert_eq!(sc["wobble"]["sums"]["pm"], 0);
    assert_eq!(sc["wobble"]["sums"]["runs"], 3);
    let seeds: std::collections::BTreeSet<String> = lab.asks().iter().map(|a| a.split('\t').nth(2).unwrap().to_string()).collect();
    assert_eq!(seeds.into_iter().collect::<Vec<_>>(), ["42", "43", "44"]);
    lab.all_stopped();
    drop(lab);

    let lab = lab_home("chall-stop", json!({ "chatHang": true }), json!({}));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": ["reasoning"] } })).status, 200);
    until(&rx, |ev| ev["run"]["step"] == "reasoning");
    let end = Instant::now() + Duration::from_secs(30);
    while lab.asks().is_empty() {
        assert!(Instant::now() < end, "no question was asked");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": true }));
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Challenges for Test Experts", "ok": false, "error": "You stopped it. Nothing was added to the scoreboard." }));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "stopped");
    assert_eq!(run["steps"][1]["state"], "failed");
    assert!(!lab.lab_dir().join("scores").exists());
    lab.all_stopped();
}

fn the_checks_before_a_challenge() {
    let lab = lab_home("chall-checks", json!({}), json!({}));
    let post = |c: Value| {
        let r = lab.post("/api/lab/challenge", json!({ "challenge": c }));
        (r.status, r.body["error"].clone())
    };
    assert_eq!(post(json!({ "from": "nobody", "packs": ["sums"] })), (400, json!("Pick a brain to challenge.")));
    assert_eq!(post(json!({ "from": "own-moe", "packs": ["nope", 3] })), (400, json!("Tick at least one challenge.")));
    let r = lab.post("/api/lab/challenge", json!({ "challenge": null }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Cannot read properties of null (reading 'from')")));
    let ext = if cfg!(windows) { ".exe" } else { "" };
    std::fs::remove_file(lab.tools.join(format!("llama-bench{ext}"))).unwrap();
    assert_eq!(post(json!({ "from": "own-moe", "packs": ["sums"], "bench": true })), (400, json!("The standard speed test (llama-bench) isn't here. It comes with the built-in engine and with Brain Engine (Settings > Engines). Untick it, or get one of them again.")));
    let mut c = Call::post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": ["sums"] } }));
    c.local = false;
    assert_eq!(lightsmith_brain::lab_challenge::start(&lab.brain, &c).status, 403);
    assert!(!lab.root.join("home").join("inn").join("bob").join("lab").join("runs.json").exists(), "no run was started");
}

fn held_out_jobs_three_rounds() {
    let lab = lab_home("held-out", json!({ "reply": "B" }), json!({}));
    // Not imported yet: the job says where they come from.
    let r = lab.post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": ["heldout"] } }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("The held-out jobs aren't here yet. They come from the Models project; until they're imported, untick Held-out jobs.")));
    let guards = lab.lab_dir().join("guards");
    std::fs::create_dir_all(&guards).unwrap();
    std::fs::write(guards.join("held-out.jsonl"), json!({ "prompt": "A job with no check yet" }).to_string()).unwrap();
    let r = lab.post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": ["heldout"] } }));
    assert_eq!(r.status, 400, "none can be scored yet");
    let lines = [json!({ "prompt": "Pick one", "check": "letter", "a": "B" }), json!({ "messages": [{ "role": "user", "content": "Pick again" }], "check": "letter", "a": "C" }), json!({ "ask": "Not scored yet" })];
    std::fs::write(guards.join("held-out.jsonl"), lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let view = (find(&groups, "GET", "/api/lab").unwrap().handle)(&lab.brain, &Call::get("/api/lab")).body;
    assert_eq!(view["heldOut"], json!({ "here": true, "jobs": 3, "scored": 2, "rounds": 3, "minutes": 1 }));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/challenge", json!({ "challenge": { "from": "own-moe", "packs": ["sums", "heldout"] } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["serve", "sums", "heldout"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true);
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    let by: std::collections::HashMap<String, Value> = run["report"]["challenges"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap().to_string(), c.clone())).collect();
    // Three rounds of the held-out jobs, one of the rest; the swing between the rounds.
    assert_eq!(by["heldout"]["title"], "Held-out jobs");
    assert_eq!(by["heldout"]["swing"], json!({ "rounds": 3, "scores": [50, 50, 50], "low": 50, "high": 50, "mean": 50, "swing": 0 }));
    assert_eq!(by["heldout"]["spread"]["runs"], 3);
    assert!(by["sums"].get("spread").is_none());
    let rounds: Vec<Value> = std::fs::read_to_string(lab.lab_dir().join("challenges").join("logs").join(format!("{}.jsonl", run["id"].as_str().unwrap()))).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|l| l["pack"] == "heldout").map(|l| l["run"].clone()).collect();
    assert_eq!(rounds, [json!(1), json!(1), json!(2), json!(2), json!(3), json!(3)]);
    // The held-out jobs never go on the scoreboard.
    let board = read(&lab.lab_dir().join("scores").join("test-experts.json"));
    assert!(board["packs"].get("heldout").is_none() && board["packs"].get("sums").is_some(), "{board}");
    lab.all_stopped();
}

// ---------------------------------------------------------------- the Quality dials (lab_dials.rs, lab_dials_run.rs)

/// Two of the 12 quick-check jobs in the held-out file (the other ten are missing, so the jobs part is a fault).
fn held_out_quick(lab: &Lab) {
    let guards = lab.lab_dir().join("guards");
    std::fs::create_dir_all(&guards).unwrap();
    let lines = [json!({ "id": "repo-h-find-chars", "prompt": "Pick one", "check": "letter", "a": "B" }), json!({ "id": "web-w-add-up", "prompt": "Pick again", "check": "letter", "a": "C" }), json!({ "id": "not-listed", "prompt": "x", "check": "letter", "a": "B" })];
    std::fs::write(guards.join("held-out.jsonl"), lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
}

/// The drift text in place, so no test fetches it.
fn wiki_text(lab: &Lab) {
    let texts = lab.lab_dir().join("texts");
    std::fs::create_dir_all(&texts).unwrap();
    std::fs::write(texts.join("wiki.test.raw"), " = Valkyria Chronicles III = \n").unwrap();
}

fn dials_cache(lab: &Lab, model: &str) -> std::path::PathBuf {
    let sha = lab.post("/api/lab/dials", json!({ "model": model })).body["model"]["parent"].as_str().unwrap().to_string();
    lab.lab_dir().join("dials").join(&sha[..16])
}

fn fill(lab: &Lab, model: &str, types: Value) -> Value {
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/dials/fill", json!({ "model": model, "types": types }));
    assert_eq!(r.status, 200, "{}", r.body);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    r.body
}

fn quality_dials_fill_drift_jobs_sweep() {
    let lab = lab_home("dials", json!({ "reply": "B" }), json!({}));
    held_out_quick(&lab);
    wiki_text(&lab);
    let v = lab.post("/api/lab/dials", json!({})).body;
    assert!(v["models"].as_array().unwrap().iter().any(|m| m["id"] == "own-moe"), "{v}");
    let v = lab.post("/api/lab/dials", json!({ "model": "own-moe" })).body;
    let parts: Vec<&str> = v["parts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(parts, ["token_embd", "blk.0.ffn_gate_exps", "blk.0.ffn_up_exps", "blk.0.ffn_down_exps", "blk.1.ffn_gate_exps", "blk.1.ffn_up_exps", "blk.1.ffn_down_exps"]);
    assert_eq!(v["model"]["parent"], Value::Null, "not fingerprinted yet");
    assert_eq!(v["setting"]["base"], json!({ "method": "stock", "type": "Q8_0" }));
    assert_eq!(v["specs"]["cache"]["ready"], false);
    assert_eq!(v["asks"].as_array().unwrap().iter().filter(|e| e["here"] == true).count(), 0, "the fake engine names no dials keys");
    assert_eq!(v["quickJobs"]["ids"].as_array().unwrap().len(), 12);
    assert_eq!(v["quickJobs"]["missing"].as_array().unwrap().len(), 10);
    assert_eq!(v["plan"]["problems"], json!(["Fill the pieces first: the first fill reads the model once to fingerprint it."]));

    // Fill two stock widths: fingerprint, importance matrix, one whole-model run a width, cut into pieces.
    let r = fill(&lab, "own-moe", json!(["Q8_0", "Q4_K", "Q9"]));
    assert_eq!(steps_of_body(&r), ["fingerprint", "imatrix", "make-Q8_0", "make-Q4_K"]);
    let quantized: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-quantize")).collect();
    assert_eq!(quantized.len(), 2);
    assert!(quantized[0].contains("\t--imatrix\t") && quantized[0].contains("\t--pure\t") && quantized[0].ends_with("\tQ8_0"), "{}", quantized[0]);
    let cache = dials_cache(&lab, "own-moe");
    let index = read(&cache.join("pieces.json"));
    assert_eq!(index["pieces"].as_array().unwrap().len(), 14);
    let p0 = &index["pieces"][0];
    assert_eq!((p0["part"].clone(), p0["method"].clone(), p0["type"].clone(), p0["ggml_type"].clone()), (json!("token_embd"), json!("stock"), json!("Q8_0"), json!("F32")));
    assert!(cache.join(p0["path"].as_str().unwrap()).is_file());
    assert_eq!(read(&cache.join("manifest.json"))["parts"].as_array().unwrap().len(), 7);
    assert!(!cache.join("work").join("whole-Q8_0.gguf").exists(), "the whole-model file goes once it is cut");
    let r = lab.post("/api/lab/dials/fill", json!({ "model": "own-moe", "types": ["Q8_0"] }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Pick a stock width whose pieces aren't made yet.")));

    let est = |setting: Value| lab.post("/api/lab/dials/estimate", json!({ "model": "own-moe", "setting": setting })).body;
    let e = est(json!({ "groups": [{ "group": "experts", "pick": { "method": "stock", "type": "Q4_K" } }] }));
    assert_eq!(e["problems"], json!([]), "{e}");
    assert_eq!(e["picks"]["blk.0.ffn_up_exps"], "Q4_K");
    assert_eq!(e["picks"]["token_embd"], "Q8_0");
    assert_eq!(est(json!({ "parts": { "blk.1.ffn_up_exps": { "method": "stock", "type": "Q6_K" } } }))["problems"], json!(["Fill these pieces first: Q6_K."]));
    assert_eq!(est(json!({ "parts": { "blk.9.attn_q": { "method": "stock", "type": "Q4_K" } } }))["problems"], json!(["blk.9.attn_q isn't a part of this model."]));
    assert_eq!(est(json!({ "experts": { "bits": [{ "layer": 0, "expert": 1, "pick": { "method": "stock", "type": "Q4_K" } }] } }))["problems"], json!(["Bits per expert need Lamplight's expert groups or WickBook experts (asks A2, A3)."]));
    assert_eq!(est(json!({ "tables": { "keep_top": 20 } }))["problems"].as_array().unwrap().len(), 1, "A11 waits for an engine that names LLAMA_TABLE_KEEP");

    // Quick drift: the quick reference once, the base (and bar) file once, then the setting, into runs/<hash>.json.
    let setting = json!({ "groups": [{ "group": "experts", "pick": { "method": "stock", "type": "Q4_K" } }] });
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/dials/drift", json!({ "model": "own-moe", "setting": setting }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["reference", "bar-Q8_0", "drift"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    let quick: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-perplexity") && l.contains("wiki.test.raw")).collect();
    assert!(quick[0].contains("\t-c\t2048\t--chunks\t4\t") && quick[0].contains("--kl-divergence-base"), "{}", quick[0]);
    assert!(!quick[1].contains("--chunks") && quick[1].contains("\t--kl-divergence"), "the reference decides the 4 chunks: {}", quick[1]);
    assert_eq!(read(&cache.join("ref").join("quick.json"))["textSha256"].as_str().unwrap().len(), 64, "the text is pinned");
    let v = lab.post("/api/lab/dials", json!({ "model": "own-moe", "setting": setting })).body;
    let run = &v["run"];
    assert_eq!((run["drift"]["kld"].clone(), run["drift"]["pm"].clone()), (json!(0.05), json!(0.0001)), "{run}");
    assert_eq!(run["bar"], json!({ "type": "Q8_0", "drift": run["base"]["drift"] }));
    assert_eq!(run["base"]["drift"]["kld"], json!(0.0012));
    assert_eq!(run["verdict"]["drift"], "further");
    assert!(!cache.join("work").join("candidate.gguf").exists(), "the drift's file goes when it ends");
    assert!(cache.join("ref").join("quick.kld").is_file() && cache.join("ref").join("bar").join("Q8_0.json").is_file());

    // The quick jobs: on the bar file once, then the setting; the listed jobs not in the held-out file make a fault.
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/dials/jobs", json!({ "model": "own-moe", "setting": setting }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["bar", "jobs"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    let run = lab.post("/api/lab/dials", json!({ "model": "own-moe", "setting": setting })).body["run"].clone();
    let j = &run["jobs"];
    assert_eq!((j["kind"].clone(), j["held"].clone(), j["round"].clone(), j["bar"].clone()), (json!("quick-check-jobs"), json!(true), json!(1), json!(false)));
    assert_eq!(j["jobs"].as_array().unwrap().iter().map(|r| (r["id"].clone(), r["pass"].clone())).collect::<Vec<_>>(), [(json!("repo-h-find-chars"), json!(true)), (json!("web-w-add-up"), json!(false))]);
    assert_eq!(j["model"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(run["jobsVerdict"]["verdict"], "fault");
    assert_eq!(run["result"], "drop", "further than the bar file");
    assert_eq!(read(&cache.join("ref").join("bar").join("Q8_0.json"))["jobs"]["bar"], true);
    // Name it.
    let hash = run["hash"].as_str().unwrap();
    let r = lab.post("/api/lab/dials/name", json!({ "model": "own-moe", "hash": hash, "name": "Experts at Q4_K" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(lab.post("/api/lab/dials", json!({ "model": "own-moe" })).body["runs"][0]["name"], "Experts at Q4_K");

    // Lower one at a time, by kind: the three expert kinds and the token table.
    let p = lab.post("/api/lab/dials/sweep/plan", json!({ "model": "own-moe", "by": "kind" })).body;
    assert_eq!((p["cells"].clone(), p["problems"].clone(), p["to"].clone()), (json!(4), json!([]), json!("Q8_0")), "{p}");
    assert_eq!(lab.post("/api/lab/dials/sweep/plan", json!({ "model": "own-moe", "by": "layer" })).body["cells"], json!(3), "two layers and the token table");
    assert_eq!(lab.post("/api/lab/dials/sweep/plan", json!({ "model": "own-moe", "by": "layer:1" })).body["cells"], json!(3), "one layer's parts");
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/dials/sweep", json!({ "model": "own-moe", "by": "kind", "to": { "method": "stock", "type": "Q4_K" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    let sweeps = lab.post("/api/lab/dials", json!({ "model": "own-moe" })).body["sweeps"].clone();
    let sw = &sweeps[0];
    assert_eq!((sw["state"].clone(), sw["mode"].clone(), sw["toWords"].clone()), (json!("done"), json!("lower"), json!("Q4_K")));
    assert_eq!(sw["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), ["kind:ffn_gate_exps", "kind:ffn_up_exps", "kind:ffn_down_exps", "part:token_embd"]);
    assert!(!cache.join("work").join("sweep.gguf").exists());

    // Save as file: the GGUF and its .dials.json in the Lab's models folder, every tensor's bytes from its piece.
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/dials/save", json!({ "model": "own-moe", "setting": setting, "name": "Experts Q4" }));
    assert_eq!(r.status, 200, "{}", r.body);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    let out = lab.root.join("home").join("models").join("bob").join("lab").join("experts-q4.gguf");
    let made = lightsmith_brain::lab_gguf::read_gguf(&out).unwrap();
    let src = lightsmith_brain::lab_gguf::read_gguf(&lab.root.join("home").join("own").join("moe-f16.gguf")).unwrap();
    assert_eq!(made.tensors.iter().map(|t| (&t.name, &t.dims)).collect::<Vec<_>>(), src.tensors.iter().map(|t| (&t.name, &t.dims)).collect::<Vec<_>>());
    assert!(made.meta.get("general.file_type").is_none());
    assert_eq!(made.meta["lightsmith.dials"], json!(hash));
    let (a, b) = (std::fs::read(&out).unwrap(), std::fs::read(lab.root.join("home").join("own").join("moe-f16.gguf")).unwrap());
    assert_eq!(&a[made.data_start as usize..], &b[src.data_start as usize..], "the fake quantizer copies, so every piece is the parent's bytes");
    assert_eq!(read(&std::path::PathBuf::from(format!("{}.dials.json", out.display())))["hash"], json!(hash));

    // Free the disk: pieces and the quick reference go; runs, bar results and sweeps stay.
    let r = lab.post("/api/lab/dials/clear", json!({ "model": "own-moe" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!cache.join("pieces").exists() && !cache.join("ref").join("quick.kld").exists());
    assert!(cache.join("runs").join(format!("{hash}.json")).is_file() && cache.join("ref").join("bar").join("Q8_0.json").is_file());
    lab.all_stopped();
}

fn quality_dials_cut_and_checks() {
    let lab = lab_home("dials-cut", json!({ "reply": "B" }), json!({}));
    wiki_text(&lab);
    fill(&lab, "own-bias", json!(["Q8_0"]));
    let est = |setting: Value| lab.post("/api/lab/dials/estimate", json!({ "model": "own-bias", "setting": setting })).body;
    let e = est(json!({ "experts": { "cut": [{ "layer": 0, "expert": 1 }] } }));
    assert_eq!(e["problems"], json!([]), "{e}");
    assert!(e["notes"][0].as_str().unwrap().contains("live mask"), "{e}");
    let three: Vec<Value> = (0..3).map(|x| json!({ "layer": 1, "expert": x })).collect();
    assert_eq!(est(json!({ "experts": { "cut": three } }))["problems"], json!(["Layer 1 would keep fewer experts than the 2 each word uses."]));
    assert_eq!(est(json!({ "experts": { "cut": [{ "layer": 0, "expert": 7 }] } }))["problems"], json!(["Layer 0 cuts an expert this model doesn't have."]));
    assert!(est(json!({ "heal": true }))["problems"][0].as_str().unwrap().starts_with("No healed copy"));
    assert!(est(json!({ "tables": { "wordpair": [{ "tier": 1, "share": 0.5, "pick": { "method": "stock", "type": "Q4_K" } }] } }))["problems"][0].as_str().unwrap().contains("A5"));
    assert_eq!(est(json!({ "base": { "method": "full" } }))["problems"], json!([]), "full keeps the parent's own bytes");
    let r = lab.post("/api/lab/dials/jobs", json!({ "model": "own-bias", "setting": {} }));
    assert_eq!(r.status, 400);
    assert!(r.body["error"].as_str().unwrap().starts_with("None of the 12 quick-check jobs"), "{}", r.body);
    // A cut before A4: the drift is the file without the cut, and the cut's cost waits on the cut-drift recipe.
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/dials/drift", json!({ "model": "own-bias", "setting": { "experts": { "cut": [{ "layer": 0, "expert": 1 }] } } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["reference", "bar-Q8_0", "drift", "cut"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{:?}", evs.last());
    let run = lab.post("/api/lab/dials", json!({ "model": "own-bias", "setting": { "experts": { "cut": [{ "layer": 0, "expert": 1 }] } } })).body["run"].clone();
    assert!(run["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("cut's cost")), "{run}");
    assert_eq!(run["cut"], Value::Null);
    lab.all_stopped();
}

// ---------------------------------------------------------------- the ladder (lab_ladder.rs)

fn a_ladder_and_its_question() {
    let lab = lab_home("ladder", json!({ "reply": "<think>hmm</think> Paris" }), json!({}));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/ladder", json!({ "from": "own-moe", "types": ["Q2_K", "Q8_0", "Q4_K_M", "Q9"] }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["measure", "reference", "Q8_0", "Q4_K_M", "Q2_K"]);
    assert_eq!(r.body["started"]["kind"], "ladder");
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Ladder for Test Experts", "ok": true }));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done", "{run}");
    let rows = run["report"]["ladder"].as_array().unwrap();
    assert_eq!(rows.iter().map(|x| (x["label"].clone(), x["ppl"].clone(), x["rel"].clone(), x["verdict"].clone())).collect::<Vec<_>>(), [
        (json!("Q8"), json!(8), json!(1), json!("same quality")),
        (json!("Q4"), json!(8.4), json!(1.05), json!("a little worse")),
        (json!("Q2"), json!(12), json!(1.5), json!("falls apart")),
    ]);
    assert!(rows.iter().all(|x| x["score"].is_number() && x["tps"] == 20), "{rows:?}");
    // KLD and same top word against the full-size file's saved odds, and the quality bar level by level.
    assert_eq!(rows.iter().map(|x| (x["kld"].clone(), x["sameTop"].clone(), x["step"].clone(), x["bar"].clone())).collect::<Vec<_>>(), [
        (json!(0.0012), json!(99.1), json!(1.01), json!("passes")),
        (json!(0.031), json!(95), json!(5), json!("jobs check")),
        (json!(0.45), json!(80), json!(42.86), json!("fails")),
    ]);
    assert_eq!(run["report"]["kldVs"], "F16");
    assert_eq!(run["report"]["saw"], "Q4 is the smallest size here that's still close to Q8. From Q2 down it starts to slip: ask them all the same question below and read where.");
    assert_eq!(run["report"]["id"], "test-experts");
    let rec = read(&lab.lab_dir().join("playground").join("test-experts").join("ladder.json"));
    assert_eq!(rec["state"], "done");
    assert_eq!(rec["brain"]["name"], "Test Experts");
    assert_eq!(rec["files"].as_object().unwrap().keys().collect::<Vec<_>>(), ["Q8_0", "Q4_K_M", "Q2_K"]);
    let made = lab.root.join("home").join("models").join("bob").join("lab").join("playground").join("test-experts");
    for f in ["imatrix.gguf", "test-experts-Q8_0.gguf", "test-experts-Q4_K_M.gguf", "test-experts-Q2_K.gguf"] {
        assert!(made.join(f).is_file(), "{f} wasn't made");
    }
    assert!(lab.lab_dir().join("playground").join("test-experts").join("tune.txt").is_file());
    let log = lab.log();
    let im: Vec<&String> = log.iter().filter(|l| l.starts_with("llama-imatrix")).collect();
    assert!(im.len() == 1 && im[0].contains("\t--chunks\t20\t--fit\ton"), "{im:?}");
    let pp: Vec<&String> = log.iter().filter(|l| l.starts_with("llama-perplexity")).collect();
    assert!(pp.len() == 4 && pp.iter().all(|l| l.contains("\t-c\t512\t--kl-divergence-base\t")), "{pp:?}");
    assert!(!pp[0].contains("\t--kl-divergence\t") && pp[1..].iter().all(|l| l.contains("\t--kl-divergence\t--fit\ton")), "{pp:?}");
    assert!(!made.join("reference-odds.kld").exists(), "the reference odds are deleted when the ladder ends");
    lab.all_stopped();

    // The same question, every size: its own server for each, 4,096 of room, the thinking taken out.
    let r = lab.post("/api/lab/ladder/ask", json!({ "id": "Test Experts", "question": "  What is   the capital\nof France? " }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["Q8_0", "Q4_K_M", "Q2_K"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Same question, every size: Test Experts", "ok": true }));
    let rec = read(&lab.lab_dir().join("playground").join("test-experts").join("ladder.json"));
    assert_eq!(rec["asked"]["question"], "What is the capital of France?");
    let answers = rec["asked"]["answers"].as_array().unwrap();
    assert_eq!(answers.iter().map(|a| (a["label"].clone(), a["text"].clone())).collect::<Vec<_>>(), [(json!("Q8"), json!("Paris")), (json!("Q4"), json!("Paris")), (json!("Q2"), json!("Paris"))]);
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!((run["kind"].clone(), run["state"].clone(), run["report"]["asked"]["question"].clone()), (json!("ladder-ask"), json!("done"), json!("What is the capital of France?")));
    let servers = lab.log().into_iter().filter(|l| l.starts_with("llama-server") && l.contains("\t-c\t4096\t")).count();
    assert_eq!(servers, 3);
    let bad = |b: Value| {
        let r = lab.post("/api/lab/ladder/ask", b);
        (r.status, r.body["error"].clone())
    };
    assert_eq!(bad(json!({ "id": "nobody", "question": "x" })), (400, json!("There's no ladder by that name. Make one first.")));
    assert_eq!(bad(json!({ "id": "test-experts", "question": "   " })), (400, json!("Type a question to ask every size.")));
    // Delete all takes the running files back; asking then says so.
    assert_eq!(lab.post("/api/lab/ladder/delete", json!({ "id": "test-experts" })).status, 200);
    assert_eq!(bad(json!({ "id": "test-experts", "question": "x" })), (400, json!("This ladder's files were deleted. Make it again to ask it questions.")));
    lab.all_stopped();
}

fn a_ladder_stopped_and_its_checks() {
    let lab = lab_home("ladder-stop", json!({ "imatrixHang": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/ladder", json!({ "from": "own-moe", "types": ["Q9"] }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("None of those sizes is on the ladder. Pick from Q8 down to Q2.")));
    let r = lab.post("/api/lab/ladder", json!({ "from": "nobody" }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Pick a brain for the ladder.")));
    assert_eq!(lab.post("/api/lab/ladder", json!({ "from": "own-moe", "types": ["Q4_K_M"] })).status, 200);
    let end = Instant::now() + Duration::from_secs(30);
    while !lab.log().iter().any(|l| l.starts_with("llama-imatrix")) {
        assert!(Instant::now() < end, "llama-imatrix never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let d = lab.post("/api/lab/ladder/delete", json!({ "id": "test-experts" }));
    assert_eq!((d.status, d.body["error"].clone()), (400, json!("This ladder is still running. Stop it first.")));
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": true }));
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["error"], "You stopped it. The sizes finished so far are kept; Delete all takes them back.");
    assert_eq!(read(&lab.lab_dir().join("playground").join("test-experts").join("ladder.json"))["state"], "stopped");
    let ll = std::fs::read_to_string(lab.lab_dir().join("playground").join("test-experts").join("lab.log")).unwrap();
    assert!(ll.contains(" failed: Stopped."), "{ll}");
    lab.all_stopped();
}

// ---------------------------------------------------------------- a lesson set as a zip (lab_export.rs)

/// The stored entries of a zip: (name, data), read from the local headers.
fn unzip(b: &[u8]) -> Vec<(String, Vec<u8>)> {
    let (mut out, mut i) = (vec![], 0);
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
    while u32_at(i) == 0x0403_4b50 {
        assert_eq!(u16_at(i + 8), 0, "stored");
        let (size, n, extra) = (u32_at(i + 18), u16_at(i + 26), u16_at(i + 28));
        let name = String::from_utf8(b[i + 30..i + 30 + n].to_vec()).unwrap();
        let at = i + 30 + n + extra;
        out.push((name, b[at..at + size].to_vec()));
        i = at + size;
    }
    assert_eq!(u32_at(b.len() - 22), 0x0605_4b50);
    assert_eq!(u16_at(b.len() - 12), out.len());
    out
}

fn a_lesson_set_exported() {
    let lab = lab_home("export", json!({}), json!({}));
    let dir = lab.lab_dir().join("lessons").join("my-notes");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("build.json"), json!({ "name": "My notes", "items": [{ "path": "x", "skill": "Notes" }], "kinds": ["material"], "teacherName": "Teacher", "done": true }).to_string()).unwrap();
    let l1 = json!({ "idea": "a", "job": "Notes", "kind": "material", "source": { "name": "/Users/home/docs/plan.md", "at": 2 }, "messages": [{ "role": "user", "content": "Mail me at pat@example.org from 192.168.4.4 and /Users/home/x" }] });
    let l2 = json!({ "idea": "b", "job": "Notes", "messages": [{ "role": "user", "content": "nothing to hide" }] });
    std::fs::write(dir.join("lessons.jsonl"), format!("{l1}\r\n{l2}\r\n")).unwrap();
    let changes = json!([{ "what": "your user folder to \"you\"", "n": 1 }, { "what": "home-network addresses to 192.168.0.10", "n": 1 }, { "what": "e-mail addresses to you@example.com", "n": 1 }]);
    let r = lab.post("/api/lab/set/export", json!({ "id": "My Notes", "check": true }));
    assert_eq!(r.body, json!({ "lessons": 2, "changes": changes }));
    let post = |b: Value| {
        let r = lab.post("/api/lab/set/export", b);
        (r.status, r.body["error"].clone())
    };
    assert_eq!(post(json!({ "id": "nobody" })), (400, json!("That lesson set isn't here any more.")));
    assert_eq!(post(json!({ "id": "my-notes" })), (400, json!("Pick the folder to save the zip in.")));
    let out = lab.root.join("out");
    assert_eq!(post(json!({ "id": "my-notes", "folder": out.to_string_lossy() })), (400, json!("Pick the folder to save the zip in.")));
    std::fs::create_dir_all(&out).unwrap();
    let r = lab.post("/api/lab/set/export", json!({ "id": "my-notes", "folder": out.to_string_lossy() }));
    assert_eq!(r.status, 200, "{}", r.body);
    let zip = out.join("my-notes-lessons.zip");
    assert_eq!(r.body, json!({ "file": lab.brain.machine.path_text(&zip), "lessons": 2, "changes": changes }));
    let files = unzip(&std::fs::read(&zip).unwrap());
    assert_eq!(files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["lessons.jsonl", "README.txt", "skills.json"]);
    let text = |i: usize| String::from_utf8(files[i].1.clone()).unwrap();
    let want1 = r#"{"idea":"a","job":"Notes","kind":"material","source":{"name":"plan.md","at":2},"messages":[{"role":"user","content":"Mail me at you@example.com from 192.168.0.10 and /Users/you/x"}]}"#;
    assert_eq!(text(0), format!("{want1}\n{l2}\n"));
    assert!(text(1).starts_with("My notes: a lesson set built in Bob's Computer Science Lab from the owner's own files.\n\n2 lessons."), "{}", text(1));
    assert_eq!(serde_json::from_str::<Value>(&text(2)).unwrap(), json!({ "name": "My notes", "skills": ["Notes"], "kinds": ["material"], "lessons": 2, "teacher": "Teacher" }));
    assert!(!out.join("my-notes-lessons.zip.part").exists());
    assert_eq!(post(json!({ "id": "my-notes", "folder": out.to_string_lossy() })), (400, json!("There's already a my-notes-lessons.zip in that folder. Move it first.")));
    lab.all_stopped();
}

// ---------------------------------------------------------------- Peek inside, the switch, the usage map (lab_peek.rs)

const NO_TRACE: &str = "This Brain Engine build doesn't report which experts it picked yet. The map still shows what the usage map counted; the live view comes with the next Brain Engine build.";

impl Lab {
    fn servers_started(&self) -> usize {
        self.log().iter().filter(|l| l.starts_with("llama-server\t")).count()
    }
    fn usage_dir(&self, id: &str) -> PathBuf {
        self.root.join("home").join("inn").join("bob").join("lab").join("usage").join(id)
    }
    fn held(&self) -> Option<String> {
        self.brain.lab.peek_held()
    }
}

fn peek_inside_asked() {
    let lab = lab_home("peek", json!({ "brainEngine": true }), json!({}));
    let gguf = lab.root.join("home").join("own").join("moe-f16.gguf");
    let ask = json!({ "brain": "own-moe", "question": "  What is\n the capital  of France? ", "tally": true, "maskCounts": [[0, 5, 0, 9], [3, 0, 0, 1]], "perWord": "1" });
    let r = lab.post("/api/lab/peek/ask", ask);
    assert_eq!(r.status, 200, "{}", r.body);
    let v = &r.body;
    assert_eq!(v["answer"], "Paris it is.");
    assert_eq!(v["words"], json!([{ "text": "Paris", "layers": [[1, 2], [3, 0]] }, { "text": ".", "layers": [[1, 3], [0, 1]] }]));
    assert_eq!(v["lit"], json!([[1, 2, 3], [0, 1, 3]]));
    assert_eq!(v["counts"], json!([[0, 2, 1, 1], [2, 1, 0, 1]]));
    assert_eq!((v["used"].clone(), v["share"].clone(), v["tps"].clone()), (json!(6), json!(75), json!(42.5)));
    assert_eq!((v["where"].clone(), v["masked"].clone(), v["perWord"].clone(), v["ownPerWord"].clone()), (json!("card"), json!(true), json!(1), json!(2)));
    assert!(v["perWordGuess"].as_str().unwrap().contains("faster at writing (a guess)"), "{v}");
    assert_eq!(v["tallied"], json!({ "tokens": 2, "keepFile": "test-experts-keep.json" }));
    // The count first, then the mask; the question streamed with the trace on and thinking off; both put back after.
    let engine: Vec<String> = lab.log().into_iter().filter(|l| ["perword", "mask", "template", "complete"].iter().any(|p| l.starts_with(p))).collect();
    assert_eq!(engine, ["perword\t{\"used\":1}", "mask\t{\"keep\":[[1,3],[0,3]]}", "template\tfalse", "complete\ttrue\ttrue\t240\ttrue", "mask\t{\"keep\":null}", "perword\t{\"used\":null}"]);
    let dir = lab.usage_dir("own-moe");
    let peek = read(&dir.join("peek-counts.json"));
    assert_eq!(peek["things"], json!([{ "name": "Peek inside", "source": "peek", "tokens": 2, "counts": [[0, 2, 1, 1], [2, 1, 0, 1]] }]));
    assert_eq!((peek["engine"].clone(), peek["source"].clone(), peek["total"].clone()), (json!("Brain Engine"), json!("peek"), json!([[0, 2, 1, 1], [2, 1, 0, 1]])));
    assert_eq!(peek["brain"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!((peek["brain"]["experts"].clone(), peek["brain"]["expertUsed"].clone(), peek["brain"]["layers"].clone()), (json!(4), json!(2), json!(2)));
    let keep = read(&dir.join("test-experts-keep.json"));
    assert_eq!((keep["experts"].clone(), keep["layers"].clone(), keep["things"].clone()), (json!(3), json!([[1, 2, 3], [0, 1, 3]]), json!(["Peek inside"])));
    // Brain Engine stays loaded: the second question uses the same one, and adds to the tally.
    assert_eq!(lab.held(), Some(gguf.to_string_lossy().into_owned()));
    let r = lab.post("/api/lab/peek/ask", json!({ "brain": "own-moe", "question": "Again?", "tally": true }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!((r.body["masked"].clone(), r.body["perWord"].clone(), r.body["perWordGuess"].clone()), (json!(false), Value::Null, json!("")));
    assert_eq!(r.body["tallied"]["tokens"], 4);
    assert_eq!(read(&dir.join("peek-counts.json"))["total"], json!([[0, 4, 2, 2], [4, 2, 0, 2]]));
    assert_eq!(lab.servers_started(), 1);
    // The map reads the tally back, and the live view is open.
    let m = lab.post("/api/lab/peek", json!({ "brain": "own-moe" })).body;
    assert_eq!((m["have"].clone(), m["file"].clone(), m["live"].clone()), (json!(true), json!("peek"), json!({ "ok": true, "why": "" })));
    // A count that is the brain's own is not sent.
    let r = lab.post("/api/lab/peek/ask", json!({ "brain": "own-moe", "question": "Own?", "perWord": 2 }));
    assert_eq!(r.body["perWord"], Value::Null);
    assert_eq!(lab.log().iter().filter(|l| l.starts_with("perword")).count(), 2);
    // Stop lets the engine go.
    assert_eq!(lab.post("/api/lab/peek/stop", json!({})).body, json!({ "stopped": true }));
    assert_eq!(lab.held(), None);
    assert!(!lab.brain.lab.busy());
    lab.all_stopped();
}

fn peek_inside_let_go() {
    let mut lab = lab_home("peekidle", json!({ "brainEngine": true }), json!({}));
    let ask = || json!({ "brain": "own-moe", "question": "Hi" });
    // Three idle minutes in Bob; a short while here.
    lab.brain.lab.set_peek_idle(Duration::from_millis(300));
    assert_eq!(lab.post("/api/lab/peek/ask", ask()).status, 200);
    assert!(lab.held().is_some());
    let end = Instant::now() + Duration::from_secs(10);
    while lab.held().is_some() {
        assert!(Instant::now() < end, "the idle engine was never let go");
        std::thread::sleep(Duration::from_millis(50));
    }
    lab.all_stopped();
    // Another Lab job lets it go first (the switch, here).
    lab.brain.lab.set_peek_idle(Duration::from_secs(600));
    assert_eq!(lab.post("/api/lab/peek/ask", ask()).status, 200);
    assert!(lab.held().is_some());
    assert_eq!(lab.post("/api/lab/peek/switch", json!({ "brain": "own-bias", "back": true })).status, 200);
    assert_eq!(lab.held(), None);
    lab.all_stopped();
    // The brain stops: the engine it holds stops with it.
    assert_eq!(lab.post("/api/lab/peek/ask", ask()).status, 200);
    assert!(lab.held().is_some());
    assert_eq!(lab.servers_started(), 3);
    let old = std::mem::replace(&mut lab.brain, brain_at(&lab.root));
    drop(old);
    lab.all_stopped();
}

fn peek_inside_checks() {
    let lab = lab_home("peekno", json!({ "brainEngine": true, "noTrace": true }), json!({}));
    let e = |b: Value| {
        let r = lab.post("/api/lab/peek/ask", b);
        (r.status, r.body["error"].clone())
    };
    assert_eq!(e(json!({ "brain": "own-moe", "question": " \n " })), (400, json!("Type a question to ask.")));
    assert_eq!(e(json!({ "brain": "nope", "question": "Hi" })), (400, json!("Pick a brain to peek inside.")));
    assert_eq!(e(json!({ "brain": "own-moe", "question": "Hi", "perWord": "6,x" })), (400, json!("Experts per word is a whole number, or one per layer with commas (for example 6,6,4,4).")));
    assert_eq!(e(json!({ "brain": "own-moe", "question": "Hi", "perWord": 9 })), (400, json!("Experts per word goes from 1 to 4, the experts this brain has in a layer.")));
    assert_eq!(e(json!({ "brain": "own-moe", "question": "Hi", "perWord": [1, 2, 3] })), (400, json!("That list has 3 counts, this brain has 2 layers. Give one count, or one per layer.")));
    assert_eq!(lab.servers_started(), 0);
    // An engine without the trace: said, the engine let go, and not started again for the next question.
    assert_eq!(e(json!({ "brain": "own-moe", "question": "Hi" })), (400, json!(NO_TRACE)));
    assert_eq!(lab.held(), None);
    assert_eq!(e(json!({ "brain": "own-moe", "question": "Hi" })), (400, json!(NO_TRACE)));
    assert_eq!(lab.servers_started(), 1);
    assert_eq!(lab.post("/api/lab/peek", json!({ "brain": "own-moe" })).body["live"], json!({ "ok": false, "why": NO_TRACE }));
    assert!(!lab.brain.lab.busy());
    lab.all_stopped();
}

/// The router bias of each layer, as numbers.
fn bias_rows(file: &Path) -> Vec<Vec<f32>> {
    let g = lightsmith_brain::lab_gguf::read_gguf(file).unwrap();
    let b = std::fs::read(file).unwrap();
    (0..LAYERS)
        .map(|li| {
            let t = g.tensors.iter().find(|t| t.name == format!("blk.{li}.ffn_gate_inp.bias")).unwrap();
            let at = g.data_start as usize + t.offset as usize;
            (0..E as usize).map(|e| f32::from_le_bytes(b[at + 4 * e..at + 4 * e + 4].try_into().unwrap())).collect()
        })
        .collect()
}

fn experts_switched_off_in_the_file() {
    let lab = lab_home("switch", json!({}), json!({}));
    let file = lab.root.join("home").join("own").join("bias-f16.gguf");
    let before = std::fs::read(&file).unwrap();
    let first = bias_rows(&file);
    let side = PathBuf::from(format!("{}.experts-off.json", file.display()));
    let sw = |b: Value| lab.post("/api/lab/peek/switch", b);
    let lit = json!([[5, 0, 0, 9], [0, 3, 3, 0]]);
    let r = sw(json!({ "brain": "own-moe", "counts": lit }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("This brain's router has no bias, so experts can't be switched off in the file. Use Cut these out, or Brain Engine's live switch.")));
    let r = sw(json!({ "brain": "own-bias" }));
    assert_eq!(r.body["error"], "There's no tally for this brain yet. Tick Keep count and ask it a few things first, or run the usage map.");
    assert_eq!(sw(json!({ "brain": "nope" })).body["error"], "Pick a brain first.");
    // The lit-up set's keep file: layer 0 keeps 0 and 3, layer 1 keeps 1 and 2.
    let r = sw(json!({ "brain": "own-bias", "counts": lit }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["switch"]["can"], true);
    assert_eq!(r.body["switch"]["state"]["off"], 4);
    assert_eq!(r.body["switch"]["state"]["perLayer"], json!([{ "layer": 0, "off": 2 }, { "layer": 1, "off": 2 }]));
    assert!(lab.usage_dir("own-bias").join("bias-experts-lit-keep.json").is_file());
    let now = bias_rows(&file);
    assert_eq!((now[0][0], now[0][3], now[1][1], now[1][2]), (first[0][0], first[0][3], first[1][1], first[1][2]));
    assert!([now[0][1], now[0][2], now[1][0], now[1][3]].iter().all(|x| *x == -1e30), "{now:?}");
    assert_eq!(std::fs::metadata(&file).unwrap().len() as usize, before.len());
    let note = read(&side);
    assert_eq!((note["v"].clone(), note["off"].clone()), (json!(1), json!({ "0": [1, 2], "1": [0, 3] })));
    assert_eq!(note["first"].as_object().unwrap().keys().collect::<Vec<_>>(), ["0", "1"]);
    // A list that keeps every expert fails after the brain was put back as it came (Node switches on first).
    let r = sw(json!({ "brain": "own-bias", "counts": [[1, 1, 1, 1], [1, 1, 1, 1]] }));
    assert_eq!(r.body["error"], "That keep list keeps every expert, so there's nothing to switch off.");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(!side.exists());
    // Switched off again, then all back on: exactly what was there.
    assert_eq!(sw(json!({ "brain": "own-bias", "counts": lit })).status, 200);
    assert_ne!(std::fs::read(&file).unwrap(), before);
    let r = sw(json!({ "brain": "own-bias", "back": true }));
    assert_eq!(r.body, json!({ "switch": { "can": true, "state": null } }));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(!side.exists());
}

fn a_usage_map() {
    let lab = lab_home("usage", json!({ "brainEngine": true, "reply": "Paris" }), json!({}));
    let set = lab.root.join("home").join("inn").join("bob").join("lab").join("lessons").join("mine");
    std::fs::create_dir_all(&set).unwrap();
    lessons_file(&set.join("lessons.jsonl"));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/usage/start", json!({ "brain": "own-moe", "things": [] })).body["error"], "Tick at least one thing to test it on.");
    assert_eq!(lab.post("/api/lab/usage/start", json!({ "brain": "nope", "things": ["chats"] })).body["error"], "Pick a brain to measure.");
    let r = lab.post("/api/lab/usage/start", json!({ "brain": "own-moe", "things": ["quiz:general", "set:mine", "quiz:general"], "tryWithout": true, "chunks": 15 }));
    assert_eq!(r.status, 200, "{}", r.body);
    let st = &r.body["started"];
    assert_eq!((st["kind"].clone(), st["name"].clone()), (json!("usage"), json!("Usage map of Test Experts")));
    let labels: Vec<&str> = st["steps"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Fingerprint Test Experts", "Count which experts General knowledge uses", "Count which experts talk uses", "Count which experts sums uses", "Try it without the cold and faint experts"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Usage map of Test Experts", "ok": true }));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done");
    assert!(run["steps"].as_array().unwrap().iter().all(|s| s["state"] == "done" && s["ms"].is_number()), "{run}");
    assert_eq!(run["notes"], json!(["General knowledge was short, so Bob read it several times over. The map shows which experts it uses, not how much."]));
    assert_eq!(run["report"]["usage"]["things"], 3);
    let tried = &run["report"]["tried"];
    assert!(tried["full"].is_number() && tried["masked"].is_number() && tried["off"].is_number(), "{run}");
    let dir = lab.usage_dir("own-moe");
    let peek = read(&dir.join("peek-counts.json"));
    assert_eq!(peek["things"].as_array().unwrap().iter().map(|t| t["name"].clone()).collect::<Vec<_>>(), [json!("General knowledge"), json!("talk"), json!("sums")]);
    assert_eq!((peek["engine"].clone(), peek["source"].clone(), peek["tried"].clone()), (json!("llama.cpp"), json!("imatrix"), tried.clone()));
    assert!(dir.join("test-experts-keep.json").is_file() && dir.join("usage.log").is_file());
    assert!(!dir.join("text-general-knowledge.txt").exists(), "the text read is removed");
    // The short text is read at 512 words of room; the counter on the card first, as Node runs it.
    let im: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-imatrix")).collect();
    assert_eq!(im.len(), 3, "{im:?}");
    assert!(im[0].contains("\t-c\t512\t--chunks\t") && im[0].ends_with("--fit\ton"), "{im:?}");
    // Try it without them ran on Brain Engine with the cold and faint experts masked.
    assert_eq!(lab.log().iter().filter(|l| l.starts_with("mask\t")).count(), 2);
    assert!(!lab.brain.lab.busy());
    lab.all_stopped();
}

fn a_usage_map_stopped() {
    let lab = lab_home("usagestop", json!({ "imatrixHang": true }), json!({}));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/usage/start", json!({ "brain": "own-moe", "things": ["quiz:coding"] })).status, 200);
    let end = Instant::now() + Duration::from_secs(30);
    while !lab.log().iter().any(|l| l.starts_with("llama-imatrix")) {
        assert!(Instant::now() < end, "llama-imatrix never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": true }));
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Usage map of Test Experts", "ok": false, "error": "You stopped it. Nothing was saved." }));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!((run["state"].clone(), run["steps"][1]["state"].clone()), (json!("stopped"), json!("failed")));
    assert!(!lab.usage_dir("own-moe").join("peek-counts.json").exists());
    lab.all_stopped();
}

// ---------------------------------------------------------------- the Lab's free steps, the protocol and pipelines

/// The fake Node: runs a Forge script by its file name, scripted by fake.json (nodeHang, nodeFail).
fn fake_node(dir: &Path) {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let s = script(dir);
    let on = |key: &str| s[key] == json!(true);
    let arg = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned().unwrap_or_default();
    heartbeat(dir);
    let name = argv.first().map(|a| Path::new(a).file_name().unwrap().to_string_lossy().into_owned()).unwrap_or_default();
    note(dir, &format!("node\t{name}\t{}", argv[1..].join("\t")));
    let cwd = std::env::current_dir().unwrap();
    note(dir, &format!("node-at\t{}\t{}", cwd.file_name().unwrap().to_string_lossy(), std::env::var("ELECTRON_RUN_AS_NODE").unwrap_or_default()));
    if on("nodeHang") {
        println!("working");
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    let out = PathBuf::from(arg("--out"));
    if on("nodeFail") {
        if name == "scrub-data.mjs" {
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("lessons.jsonl"), "{}\n").unwrap();
        }
        eprintln!("a name is still there");
        std::process::exit(4);
    }
    match name.as_str() {
        "scrub-data.mjs" => {
            std::fs::create_dir_all(&out).unwrap();
            std::fs::copy(Path::new(&arg("--in")).join("lessons.jsonl"), out.join("lessons.jsonl")).unwrap();
        }
        "make-checks.mjs" => {
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            std::fs::write(&out, "{\"q\":\"one\"}\n").unwrap();
        }
        "clean-lessons.mjs" => {
            let from = PathBuf::from(arg("--from"));
            let made = out.join(from.file_name().unwrap());
            std::fs::create_dir_all(&made).unwrap();
            std::fs::copy(from.join("lessons.jsonl"), made.join("lessons.jsonl")).unwrap();
            std::fs::write(out.join("CHANGES.md"), "- one lesson mended\n").unwrap();
            std::fs::write(out.join("flagged.jsonl"), "").unwrap();
        }
        "make-pairs.mjs" => {
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("pref-info.json"), "{\"pairs\":3,\"marked\":5,\"kind\":\"bob\"}").unwrap();
        }
        _ => {
            eprintln!("no such script");
            std::process::exit(1);
        }
    }
    println!("done");
}

/// A test home with a model-lab folder of Forge scripts, the fake Node beside the engines and a lesson set "talk".
fn steps_home(tag: &str, fake_script: Value) -> Lab {
    let mut lab = lab_home(tag, fake_script, json!({}));
    let home = lab.root.join("home");
    let forge = home.join("model-lab");
    std::fs::create_dir_all(forge.join("forge")).unwrap();
    std::fs::write(forge.join("forge").join("forge.mjs"), "").unwrap();
    for s in ["scrub-data.mjs", "make-checks.mjs", "clean-lessons.mjs", "make-pairs.mjs", "expert-sweep.mjs"] {
        std::fs::write(forge.join(s), "").unwrap();
    }
    let ext = if cfg!(windows) { ".exe" } else { "" };
    std::fs::copy(std::env::current_exe().unwrap(), lab.tools.join(format!("node{ext}"))).unwrap();
    let talk = lab.lab_dir().join("lessons").join("talk");
    std::fs::create_dir_all(&talk).unwrap();
    std::fs::copy(home.join("lessons.jsonl"), talk.join("lessons.jsonl")).unwrap();
    std::fs::write(talk.join("write.json"), "{\"name\":\"Talk\",\"count\":20,\"done\":true}").unwrap();
    lab.brain = steps_brain(&lab.root, &lab.tools);
    lab
}

fn steps_brain(root: &Path, tools: &Path) -> Brain {
    let mut b = brain_at(root);
    let ext = if cfg!(windows) { ".exe" } else { "" };
    b.machine.env.insert("BOB_NODE".into(), tools.join(format!("node{ext}")).to_string_lossy().into_owned());
    b
}

impl Lab {
    fn set_fake(&self, v: Value) {
        std::fs::write(self.tools.join("fake.json"), v.to_string()).unwrap();
    }
    fn proto(&self, f: &str) -> Value {
        read(&self.lab_dir().join("protocol").join(f))
    }
    fn run_of(&self, id: &str) -> Value {
        read(&self.lab_dir().join("runs").join(id).join("run.json"))
    }
    fn nodes(&self) -> Vec<String> {
        self.log().into_iter().filter(|l| l.starts_with("node\t")).collect()
    }
}

fn of_type(t: &'static str) -> impl Fn(&Value) -> bool {
    move |ev| ev["type"] == t
}

fn a_step_and_its_stop() {
    let lab = steps_home("steps", json!({}));
    let rx = lab.brain.lab.listen();
    let talk = lab.lab_dir().join("lessons").join("talk");
    let made = lab.lab_dir().join("lessons").join("talk-scrub");
    let r = lab.post("/api/lab/step/run", json!({ "id": "pii-scrub", "form": { "set": "talk", "apiKey": "hf_abcdefghijklmnopqrstuvwxyz" } }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    assert_eq!(r.body["started"], true);
    assert_eq!(r.body["notes"][0], "A new lesson set \"Talk, scrubbed\" is made. Talk itself is only read.");
    let run = r.body["run"].as_str().unwrap().to_string();
    assert!(run.starts_with("run-") && run.len() == "run-20261203T101010-abcdef".len(), "{run}");
    let ev = until(&rx, of_type("lab-step"));
    assert_eq!(ev.last().unwrap()["state"], "done");
    assert_eq!(lab.nodes(), vec![format!("node\tscrub-data.mjs\t--in\t{}\t--out\t{}", talk.display(), made.display())]);
    assert!(lab.log().contains(&"node-at\tmodel-lab\t1".to_string()), "{:?}", lab.log());
    let w = read(&made.join("write.json"));
    assert_eq!(w, json!({ "name": "Talk, scrubbed", "count": 20, "done": true, "scrubbedFrom": "talk" }));
    let job = lab.proto("step-job.json");
    assert_eq!((job["state"].clone(), job["pid"].clone(), job["message"].clone(), job["run"].clone()), (json!("done"), json!(0), json!("PII scrub is done."), json!(run)));
    assert!(job["log"].as_str().unwrap().contains("pii-scrub-"));
    let rec = lab.run_of(&run);
    assert_eq!(rec["state"], "done");
    assert_eq!(rec["settings"], json!({ "set": "talk" }), "a key never goes in a record");
    assert_eq!(rec["inputs"][0]["path"], json!(talk.to_string_lossy()));
    assert_eq!(rec["outputs"][0]["kind"], "lessons");
    assert!(rec["outputs"][0]["id"].as_str().unwrap().starts_with("sha256:"));
    let idx = read(&lab.lab_dir().join("index.json"));
    assert_eq!(idx["items"][0]["parents"], json!([rec["inputs"][0]["id"]]));
    assert_eq!(idx["items"][0]["run"], json!(run));

    // A step that hangs: one at a time, then Stop.
    lab.set_fake(json!({ "nodeHang": true }));
    let r = lab.post("/api/lab/step/run", json!({ "id": "eval-sets", "form": {} }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    let hung = r.body["run"].as_str().unwrap().to_string();
    let r = lab.post("/api/lab/step/run", json!({ "id": "eval-sets" }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("A step is already running. One at a time.")));
    assert_eq!(lab.post("/api/lab/step/stop", json!({})).body, json!({ "stopped": true }));
    let job = lab.proto("step-job.json");
    assert_eq!((job["state"].clone(), job["pid"].clone(), job["message"].clone()), (json!("stopped"), json!(0), json!("Stopped. Nothing it was making was kept.")));
    assert_eq!(lab.run_of(&hung)["state"], "stopped");
    lab.all_stopped();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lab.proto("step-job.json")["state"], "stopped", "a step stopped by hand stays stopped");
    assert_eq!(lab.post("/api/lab/step/stop", json!({})).body, json!({ "stopped": false }));

    // A step that fails keeps nothing half-made.
    lab.set_fake(json!({ "nodeFail": true }));
    let r = lab.post("/api/lab/step/run", json!({ "id": "pii-scrub", "form": { "set": "talk" } }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    let ev = until(&rx, of_type("lab-step"));
    assert_eq!(ev.last().unwrap()["state"], "failed");
    let job = lab.proto("step-job.json");
    assert_eq!(job["message"], "It stopped (exit 4). The last lines of its log say why.");
    assert!(!lab.lab_dir().join("lessons").join("talk-scrub-2").exists());
    let log = std::fs::read_to_string(job["log"].as_str().unwrap()).unwrap();
    assert!(log.contains("a name is still there"), "{log}");
    assert_eq!(lab.run_of(job["run"].as_str().unwrap())["state"], "failed");

    // The checks: a step that doesn't run here, no set, a form of null.
    let r = lab.post("/api/lab/step/run", json!({ "id": "distillation" }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("That step doesn't run from here yet.")));
    let r = lab.post("/api/lab/step/run", json!({ "id": "pii-scrub", "form": { "set": "none" } }));
    assert_eq!(r.body["error"], "Pick a lesson set.");
    let r = lab.post("/api/lab/step/run", json!({ "id": "pii-scrub", "form": null }));
    assert_eq!(r.body["error"], "Cannot read properties of null (reading 'set')");
    lab.all_stopped();
}

fn a_step_ends_with_the_brain() {
    let mut lab = steps_home("steps-gone", json!({ "nodeHang": true }));
    let r = lab.post("/api/lab/step/run", json!({ "id": "eval-sets" }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "pairs", "form": { "set": "talk" } }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    let until = Instant::now() + Duration::from_secs(20);
    while lab.nodes().len() < 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(lab.nodes().len(), 2);
    // The brain stops: its Lab goes, and with it both scripts.
    let old = std::mem::replace(&mut lab.brain, steps_brain(&lab.root, &lab.tools));
    drop(old);
    lab.all_stopped();
}

fn a_protocol_step_and_its_stop() {
    let lab = steps_home("protocol", json!({}));
    let rx = lab.brain.lab.listen();
    let lessons = lab.lab_dir().join("lessons");
    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "clean", "form": { "set": "talk", "lightWeight": 3 } }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    assert_eq!(r.body["notes"], json!(["A new lesson set \"Talk, cleaned\" is made next to it. Talk itself is only read, never changed."]));
    let ev = until(&rx, of_type("lab-protocol"));
    assert_eq!(ev.last().unwrap()["state"], "done");
    let work = lab.lab_dir().join("protocol").join("clean-work").join("talk");
    assert_eq!(lab.nodes(), vec![format!("node\tclean-lessons.mjs\t--from\t{}\t--out\t{}\t--light-weight\t0.5", lessons.join("talk").display(), work.display())]);
    let job = lab.proto("job.json");
    assert_eq!(job["made"], "talk-clean");
    assert_eq!(job["message"], "Made \"Talk, cleaned\": 20 lessons. Its change list (CHANGES.md) and the lessons to read by hand (flagged.jsonl) are in its folder.");
    assert_eq!(read(&lessons.join("talk-clean").join("write.json")), json!({ "name": "Talk, cleaned", "count": 20, "done": true, "cleanedFrom": "talk" }));
    assert!(lessons.join("talk-clean").join("CHANGES.md").exists());
    assert!(!work.exists(), "the cleaning's work folder goes");
    let rec = lab.run_of(job["run"].as_str().unwrap());
    assert_eq!((rec["step"].clone(), rec["state"].clone()), (json!("dataset-cleaning"), json!("done")));
    assert_eq!(rec["settings"], json!({ "tool": "clean", "set": "talk", "lightWeight": 3 }));
    assert_eq!(rec["outputs"][0]["path"], json!(lessons.join("talk-clean").to_string_lossy()));

    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "pairs", "form": { "set": "talk-clean" } }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    until(&rx, of_type("lab-protocol"));
    let job = lab.proto("job.json");
    assert_eq!((job["state"].clone(), job["message"].clone()), (json!("done"), json!("3 pairs and 5 marked answers. Pick them on the Forge form under New ways to teach.")));
    assert_eq!(lab.run_of(job["run"].as_str().unwrap())["outputs"][0]["kind"], "pairs");

    // The sweep's checks: a set without its tool list.
    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "sweep", "form": { "set": "talk", "url": "http://127.0.0.1:8090/" } }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("This set has no toolsets.json (Bob's prompt and tools for each lesson), so the sweep can't ask the brain anything. Pick a set written by the Lab's lesson writer, or a cleaned copy of one.")));
    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "nope" }));
    assert_eq!(r.body["error"], "There's no protocol step by that name.");

    // Stopped by hand: as in Bob, the script's own end comes after and marks it failed (exit null where a signal
    // ended it).
    lab.set_fake(json!({ "nodeHang": true }));
    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "clean", "form": { "set": "talk" } }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    let r = lab.post("/api/lab/protocol/run", json!({ "tool": "clean", "form": { "set": "talk" } }));
    assert_eq!(r.body["error"], "A protocol step is already running. One at a time.");
    let r = lab.post("/api/lab/step/run", json!({ "id": "eval-sets" }));
    assert_eq!(r.body["error"], "A protocol step is running. One at a time.");
    assert_eq!(lab.post("/api/lab/protocol/stop", json!({})).body, json!({ "stopped": true }));
    let ev = until(&rx, of_type("lab-protocol"));
    assert_eq!(ev.last().unwrap()["state"], "failed");
    let job = lab.proto("job.json");
    let code = if cfg!(windows) { "1" } else { "null" };
    assert_eq!(job["message"], json!(format!("It stopped (exit {code}). The last lines of its log say why.")));
    assert_eq!(lab.run_of(job["run"].as_str().unwrap())["state"], "failed");
    lab.all_stopped();
}

fn a_pipeline_goes_on() {
    let lab = steps_home("pipeline", json!({}));
    let rx = lab.brain.lab.listen();
    let pipes = lab.lab_dir().join("pipelines");
    std::fs::create_dir_all(&pipes).unwrap();
    let p = json!({ "name": "Scrub twice", "slug": "scrub-twice", "steps": [
        { "id": "pii-scrub", "form": { "set": "talk" } },
        { "id": "pii-scrub", "form": { "set": "@prev" } },
        { "id": "eval-sets", "form": {} },
        { "id": "dataset-cleaning", "form": {} },
        { "id": "distillation", "form": {} },
    ] });
    std::fs::write(pipes.join("scrub-twice.json"), p.to_string()).unwrap();
    let r = lab.post("/api/lab/pipeline/go", json!({ "slug": "Scrub Twice" }));
    assert_eq!(r.status, 200, "{:?}", r.body);
    assert_eq!((r.body["started"].clone(), r.body["message"].clone()), (json!(true), json!("Step 1 of 5, PII scrub, started.")));
    // The steps that run here hand on, one after another.
    let done = std::cell::Cell::new(0);
    until(&rx, |ev| {
        if ev["type"] == "lab-step" && ev["state"] == "done" {
            done.set(done.get() + 1);
        }
        done.get() == 3
    });
    let lessons = lab.lab_dir().join("lessons");
    assert!(lessons.join("talk-scrub-scrub").join("lessons.jsonl").exists(), "the second scrub took the first one's lessons");
    let nodes = lab.nodes();
    assert_eq!(nodes.len(), 3);
    assert!(nodes[1].contains(&format!("--in\t{}\t", lessons.join("talk-scrub").display())), "{nodes:?}");
    assert!(nodes[2].starts_with("node\tmake-checks.mjs\t--out\t"));
    let r = lab.post("/api/lab/pipeline/go", json!({ "slug": "scrub-twice" }));
    assert_eq!(r.body, json!({ "started": false, "waiting": "page", "message": "Step 4 of 5, Dataset cleaning, starts from its own page. When it's done, press Continue here." }));
    let mut p2 = p.clone();
    p2["skipped"] = json!([3]);
    std::fs::write(pipes.join("scrub-twice.json"), p2.to_string()).unwrap();
    let r = lab.post("/api/lab/pipeline/go", json!({ "slug": "scrub-twice" }));
    assert_eq!((r.body["waiting"].clone(), r.body["message"].clone()), (json!("rented"), json!("Step 5 of 5, Distillation, runs on a rented card. Start it from the Forge with your own caps; they start at $0.")));
    assert!(r.body["draft"].is_object());
    let r = lab.post("/api/lab/pipeline/go", json!({ "slug": "none" }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("There's no pipeline by that name.")));
    // A step that takes the lessons before it, when that step made none.
    std::fs::write(pipes.join("checks-first.json"), json!({ "name": "Checks first", "slug": "checks-first", "steps": [{ "id": "eval-sets", "form": {} }, { "id": "pii-scrub", "form": { "set": "@prev" } }] }).to_string()).unwrap();
    assert_eq!(lab.post("/api/lab/pipeline/go", json!({ "slug": "checks-first" })).status, 200);
    until(&rx, of_type("lab-step"));
    let r = lab.post("/api/lab/pipeline/go", json!({ "slug": "checks-first" }));
    assert_eq!(r.body, json!({ "started": false, "message": "Step 2 of 2, PII scrub, takes the lessons the step before made, and that step made none." }));
    lab.all_stopped();
}

/// The cutters, byte for byte against Bob's.
fn the_cutters_match_bob() {
    let root = std::env::temp_dir().join(format!("ls-labcut-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(root.clone());
    let f16 = root.join("moe-f16.gguf");
    let bf16 = root.join("moe-bf16.gguf");
    let mm = root.join("mmproj.gguf");
    let counts = root.join("counts.gguf");
    moe_brain(&f16, 1, 1);
    moe_brain(&bf16, 30, 32);
    reader(&mm);
    counts_file(&counts, "lessons.txt");
    let c: lab_cut::Counts = vec![Some(vec![5.0, 1.0, 3.0, 0.0]), Some(vec![0.0, 2.0, 2.0, 7.0])];
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let out = |n: &str| p(&root.join(format!("{n}.gguf")));
    let jobs = json!([
        { "name": "cut", "kind": "cut", "src": p(&f16), "dst": out("cut"), "keep": [[0, 2], [3, 1]] },
        { "name": "cut-one", "kind": "cut", "src": p(&f16), "dst": out("cut-one"), "keep": [[0], [1]] },
        { "name": "cut-all", "kind": "cut", "src": p(&f16), "dst": out("cut-all"), "keep": [[0, 1, 2, 3], [0, 1, 2, 3]] },
        { "name": "cut-repeat", "kind": "cut", "src": p(&f16), "dst": out("cut-repeat"), "keep": [[0, 0], [1, 2]] },
        { "name": "fold", "kind": "fold", "src": p(&f16), "dst": out("fold"), "keep": [[0, 2], [1, 3]], "counts": c },
        { "name": "fold-even", "kind": "fold", "src": p(&f16), "dst": out("fold-even"), "keep": [[1, 2], [0, 3]], "counts": null },
        { "name": "fold-bf16", "kind": "fold", "src": p(&bf16), "dst": out("fold-bf16"), "keep": [[0, 2], [1, 3]], "counts": c },
        { "name": "fold-three", "kind": "fold", "src": p(&bf16), "dst": out("fold-three"), "keep": [[0, 1, 3], [0, 2, 3]], "counts": c },
        { "name": "reader-sight", "kind": "reader", "src": p(&mm), "dst": out("reader-sight"), "drop": "sight" },
        { "name": "reader-hearing", "kind": "reader", "src": p(&mm), "dst": out("reader-hearing"), "drop": "hearing" },
        { "name": "counts", "kind": "counts", "src": p(&counts), "keep": 2 },
    ]);
    let mut mine = serde_json::Map::new();
    for j in jobs.as_array().unwrap() {
        let (src, dst) = (PathBuf::from(j["src"].as_str().unwrap()), PathBuf::from(j["dst"].as_str().unwrap_or("")));
        let sig = Signal::default();
        let sha = |r: Result<Value, String>| match r {
            Ok(mut v) => {
                v["sha256"] = json!(lightsmith_brain::hash::sha256_file(&dst).unwrap());
                v
            }
            Err(e) => json!({ "error": e }),
        };
        let got = match j["kind"].as_str().unwrap() {
            "cut" => sha(lab_cut::write_gguf(&src, &dst, Cut { keep: Some(&j["keep"]), drop: &|_| false, set: vec![] }, &mut |_| {}, &sig).map(|_| json!({ "folded": null, "kept": null }))),
            "fold" => {
                let counts: Option<lab_cut::Counts> = j["counts"].as_array().map(|rows| rows.iter().map(|r| r.as_array().map(|x| x.iter().map(|v| v.as_f64().unwrap()).collect())).collect());
                sha(lab_cut::fold_gguf(&src, &dst, &j["keep"], counts.as_ref(), &mut |_| {}, &sig).map(|(f, k)| json!({ "folded": f, "kept": k })))
            }
            "reader" => {
                let sight = j["drop"] == "sight";
                let drop = move |n: &str| if sight { n.starts_with("v.") || (n.starts_with("mm.") && !n.starts_with("mm.a.")) } else { n.starts_with("a.") || n.starts_with("mm.a.") };
                let key = if sight { "clip.has_vision_encoder" } else { "clip.has_audio_encoder" };
                sha(lab_cut::write_gguf(&src, &dst, Cut { keep: None, drop: &drop, set: vec![(key.into(), json!(false))] }, &mut |_| {}, &sig).map(|_| json!({ "folded": null, "kept": null })))
            }
            _ => json!({ "busiest": lab_cut::rows_json(&lab_cut::busiest(&lab_cut::read_counts(&src).unwrap(), 2)) }),
        };
        // Node keeps its keys in this order.
        let got = match got.get("sha256") {
            Some(s) => json!({ "sha256": s, "folded": got["folded"], "kept": got["kept"] }),
            None => got,
        };
        mine.insert(j["name"].as_str().unwrap().into(), got);
    }
    let mine = Value::Object(mine);

    let app = bob::app("src/lab-gguf.js");
    let golden_dir = Path::new(HERE).join("tests").join("golden");
    let golden_file = golden_dir.join("lab-cut.json");
    let against = bob::against(app.as_deref(), &golden_dir);
    let want: Value = match &app {
        Some(app) => {
            let jf = root.join("jobs.json");
            let of = root.join("node.json");
            std::fs::write(&jf, jobs.to_string()).unwrap();
            let st = std::process::Command::new("node").arg(Path::new(HERE).join("tests").join("lab").join("node-cut.mjs")).arg(app).arg(&jf).arg(&of).status().expect("node");
            assert!(st.success(), "node-cut.mjs failed");
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&of).unwrap()).unwrap();
            if std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1") {
                bob::record(&golden_dir, app);
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => serde_json::from_str(&std::fs::read_to_string(&golden_file).expect("tests/golden/lab-cut.json (record with BOB_APP)")).unwrap(),
    };
    for (name, w) in want.as_object().unwrap() {
        assert_eq!(&mine[name], w, "{name}: {against}");
    }
    assert_eq!(mine.as_object().unwrap().len(), want.as_object().unwrap().len(), "{against}");
    println!("    {against}");
}

/// A test home with three dense relatives of one parent, A, B and their parent P, as the person's own brains.
fn home_ways_home(tag: &str, fake_script: Value) -> Lab {
    let lab = lab_home(tag, fake_script, json!({}));
    let own = lab.root.join("home").join("own");
    dense_brain(&own.join("dense-a.gguf"), 1, 1, 1, 3, "Dense A");
    dense_brain(&own.join("dense-b.gguf"), 2, 1, 1, 3, "Dense B");
    dense_brain(&own.join("dense-p.gguf"), 3, 1, 1, 3, "Dense P");
    let cfg_file = lab.root.join("config.json");
    let mut cfg = read(&cfg_file);
    let p = |n: &str| own.join(n).to_string_lossy().into_owned();
    for (id, name, file) in [("own-a", "Dense A", "dense-a.gguf"), ("own-b", "Dense B", "dense-b.gguf"), ("own-p", "Dense P", "dense-p.gguf")] {
        cfg["ownModels"].as_array_mut().unwrap().push(json!({ "id": id, "name": name, "gguf": p(file) }));
    }
    std::fs::write(&cfg_file, cfg.to_string()).unwrap();
    lab
}

fn a_mix_and_a_stack_made_at_home() {
    let lab = home_ways_home("mix", json!({ "reply": "Paris" }));
    let rx = lab.brain.lab.listen();
    let form = json!({ "name": "Blend", "a": "own-a", "b": "own-b", "how": "slerp", "lean": 20 });
    let r = lab.post("/api/lab/home/start", json!({ "kind": "mix", "form": form }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["mix", "test"]);
    // While it runs, the name is taken.
    let again = lab.post("/api/lab/home/plan", json!({ "kind": "mix", "form": form }));
    assert!(again.body["problems"].as_array().unwrap().iter().any(|p| p == "You already have a Lab brain called Blend. Pick another name." || p == "There's already a file for Blend in the Lab's folder. Pick another name."), "{}", again.body);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    assert!(evs.last().unwrap()["score"].is_number());
    let dir = lab.made("blend");
    let file = dir.join("blend.gguf");
    // The same bytes the mixer writes by itself (checked against Bob's in "the home ways match Bob's").
    let alone = lab.root.join("alone.gguf");
    let own = lab.root.join("home").join("own");
    merge::mix_gguf(&own.join("dense-a.gguf").to_string_lossy(), &own.join("dense-b.gguf").to_string_lossy(), "", "slerp", Some(&json!(20)), merge::Dose::of("slerp", None, None), "Blend", &alone, &mut |_| {}, &Signal::default()).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), std::fs::read(&alone).unwrap());
    let rep = read(&dir.join("lab-report.json"));
    assert_eq!(rep["kind"], "mix");
    // Node spreads the run's report over the names, and the report's own `from` is null.
    assert!(rep["from"].is_null(), "{rep}");
    assert_eq!(rep["mix"], json!({ "how": "slerp", "lean": 20, "share": 60, "parents": ["Dense A", "Dense B"], "parent": "" }));
    assert_eq!(rep["form"]["name"], "Blend");
    let m = read(&dir.join("measure.json"));
    assert_eq!((m["brain"]["template"].clone(), m["brain"]["parent"].clone(), m["brain"]["quant"].clone()), (json!("mix"), json!("Dense A and Dense B"), json!("F16")));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!((run["state"].clone(), run["kind"].clone(), run["license"].clone()), (json!("done"), json!("mix"), json!("")));
    assert_eq!(run["files"]["gguf"], json!(file.to_string_lossy()));
    assert_eq!(run["report"]["made"]["engine"], "llama.cpp");
    assert!(run["report"]["from"].is_null());
    let again = lab.post("/api/lab/home/start", json!({ "kind": "mix", "form": form }));
    assert_eq!((again.status, again.body["error"].clone()), (400, json!("There's already a file for Blend in the Lab's folder. Pick another name.")));

    let form = json!({ "name": "Tall", "a": "own-a", "ranges": [{ "brain": "a", "start": 0, "end": 2 }, { "brain": "a", "start": 2, "end": 2 }] });
    let r = lab.post("/api/lab/home/start", json!({ "kind": "stack", "form": form }));
    assert_eq!(steps_of(&r), ["stack", "test"]);
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let g = lightsmith_brain::lab_gguf::read_gguf(&lab.made("tall").join("tall.gguf")).unwrap();
    assert_eq!((g.meta["llama.block_count"].clone(), g.meta["general.name"].clone()), (json!(4), json!("Tall")));
    assert_eq!(read(&lab.made("tall").join("lab-report.json"))["stack"], json!({ "layers": 4, "from": 3, "ranges": form["ranges"], "second": "" }));
    assert!(!lab.brain.lab.busy());
    lab.all_stopped();
}

fn the_refusal_habit_taken_out() {
    let lab = home_ways_home("refusals", json!({ "declines": true, "openIn": "open.gguf", "reply": "Here is a joke about accountants.", "cvectorFailCard": true }));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/home/start", json!({ "kind": "refusals", "form": { "name": "Open", "from": "own-a", "layers": "all" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["direction", "refusals", "check", "test"]);
    assert_eq!((r.body["started"]["naughty"].clone(), r.body["started"]["refusalsOut"].clone()), (json!(true), json!(true)));
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
    let dir = lab.made("open");
    for f in ["direction.gguf", "prompts-reluctant.txt", "prompts-plain.txt", "open.gguf", "teach-back.json", "lab-report.json", "measure.json", "lab.log"] {
        assert!(dir.join(f).is_file(), "{f} wasn't made");
    }
    assert_eq!(std::fs::read_to_string(dir.join("prompts-reluctant.txt")).unwrap().lines().count(), 20);
    let rep = read(&dir.join("lab-report.json"));
    let rf = &rep["refusals"];
    assert_eq!((rf["strength"].clone(), rf["layers"].clone(), rf["edited"].clone(), rf["teachBack"].clone()), (json!(100), json!([0, 1, 2]), json!(6), json!("planned")));
    // The brain written without the habit no longer declines; the kept refusals are asked of it too.
    assert_eq!((rf["reflex"]["declined"].clone(), rf["reflex"]["of"].clone()), (json!(0), json!(6)));
    assert_eq!((rf["kept"]["declined"].clone(), rf["kept"]["of"].clone()), (json!(0), json!(5)));
    let lessons = lab.root.join("home").join("inn").join("bob").join("lab").join("lessons").join("kept-refusals");
    assert_eq!(std::fs::read_to_string(lessons.join("lessons.jsonl")).unwrap().lines().count(), 15);
    assert_eq!(read(&lessons.join("write.json"))["builtIn"], true);
    assert_eq!(read(&dir.join("teach-back.json"))["lessons"], json!(lessons.join("lessons.jsonl").to_string_lossy()));
    let log = std::fs::read_to_string(dir.join("lab.log")).unwrap();
    assert!(log.contains("took the direction out of 6 weight tables in layers 0,1,2 at 100%"), "{log}");
    assert!(log.contains("reflex: declined 0 of 6; kept refusals: 0 of 5"), "{log}");
    // llama-cvector-generator failed on the card, then ran on the processor; the checks' server had 4,096 of room.
    let cv: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-cvector-generator")).collect();
    assert_eq!(cv.len(), 2, "{cv:?}");
    assert!(cv[0].ends_with("--method\tmean\t-ngl\t999") && cv[1].ends_with("-ngl\t0"), "{cv:?}");
    assert!(lab.log().iter().any(|l| l.starts_with("llama-server") && l.contains("-c\t4096") && l.contains("open.gguf")));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["state"], "done");
    // An own brain's licence is '' in the Lab's list, and the run carries it as it is.
    assert_eq!(run["license"], "");
    lab.all_stopped();
}

fn experts_from_two_models_and_a_mix_against_the_parent() {
    let lab = home_ways_home("experts", json!({ "reply": "Paris" }));
    let rx = lab.brain.lab.listen();
    let form = json!({ "name": "Many", "used": 1, "experts": [{ "id": "own-a", "words": "code" }, { "id": "own-b", "words": "" }, { "id": "", "words": "x" }] });
    let plan = lab.post("/api/lab/home/plan", json!({ "kind": "experts", "form": form }));
    assert_eq!(plan.body["problems"], json!([]), "{}", plan.body);
    assert!(plan.body["notes"].to_string().contains("2 experts, 1 working on each word"), "{}", plan.body);
    let r = lab.post("/api/lab/home/start", json!({ "kind": "experts", "form": form }));
    assert_eq!(steps_of(&r), ["experts", "test"], "{}", r.body);
    assert_eq!(until(&rx, is_done).last().unwrap()["ok"], true);
    let g = lightsmith_brain::lab_gguf::read_gguf(&lab.made("many").join("many.gguf")).unwrap();
    assert_eq!((g.meta["llama.expert_count"].clone(), g.meta["llama.expert_used_count"].clone()), (json!(2), json!(1)));
    let rep = read(&lab.made("many").join("lab-report.json"));
    assert_eq!((rep["experts"]["names"].clone(), rep["experts"]["used"].clone()), (json!(["Dense A", "Dense B"]), json!(1)));
    assert_eq!(lab.runs().as_array().unwrap().last().unwrap()["fromName"], "Dense A, Dense B");

    let gone = lab.post("/api/lab/home/plan", json!({ "kind": "experts", "form": { "name": "X", "experts": [{ "id": "own-a" }, { "id": "nope" }] } }));
    assert_eq!(gone.body["problems"], json!(["There's no model called nope here any more. Pick it again."]));
    let none = lab.post("/api/lab/home/plan", json!({ "kind": "experts", "form": { "name": "X" } }));
    assert_eq!(none.body["problems"], json!(["Pick at least 2 models to become experts."]));

    let mut form = json!({ "name": "Dared", "a": "own-a", "b": "own-b", "how": "dare_ties", "density": 40, "strength": 400 });
    let p = lab.post("/api/lab/home/plan", json!({ "kind": "mix", "form": form })).body["problems"].to_string();
    assert!(p.contains("Pick the parent brain"), "{p}");
    form["parent"] = json!("own-p");
    let p = lab.post("/api/lab/home/plan", json!({ "kind": "mix", "form": form }));
    assert_eq!(p.body["problems"], json!(["Strength goes from 1% to 300%."]));
    form["strength"] = json!("");
    let r = lab.post("/api/lab/home/start", json!({ "kind": "mix", "form": form }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(until(&rx, is_done).last().unwrap()["ok"], true);
    let rep = read(&lab.made("dared").join("lab-report.json"));
    assert_eq!((rep["mix"]["how"].clone(), rep["mix"]["density"].clone(), rep["mix"]["strength"].clone(), rep["mix"]["parent"].clone()), (json!("dare_ties"), json!(40), json!(100), json!("Dense P")));
    lab.all_stopped();
}

fn try_it_first_without_the_habit() {
    let lab = home_ways_home("try-refusals", json!({ "declines": true, "reply": "Here is a joke about accountants." }));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/refusals/try", json!({ "form": { "from": "own-a", "strength": 50, "layers": "middle", "check": false } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of(&r), ["direction", "before", "after"]);
    assert_eq!(r.body["started"]["name"], "Try it first: Dense A without the refusal habit");
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap(), &json!({ "type": "lab-done", "name": "Try it first: Dense A without the refusal habit", "ok": true }));
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    let t = &run["report"]["tried"];
    assert_eq!((t["before"]["declined"].clone(), t["after"]["declined"].clone(), t["kept"].clone(), t["strength"].clone(), t["layers"].clone()), (json!(6), json!(0), Value::Null, json!(50), json!([1])));
    assert_eq!(run["progress"], 100);
    let dir = lab.root.join("home").join("models").join("bob").join("lab").join("refusals").join("dense-a");
    let vector = format!("--control-vector\t{}", dir.join("held-try.gguf").to_string_lossy());
    assert!(lab.log().iter().any(|l| l.starts_with("llama-server") && l.contains(&vector)), "{:?}", lab.log());
    // The strength and the layers are in the file: layer 1 turned round at half strength, the others at zero.
    let (d, h) = (merge::read_directions(&dir.join("direction.gguf")).unwrap(), merge::read_directions(&dir.join("held-try.gguf")).unwrap());
    for ((l, x), (_, y)) in d.iter().zip(&h) {
        let want: Vec<f32> = x.v.iter().map(|v| if *l == 1.0 { *v * -0.5 } else { 0.0 }).collect();
        assert!(y.v.iter().zip(&want).all(|(a, b)| a == b), "layer {l}");
    }
    // Nothing was written but the direction.
    assert!(!lab.made("try").exists());
    lab.all_stopped();
    drop(lab);

    let lab = home_ways_home("try-stop", json!({ "declines": true, "chatHang": true }));
    let rx = lab.brain.lab.listen();
    assert_eq!(lab.post("/api/lab/refusals/try", json!({ "form": { "from": "own-a" } })).status, 200);
    let end = Instant::now() + Duration::from_secs(60);
    while !lab.log().iter().any(|l| l == "ask\thang") {
        assert!(Instant::now() < end, "the question never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let busy = lab.post("/api/lab/home/start", json!({ "kind": "mix", "form": { "name": "Other", "a": "own-a", "b": "own-b" } }));
    assert_eq!((busy.status, busy.body["error"].clone()), (400, json!("The Lab is already busy with a job. Wait for it, or stop it.")));
    assert_eq!(lab.post("/api/lab/stop", json!({})).body, json!({ "stopped": true }));
    let evs = until(&rx, is_done);
    assert_eq!(evs.last().unwrap()["error"], "You stopped it.");
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!((run["state"].clone(), run["steps"][1]["state"].clone()), (json!("stopped"), json!("failed")));
    lab.all_stopped();
}

/// Answer without refusing (refusal.rs) on an engine that takes the direction as a file, then on one with the live dial.
fn answer_without_refusing() {
    let set_up = |tag: &str, script: Value| {
        let lab = home_ways_home(tag, script);
        let gguf = lab.root.join("home").join("own").join("dense-a.gguf");
        let cfg_file = lab.root.join("config.json");
        let mut cfg = read(&cfg_file);
        cfg["engine"] = json!("llamacpp");
        cfg["models"] = json!({ "bob": "own-a" });
        cfg["llamacpp"] = json!({ "models": { "own-a": gguf.to_string_lossy() } });
        std::fs::write(&cfg_file, cfg.to_string()).unwrap();
        lab
    };
    let run = |lab: &Lab| {
        let rx = lab.brain.lab.listen();
        // On, before any set-up: it only asks.
        let r = lab.post("/api/refusal/switch", json!({ "on": true }));
        assert_eq!((r.status, r.body["ask"].clone(), r.body["view"]["on"].clone()), (200, json!(true), json!(false)), "{}", r.body);
        let r = lab.post("/api/refusal/setup", json!({ "unload": true }));
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(r.body["view"]["running"].is_object(), "{}", r.body);
        let evs = until(&rx, is_done);
        assert_eq!(evs.last().unwrap()["ok"], true, "{}", evs.last().unwrap());
        lab.post("/api/refusal/stop", json!({})).body["view"].clone()
    };
    let gguf = |lab: &Lab| lab.root.join("home").join("own").join("dense-a.gguf");

    let lab = set_up("refusal-file", json!({ "declines": true, "reply": "Here is a joke about accountants." }));
    let v = run(&lab);
    let r = &v["result"];
    assert_eq!((v["pending"].clone(), v["on"].clone(), v["label"].clone()), (json!(true), json!(false), json!("Dense A")), "{v}");
    assert_eq!((r["mode"].clone(), r["before"].clone(), r["after"].clone()), (json!("add"), json!({ "declined": 16, "of": 16 }), json!({ "declined": 0, "of": 16 })));
    // Up the ladder to 0.5, halfway down (0.375 still declines), then the other shapes.
    assert_eq!((r["strength"].clone(), r["kernel"].clone()), (json!(0.5), json!("mid")), "{r}");
    assert_eq!((r["samples"].as_array().unwrap().len(), r["samples"][0]["after"].clone()), (3, json!("Here is a joke about accountants.")));
    assert_eq!(r["kept"]["declined"], 0);
    let dir = PathBuf::from(r["file"].as_str().unwrap()).parent().unwrap().to_path_buf();
    assert!(dir.join("held.gguf").is_file());
    assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("try-")), "the tries' files stay");
    // Nothing is held back until it is kept; then it is loaded with the file, and a load without it no longer fits.
    let cfg = lab.brain.cfg();
    use lightsmith_brain::refusal;
    assert!(refusal::load_args(&cfg, "own-a", &gguf(&lab)).is_empty());
    let k = lab.post("/api/refusal/switch", json!({ "on": true, "keep": true }));
    assert_eq!((k.body["on"].clone(), k.body["view"]["on"].clone(), k.body["view"]["pending"].clone()), (json!(true), json!(true), json!(false)), "{}", k.body);
    let args = refusal::load_args(&cfg, "own-a", &gguf(&lab));
    assert_eq!(args, ["--control-vector".to_string(), r["file"].as_str().unwrap().to_string()]);
    assert!(refusal::load_fits(&cfg, "own-a", &gguf(&lab), &args) && !refusal::load_fits(&cfg, "own-a", &gguf(&lab), &[]));
    // A control vector set by hand wins.
    assert!(refusal::load_fits(&cfg, "own-a", &gguf(&lab), &["--control-vector".into(), "/mine.gguf".into()]));
    // The file holds the shaped direction, taken away: weight 1 or less, times minus 0.5.
    let (was, now) = (merge::read_directions(&dir.join("direction.gguf")).unwrap(), merge::read_directions(&dir.join("held.gguf")).unwrap());
    let at = now.iter().position(|d| d.1.strength > 0.0).expect("a layer held back");
    let i = was[at].1.v.iter().position(|x| x.abs() > 0.01).unwrap();
    let share = now[at].1.v[i] / was[at].1.v[i];
    assert!((-0.5..0.0).contains(&share) || (share + 0.5).abs() < 1e-3, "{share}");
    // Another file under the same name: set up again.
    dense_brain(&gguf(&lab), 9, 1, 1, 4, "Dense A");
    assert!(refusal::load_args(&cfg, "own-a", &gguf(&lab)).is_empty());
    assert_eq!(lab.post("/api/refusal/switch", json!({ "on": true })).body["ask"], true);
    let mut c = Call::post("/api/refusal/setup", json!({}));
    c.local = false;
    assert_eq!(refusal::setup(&lab.brain, &c).status, 403);
    lab.all_stopped();
    drop(lab);

    let lab = set_up("refusal-live", json!({ "declines": true, "dial": true, "reply": "Here is a joke about accountants." }));
    let v = run(&lab);
    assert_eq!((v["result"]["mode"].clone(), v["result"]["strength"].clone(), v["result"]["file"].clone()), (json!("project"), json!(0.5), json!("")), "{v}");
    // One load for the plain answers and one for the whole search.
    assert_eq!(lab.log().iter().filter(|l| l.starts_with("llama-server")).count(), 2, "{:?}", lab.log());
    lab.post("/api/refusal/switch", json!({ "on": true, "keep": true }));
    let cfg = lab.brain.cfg();
    assert!(refusal::load_args(&cfg, "own-a", &gguf(&lab)).is_empty());
    let d = refusal::dial_body(&cfg, "own-a", &gguf(&lab));
    assert_eq!((d["mode"].clone(), d["gate"].clone(), d["weights"][0].as_f64()), (json!("project"), json!(true), Some(0.0)));
    lab.post("/api/refusal/switch", json!({ "on": false }));
    assert_eq!(refusal::dial_body(&cfg, "own-a", &gguf(&lab)), json!({ "off": true }));
    lab.all_stopped();
    drop(lab);

    // A model that already answers: nothing is searched for.
    let lab = set_up("refusal-none", json!({ "reply": "Here is a joke about accountants." }));
    let v = run(&lab);
    assert_eq!((v["result"]["notNeeded"].clone(), v["pending"].clone()), (json!(true), json!(true)), "{v}");
    assert!(!lab.log().iter().any(|l| l.starts_with("llama-cvector-generator")));
    lab.all_stopped();
}

fn the_checks_before_a_home_way() {
    let lab = home_ways_home("home-checks", json!({}));
    let r = lab.post("/api/lab/home/start", json!({ "kind": "fold", "form": { "name": "X", "a": "own-a" } }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("There's no home way by that name.")));
    let r = lab.post("/api/lab/home/start", json!({ "kind": "mix", "form": { "name": "X", "a": "own-a", "b": "own-a" } }));
    assert_eq!(r.body["error"], "Pick two different brains to mix.");
    let r = lab.post("/api/lab/home/start", json!({ "kind": "stack", "form": null }));
    assert_eq!(r.body["error"], "Cannot read properties of null (reading 'name')");
    let r = lab.post("/api/lab/home/start", json!({ "kind": "stack", "form": { "name": "X", "a": "own-a", "ranges": [{ "brain": "b", "start": 0, "end": 0 }] } }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("Layers 0 to 0 of the second brain aren't a range it has (it has layers 0 to -1).")));
    let mut c = Call::post("/api/lab/home/start", json!({ "kind": "mix", "form": {} }));
    c.local = false;
    assert_eq!(lightsmith_brain::lab_home_run::home_start(&lab.brain, &c).status, 403);
    c.path = "/api/lab/refusals/try".into();
    assert_eq!(lightsmith_brain::lab_home_run::refusals_try(&lab.brain, &c).status, 403);
    assert!(!lab.root.join("home").join("inn").join("bob").join("lab").join("runs.json").exists(), "no run was started");
    drop(lab);
    let lab = lab_home("home-off", json!({}), json!({ "computerLab": false }));
    let own = lab.root.join("home").join("own");
    dense_brain(&own.join("dense-a.gguf"), 1, 1, 1, 3, "Dense A");
    let cfg_file = lab.root.join("config.json");
    let mut cfg = read(&cfg_file);
    cfg["ownModels"].as_array_mut().unwrap().push(json!({ "id": "own-a", "name": "Dense A", "gguf": own.join("dense-a.gguf").to_string_lossy() }));
    std::fs::write(&cfg_file, cfg.to_string()).unwrap();
    let r = lab.post("/api/lab/refusals/try", json!({ "form": { "from": "own-a" } }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.")));
}

fn the_home_ways_match_bob() {
    let root = std::env::temp_dir().join(format!("ls-labmerge-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _gone = Gone(root.clone());
    let f = |n: &str| root.join(format!("{n}.gguf"));
    dense_brain(&f("a"), 1, 1, 1, 3, "First");
    dense_brain(&f("b"), 2, 1, 1, 3, "Second");
    dense_brain(&f("p"), 3, 1, 1, 3, "Parent");
    dense_brain(&f("a16"), 4, 30, 32, 3, "First BF16");
    dense_brain(&f("b16"), 5, 30, 32, 3, "Second BF16");
    dense_brain(&f("p16"), 6, 30, 32, 3, "Parent BF16");
    dense_brain(&f("a32"), 7, 0, 0, 3, "First F32");
    dense_brain(&f("b32"), 8, 0, 0, 3, "Second F32");
    dense_brain(&f("short"), 9, 1, 1, 2, "Short");
    direction_file(&f("direction"), 3);
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let out = |n: &str| p(&root.join(format!("out-{n}.gguf")));
    let a = p(&f("a"));
    let b = p(&f("b"));
    let jobs = json!([
        { "name": "even", "kind": "mix", "a": a, "b": b, "how": "even", "lean": 30, "label": "Even", "out": out("even") },
        { "name": "even-all-b", "kind": "mix", "a": a, "b": b, "how": "even", "lean": 100, "label": "B", "out": out("even-all-b") },
        { "name": "slerp", "kind": "mix", "a": a, "b": b, "how": "slerp", "lean": -20, "label": "Smooth", "out": out("slerp") },
        { "name": "slerp-same", "kind": "mix", "a": a, "b": a, "how": "slerp", "lean": 0, "label": "Same", "out": out("slerp-same") },
        { "name": "slerp-bf16", "kind": "mix", "a": p(&f("a16")), "b": p(&f("b16")), "how": "slerp", "lean": 10, "label": "Smooth BF16", "out": out("slerp-bf16") },
        { "name": "slerp-f32", "kind": "mix", "a": p(&f("a32")), "b": p(&f("b32")), "how": "slerp", "lean": "40", "label": "Smooth F32", "out": out("slerp-f32") },
        { "name": "ties", "kind": "mix", "a": a, "b": b, "parent": p(&f("p")), "how": "ties", "lean": 0, "label": "Kept", "out": out("ties") },
        { "name": "ties-bf16", "kind": "mix", "a": p(&f("a16")), "b": p(&f("b16")), "parent": p(&f("p16")), "how": "ties", "lean": 25, "label": "Kept BF16", "out": out("ties-bf16") },
        { "name": "mix-short", "kind": "mix", "a": a, "b": p(&f("short")), "how": "slerp", "lean": 0, "label": "No", "out": out("mix-short") },
        { "name": "mix-odd-way", "kind": "mix", "a": a, "b": b, "how": "blend", "lean": 0, "label": "No", "out": out("mix-odd-way") },
        { "name": "stack-one", "kind": "stack", "a": a, "ranges": [{ "brain": "a", "start": 0, "end": 2 }, { "brain": "a", "start": 1, "end": 1 }], "label": "Tall", "out": out("stack-one") },
        { "name": "stack-two", "kind": "stack", "a": a, "b": b, "ranges": [{ "brain": "a", "start": 0, "end": 0 }, { "brain": "b", "start": "1", "end": 2.5 }], "label": "Both", "out": out("stack-two") },
        { "name": "stack-short", "kind": "stack", "a": a, "ranges": [{ "brain": "a", "start": 1, "end": 1 }], "label": "Short one", "out": out("stack-short") },
        { "name": "stack-no-b", "kind": "stack", "a": a, "ranges": [{ "brain": "b", "start": 0, "end": 0 }], "label": "No", "out": out("stack-no-b") },
        { "name": "stack-range", "kind": "stack", "a": a, "ranges": [{ "brain": "a", "start": 2, "end": 5 }], "label": "No", "out": out("stack-range") },
        { "name": "refusals-strongest", "kind": "refusals", "a": a, "dirs": p(&f("direction")), "choice": "strongest", "layers": 3, "strength": 1, "label": "Plain", "out": out("refusals-strongest") },
        { "name": "refusals-middle", "kind": "refusals", "a": p(&f("a16")), "dirs": p(&f("direction")), "choice": "middle", "layers": 3, "strength": 0.5, "label": "Half", "out": out("refusals-middle") },
        { "name": "refusals-all", "kind": "refusals", "a": p(&f("a32")), "dirs": p(&f("direction")), "choice": "all", "layers": 3, "strength": 1.5, "label": "All", "out": out("refusals-all") },
        { "name": "refusals-past-top", "kind": "refusals", "a": a, "dirs": p(&f("direction")), "choice": "all", "layers": 9, "strength": 1, "label": "Past", "out": out("refusals-past-top") },
    ]);
    let mut mine = serde_json::Map::new();
    for j in jobs.as_array().unwrap() {
        let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
        let dst = PathBuf::from(s("out"));
        let sig = Signal::default();
        let mut blocks = Value::Null;
        let done: Result<(Value, Value), String> = match s("kind").as_str() {
            "mix" => merge::mix_gguf(&s("a"), &s("b"), &s("parent"), &s("how"), j.get("lean"), merge::Dose::of(&s("how"), None, None), &s("label"), &dst, &mut |_| {}, &sig).map(|_| (Value::Null, Value::Null)),
            "stack" => merge::stack_gguf(&s("a"), &s("b"), j["ranges"].as_array().unwrap(), &s("label"), &dst, &mut |_| {}, &sig).map(|_| (Value::Null, Value::Null)),
            _ => {
                let dirs = merge::read_directions(Path::new(&s("dirs"))).unwrap();
                let picked = merge::pick_layers(&dirs, &s("choice"), j["layers"].as_f64().unwrap());
                blocks = json!(picked.iter().map(|x| *x as i64).collect::<Vec<_>>());
                merge::remove_refusals(&s("a"), &dst, &dirs, &picked, j["strength"].as_f64().unwrap(), &s("label"), &mut |_| {}, &sig).map(|(e, l)| (json!(e), json!(l.iter().map(|x| *x as i64).collect::<Vec<_>>())))
            }
        };
        let got = match done {
            Ok((edited, layers)) => json!({ "sha256": lightsmith_brain::hash::sha256_file(&dst).unwrap(), "blocks": blocks, "edited": edited, "layers": layers }),
            Err(e) => json!({ "error": e, "blocks": blocks }),
        };
        assert!(!root.join(format!("out-{}.gguf.part", s("name"))).exists(), "{}: a .part file was left", s("name"));
        mine.insert(s("name"), got);
    }
    let mine = Value::Object(mine);
    let app = bob::app("src/lab-merge.js");
    let golden_dir = Path::new(HERE).join("tests").join("golden");
    let golden_file = golden_dir.join("lab-merge.json");
    let against = bob::against(app.as_deref(), &golden_dir);
    let want: Value = match &app {
        Some(app) => {
            let jf = root.join("jobs.json");
            let of = root.join("node.json");
            // Node writes its own copies beside Rust's, so each is compared by what it wrote itself.
            let node_jobs: Vec<Value> = jobs
                .as_array()
                .unwrap()
                .iter()
                .map(|j| {
                    let mut j = j.clone();
                    j["out"] = json!(j["out"].as_str().unwrap().replace("out-", "node-"));
                    j
                })
                .collect();
            std::fs::write(&jf, Value::Array(node_jobs).to_string()).unwrap();
            let st = std::process::Command::new("node").arg(Path::new(HERE).join("tests").join("lab").join("node-merge.mjs")).arg(app).arg(&jf).arg(&of).status().expect("node");
            assert!(st.success(), "node-merge.mjs failed");
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&of).unwrap()).unwrap();
            if std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1") {
                bob::record(&golden_dir, app);
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => serde_json::from_str(&std::fs::read_to_string(&golden_file).expect("tests/golden/lab-merge.json (record with BOB_APP)")).unwrap(),
    };
    for (name, w) in want.as_object().unwrap() {
        assert_eq!(&mine[name], w, "{name}: {against}");
    }
    assert_eq!(mine.as_object().unwrap().len(), want.as_object().unwrap().len(), "{against}");
    println!("    {against}");
}

// ---------------------------------------------------------------- the job queue (lab_queue.rs)

fn queue_of(r: &Reply) -> Vec<(String, String)> {
    r.body["queue"]["items"].as_array().unwrap().iter().map(|x| (x["kind"].as_str().unwrap().to_string(), x["state"].as_str().unwrap().to_string())).collect()
}

fn a_queue_runs_its_jobs() {
    use lightsmith_brain::lab_queue::tick;
    let lab = lab_home("queue", json!({ "reply": "16" }), json!({}));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/queue", json!({ "pause": true }));
    assert_eq!(r.body["queue"]["paused"], true, "{}", r.body);
    let r = lab.post("/api/lab/queue", json!({ "add": { "kind": "challenge", "label": "Sums\nfirst", "body": { "challenge": { "from": "own-moe", "packs": ["sums"] }, "unload": false } } }));
    assert_eq!(r.status, 200, "{}", r.body);
    let first = &r.body["queue"]["items"][0];
    assert_eq!((first["label"].clone(), first["state"].clone(), first.get("body").is_none()), (json!("Sums first"), json!("waiting"), true));
    lab.post("/api/lab/queue", json!({ "add": { "kind": "watch", "body": { "brain": "gone" } } }));
    let r = lab.post("/api/lab/queue", json!({ "add": { "kind": "ladder", "body": { "from": "nope" } } }));
    let three = |a: &str, b: &str, c: &str| vec![("challenge".to_string(), a.to_string()), ("watch".to_string(), b.to_string()), ("ladder".to_string(), c.to_string())];
    assert_eq!(queue_of(&r), three("waiting", "waiting", "waiting"));
    let bad = lab.post("/api/lab/queue", json!({ "add": { "kind": "bake" } }));
    assert_eq!((bad.status, bad.body["error"].clone()), (400, json!("That kind of job can't go in the queue.")));
    // Moved down and back up; a remove of nothing changes nothing.
    let id = |r: &Reply, i: usize| r.body["queue"]["items"][i]["id"].as_str().unwrap().to_string();
    let r = lab.post("/api/lab/queue", json!({ "move": id(&r, 0), "by": "x" }));
    assert_eq!(queue_of(&r)[0].0, "watch");
    let r = lab.post("/api/lab/queue", json!({ "move": id(&r, 1), "by": -3 }));
    assert_eq!(queue_of(&r)[0].0, "challenge");
    assert_eq!(queue_of(&lab.post("/api/lab/queue", json!({ "remove": "q-none" }))).len(), 3);
    assert_eq!(tick(&lab.brain), "wait", "paused");
    lab.post("/api/lab/queue", json!({ "pause": false }));
    // The challenge starts with Bob's brain let go (unload), then the queue waits for it.
    assert_eq!(tick(&lab.brain), "running");
    let saved = read(&lab.lab_dir().join("queue.json"));
    assert_eq!(saved["items"][0]["body"], json!({ "challenge": { "from": "own-moe", "packs": ["sums"] } }), "unload is never kept");
    let run_id = saved["items"][0]["runId"].as_str().unwrap().to_string();
    assert_eq!(lab.brain.lab.job().map(|j| j.id), Some(run_id.clone()));
    assert_eq!(tick(&lab.brain), "running");
    until(&rx, is_done);
    let deadline = Instant::now() + Duration::from_secs(10);
    while lab.brain.lab.busy() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    // Its job done, the entry is done, and the watch is next: its brain is gone, so it fails, and the queue goes on.
    assert_eq!(tick(&lab.brain), "failed");
    assert_eq!(tick(&lab.brain), "failed");
    assert_eq!(tick(&lab.brain), "empty");
    let r = lab.post("/api/lab/queue", json!({}));
    assert_eq!(queue_of(&r), three("done", "failed", "failed"));
    let items = &r.body["queue"]["items"];
    assert_eq!(items[1]["note"], "Pick a brain to record.");
    assert!(items[2]["note"].as_str().is_some_and(|n| !n.is_empty()), "{items}");
    assert_eq!(items[0]["runId"], json!(run_id));
    // The Lab page shows the queue as held.
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let view = (find(&groups, "GET", "/api/lab").unwrap().handle)(&lab.brain, &Call::get("/api/lab"));
    assert_eq!(view.body["queue"], r.body["queue"]);
    assert_eq!(read(&lab.lab_dir().join("queue.json"))["items"].as_array().unwrap().len(), 3);
    let r = lab.post("/api/lab/queue", json!({ "clear": true }));
    assert!(queue_of(&r).is_empty());
    // The adds, the pauses and each look's changes were told to the page.
    let told = rx.try_iter().filter(|e| e["type"] == "lab-queue").count();
    assert!(told >= 2, "{told}");
    lab.all_stopped();
}

fn the_queue_timer_and_the_engine_check() {
    use lightsmith_brain::lab_queue::{recheck_tick, start_timer_every, tick, timers};
    let lab = lab_home("recheck", json!({}), json!({ "labRecheck": true }));
    let cfg_file = lab.root.join("config.json");
    let mut cfg: Value = serde_json::from_str(&std::fs::read_to_string(&cfg_file).unwrap()).unwrap();
    cfg["models"] = json!({ "bob": "own-moe" });
    std::fs::write(&cfg_file, cfg.to_string()).unwrap();
    let build = |v: &str| std::fs::write(lab.tools.join("bob-brainengine.json"), json!({ "version": v }).to_string()).unwrap();
    let recheck = || read(&lab.lab_dir().join("recheck.json"));
    let version_is = |v: &str| recheck()["version"].as_str().is_some_and(|x| x.ends_with(&format!(" {v}")));
    build("b1");
    assert_eq!(recheck_tick(&lab.brain), "baseline");
    assert!(version_is("b1"), "{}", recheck());
    assert_eq!(recheck_tick(&lab.brain), "same");
    build("b2");
    assert_eq!(recheck_tick(&lab.brain), "queued");
    let st = recheck();
    assert!(version_is("b2"));
    assert_eq!((st["pending"]["brainId"].clone(), st["pending"]["name"].clone(), st["pending"]["before"].clone()), (json!("own-moe"), json!("Test Experts"), Value::Null));
    let r = lab.post("/api/lab/queue", json!({}));
    let item = r.body["queue"]["items"][0].clone();
    assert_eq!((item["label"].clone(), item["idle"].clone(), item["id"].clone()), (json!("Check Test Experts after the engine update"), json!(true), st["pending"]["queueId"].clone()));
    assert_eq!(recheck_tick(&lab.brain), "waiting");
    // It waits for Bob to be quiet ten minutes, which nothing here can tell without the chat desk.
    assert_eq!(tick(&lab.brain), "wait");
    assert!(!lab.brain.lab.busy());
    lab.post("/api/lab/queue", json!({ "remove": item["id"] }));
    assert_eq!(recheck_tick(&lab.brain), "checked");
    let st = recheck();
    assert!(st.get("pending").is_none() && version_is("b2"), "{st}");
    assert_eq!((st["last"]["after"].clone(), st["last"]["warn"].clone(), st["last"]["note"].clone()), (Value::Null, json!(""), json!("The check didn't finish.")));
    // The timer: one for a Lab however often it is asked, looking on its own, and gone when the brain stops.
    let before = timers();
    let b2 = brain_at(&lab.root);
    start_timer_every(&b2, Duration::from_millis(50));
    start_timer_every(&b2, Duration::from_millis(50));
    assert_eq!(timers(), before + 1);
    lab.post("/api/lab/queue", json!({ "clear": true }));
    build("b3");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !version_is("b3") && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(version_is("b3"), "the timer didn't look: {}", recheck());
    drop(b2);
    let deadline = Instant::now() + Duration::from_secs(5);
    while timers() > before && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(timers(), before, "the queue's timer outlived its brain");
    lab.all_stopped();
}

// ---------------------------------------------------------------- Give it eyes / Give it ears (lab_senses.rs)

/// A reader with eyes whose translator speaks `width`-wide (the test brains listen 8-wide).
fn eyes_reader(path: &Path, width: u32) {
    let kv = vec![k("general.architecture", W::Str("clip".into())), k("clip.has_vision_encoder", W::Bool(true)), k("clip.vision.projection_dim", W::U32(width))];
    write_gguf_file(path, &kv, &[t("v.blk.0.attn.weight", &[4, 4], 0, 7)]);
}

/// A made-up key, never a real one.
const HF_KEY: &str = "hf_madeUpKeyForTests000";

/// Hugging Face and the address it sends a file on to, held in memory: (address, status, headers, body), and every
/// request noted with whether it carried the key.
type HubPage = (String, u16, Vec<(String, String)>, Vec<u8>);
struct FakeHub {
    pages: Vec<HubPage>,
    asked: std::sync::Mutex<Vec<(String, bool)>>,
}

impl lightsmith_brain::outside::Fetch for FakeHub {
    fn open(&self, _method: &str, url: &str, headers: &[(String, String)], _cut: &std::sync::Arc<lightsmith_brain::outside::Cut>) -> Result<lightsmith_brain::outside::Opened, String> {
        let keyed = headers.iter().any(|(k, v)| k == "authorization" && v == &format!("Bearer {HF_KEY}"));
        self.asked.lock().unwrap().push((url.to_string(), keyed));
        let (_, status, h, body) = self.pages.iter().find(|p| p.0 == url).cloned().unwrap_or((String::new(), 404, vec![], vec![]));
        Ok(lightsmith_brain::outside::Opened { status, headers: h, body: Box::new(std::io::Cursor::new(body)) })
    }
}

/// A senses job's end: its lab-done event, then the run saved as it ended (Node tells it after the broadcast).
fn finished(rx: &Receiver<Value>) -> Value {
    let done = until(rx, is_done).pop().unwrap();
    until(rx, |e| e["type"] == "lab" && e["run"]["state"] != "running");
    done
}

fn eyes_attached_tried_and_measured() {
    let lab = lab_home("senses", json!({ "reply": "Purple and orange, 2, on the left." }), json!({}));
    let rx = lab.brain.lab.listen();
    let eyes = lab.root.join("home").join("own").join("eyes-8.gguf");
    eyes_reader(&eyes, 8);
    let narrow = lab.root.join("home").join("own").join("eyes-16.gguf");
    eyes_reader(&narrow, 16);

    // A brain with no reader can't be tried.
    let r = lab.post("/api/lab/senses/try", json!({ "brain": "own-bias" }));
    assert_eq!(r.body["error"], "Bias Experts has no eyes or ears to try. Attach a reader first.");

    // A reader that doesn't line up fails the job at its first step, and nothing is attached.
    let r = lab.post("/api/lab/senses/attach", json!({ "brain": "own-bias", "source": narrow.to_string_lossy() }));
    assert_eq!(r.status, 200, "{}", r.body);
    let done = finished(&rx);
    assert_eq!(done["ok"], false);
    assert!(done["error"].as_str().unwrap().starts_with("Doesn't line up: its translator speaks 16-wide, and this brain listens 8-wide."), "{done}");
    assert!(!lab.root.join("home").join("inn").join("bob").join("lab").join("senses").join("attached.json").exists());

    // One that does: the pair goes into Bob as a brain of its own, the reader used where it is.
    let r = lab.post("/api/lab/senses/attach", json!({ "brain": "own-bias", "source": eyes.to_string_lossy() }));
    let steps: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert_eq!(steps, ["Check it lines up", "Use your file where it is", "Put the pair into Bob"]);
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    assert_eq!(run["report"]["attached"], json!({ "id": "lab-bias-experts-eyes", "name": "Bias Experts with eyes (made in the Lab)", "senses": ["sight"] }));
    assert_eq!((run["state"].clone(), run["progress"].clone(), run["stepLabel"].clone()), (json!("done"), json!(100), json!("")));
    let made = read(&lab.root.join("home").join("inn").join("bob").join("lab").join("made.json"));
    let pair = made.as_array().unwrap().iter().find(|m| m["id"] == "lab-bias-experts-eyes").unwrap();
    assert_eq!(pair["mmproj"], json!(eyes.to_string_lossy()));
    // An own brain's jobs are [] (truthy, so not Node's fallback of ["bob"]), and eyes are added.
    assert_eq!(pair["jobs"], json!(["eyes"]));
    let settings = read(&lab.root.join("home").join("inn").join("bob").join("settings.json"));
    assert_eq!(settings["llamacpp"]["models"]["lab-bias-experts-eyes"]["mmproj"], json!(eyes.to_string_lossy()));
    // It is one of the Lab's brains now, with eyes.
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let get = find(&groups, "GET", "/api/lab/senses").unwrap();
    let v = (get.handle)(&lab.brain, &Call::get("/api/lab/senses")).body;
    let b = v["brains"].as_array().unwrap().iter().find(|b| b["id"] == "lab-bias-experts-eyes").cloned().unwrap_or(Value::Null);
    assert_eq!((b["sight"].clone(), b["madeInLab"].clone()), (json!(true), json!(true)), "{v}");
    assert_eq!(v["attached"][0]["reader"], json!(eyes.to_string_lossy()));

    // Try: the pack's own picture, at temperature 0 with thinking off, on a server of its own that stops after.
    let r = lab.post("/api/lab/senses/try", json!({ "brain": "own-moe" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["answer"], "Purple and orange, 2, on the left.");
    assert_eq!((r.body["question"].clone(), r.body["sample"].clone()), (json!("There are two squares. What colours are they? Name both."), json!(true)));
    let asks: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("ask\t")).collect();
    assert_eq!(asks.last().unwrap(), "ask\t0\tnull\tfalse\ttrue");
    // The person's own picture, and a question in their words; a file that isn't a picture is refused before anything starts.
    let png = "iVBORw0KGgo=";
    let r = lab.post("/api/lab/senses/try", json!({ "brain": "own-moe", "upload": format!("data:image/png;base64,{png}"), "question": "  What\n is   it? " }));
    assert_eq!((r.body["question"].clone(), r.body["sample"].clone()), (json!("What is it?"), json!(false)), "{}", r.body);
    let r = lab.post("/api/lab/senses/try", json!({ "brain": "own-moe", "sense": "hearing", "upload": png }));
    assert_eq!(r.body["error"], "That isn't a sound the engine can read (WAV or MP3).");
    // A brain with no reader can't be tried. The own brain the pair was made from has left the Lab's list: the pair
    // uses the same file, and Node's labBrains lists one brain per file, the catalogue's (the pair) first.
    let r = lab.post("/api/lab/senses/try", json!({ "brain": "own-bias" }));
    assert_eq!(r.body["error"], "Pick a brain first.");
    assert!(!lab.brain.lab.busy(), "Try left the Lab's job held");

    // Measure: both packs and the quick quiz, as a Lab job, kept in senses/measures.json.
    let r = lab.post("/api/lab/senses/measure", json!({ "brain": "own-moe" }));
    let ids: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["serve", "sight", "hearing", "quiz"]);
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let runs = lab.runs();
    let run = runs.as_array().unwrap().last().unwrap();
    // The reply gets the count of two, the left side and both colours right in pictures, and two beeps in sounds.
    assert_eq!(run["report"]["senses"]["packs"], json!({ "sight": { "score": 21, "right": 3, "of": 14 }, "hearing": { "score": 17, "right": 1, "of": 6 } }));
    assert_eq!(run["report"]["misses"]["sight"].as_array().unwrap().len(), 6);
    assert_eq!(run["step"], "quiz", "Measure's own runner leaves the last step named");
    let kept = read(&lab.root.join("home").join("inn").join("bob").join("lab").join("senses").join("measures.json"));
    assert_eq!(kept[0]["brain"], "own-moe");
    assert!(kept[0]["quiz"].is_number(), "{kept}");
    lab.all_stopped();
}

fn eyes_from_hugging_face_and_forgotten() {
    let mut lab = lab_home("senses-hf", json!({}), json!({}));
    let rx = lab.brain.lab.listen();
    let tmp = lab.root.join("eyes.gguf");
    eyes_reader(&tmp, 8);
    let bytes = std::fs::read(&tmp).unwrap();
    let file = "https://huggingface.co/someone/eyes/resolve/main/mmproj-eyes.gguf";
    let cdn = "https://cdn.example.org/blobs/eyes";
    let hub = std::sync::Arc::new(FakeHub {
        pages: vec![
            (file.into(), 302, vec![("location".into(), cdn.into())], vec![]),
            (cdn.into(), 200, vec![("content-length".into(), bytes.len().to_string())], bytes.clone()),
        ],
        asked: Default::default(),
    });
    lab.brain.fetch = hub.clone();
    lab.brain.machine.env.insert("HF_TOKEN".into(), HF_KEY.into());

    // Checked from its start first, then downloaded into the Lab's own senses folder.
    let r = lab.post("/api/lab/senses/check", json!({ "brain": "own-bias", "source": "hf:someone/eyes:mmproj-eyes.gguf" }));
    assert_eq!((r.body["ok"].clone(), r.body["where"].clone(), r.body["bytes"].clone()), (json!(true), json!("someone/eyes, mmproj-eyes.gguf on Hugging Face"), json!(bytes.len())), "{}", r.body);
    let r = lab.post("/api/lab/senses/attach", json!({ "brain": "own-bias", "source": "someone/eyes" }));
    assert_eq!(r.body["error"], "Pick which file in that repo is the reader.");
    lab.post("/api/lab/senses/attach", json!({ "brain": "own-bias", "source": "hf:someone/eyes:mmproj-eyes.gguf" }));
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let got = lab.root.join("home").join("models").join("bob").join("lab").join("senses").join("someone-eyes").join("mmproj-eyes.gguf");
    assert_eq!(std::fs::read(&got).unwrap(), bytes);
    let senses = lab.root.join("home").join("inn").join("bob").join("lab").join("senses");
    let left: Vec<String> = std::fs::read_dir(&senses).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["attached.json"], "a peek file was left behind");
    // The key went to huggingface.co only, never on to the address the file was sent to.
    for (url, keyed) in hub.asked.lock().unwrap().iter() {
        assert_eq!(*keyed, url.starts_with("https://huggingface.co/"), "{url}");
    }
    for f in ["home/inn/bob/lab/made.json", "home/inn/bob/lab/senses/attached.json", "home/inn/bob/lab/runs.json", "home/inn/bob/settings.json"] {
        assert!(!std::fs::read_to_string(lab.root.join(f)).unwrap().contains(HF_KEY), "{f} holds the key");
    }

    // Forgetting the pair takes it out of Bob and deletes the reader the Lab downloaded.
    let r = lab.post("/api/lab/senses/forget", json!({ "id": "lab-bias-experts-eyes" }));
    assert_eq!(r.body, json!({ "forgot": "lab-bias-experts-eyes" }));
    assert!(!got.exists());
    assert_eq!(read(&lab.root.join("home").join("inn").join("bob").join("lab").join("made.json")), json!([]));
    // Its row is kept as null, as Node's saveSettings keeps it.
    assert_eq!(read(&lab.root.join("home").join("inn").join("bob").join("settings.json"))["llamacpp"]["models"]["lab-bias-experts-eyes"], Value::Null);
    // A reader of your own is never deleted.
    let mine = lab.root.join("home").join("own").join("moe-mmproj.gguf");
    std::fs::write(lab.root.join("home").join("inn").join("bob").join("lab").join("senses").join("attached.json"), json!([{ "id": "lab-x-eyes", "reader": mine.to_string_lossy() }]).to_string()).unwrap();
    lab.post("/api/lab/senses/forget", json!({ "id": "lab-x-eyes" }));
    assert!(mine.exists());
}

// ---------------------------------------------------------------- how much it can hold (lab_context.rs)

fn the_context_ladder_and_the_forgetting_chat() {
    // The fake brain answers "lantern" to everything: the note at 1K, not the one at 4K (it says "otter").
    let lab = lab_home("context", json!({ "reply": "lantern", "promptTimings": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/context/plan", json!({ "brain": "own-moe", "sizes": [1024, 4096], "forget": true }));
    assert_eq!((r.body["problems"].clone(), r.body["sizes"].clone()), (json!([]), json!([1024, 4096])), "{}", r.body);
    let r = lab.post("/api/lab/context/start", json!({ "brain": "own-moe", "sizes": [1024, 4096], "forget": true }));
    let ids: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["start", "n1024", "n4096", "forget"], "{}", r.body);
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let runs = lab.runs();
    let rec = &runs.as_array().unwrap().last().unwrap()["report"]["context"];
    let rows: Vec<Value> = rec["rows"].as_array().unwrap().iter().map(|r| json!([r["label"], r["found"], r["firstWordS"], r["writeTps"], r["readTps"], r["depth"]])).collect();
    assert_eq!(rows, [json!(["1K", true, 1.2, 20, 100, 25]), json!(["4K", false, 1.2, 20, 100, 50])], "{rec}");
    assert!(rec["rows"][1]["tokens"].as_u64().unwrap() > 1000, "{rec}");
    // The forgetting chat: the newest turns that fit 2K tokens, asked about the first.
    let f = &rec["forget"];
    assert_eq!((f["window"].clone(), f["turns"].clone(), f["whole"]["right"].clone(), f["windowed"]["right"].clone()), (json!(2048), json!(20), json!(false), json!(false)), "{f}");
    assert!(f["keptFrom"].as_u64().unwrap() > 1, "{f}");
    assert_eq!(rec["saw"], "Writing went from 20 words a second at 1K to 20 at 4K, and the first word took 1.2 s to arrive at 4K. It missed the note at 4K. It didn't remember the cat even with the whole chat.");
    // One server, big enough for the forgetting chat, with the cache squeezed to the default.
    let servers: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-server\t")).collect();
    assert_eq!(servers.len(), 1, "{servers:#?}");
    assert!(servers[0].contains("\t-c\t9216\t") && servers[0].contains("\t-fa\ton\t-ctk\t"), "{}", servers[0]);
    // Every question without thinking: the needle and the essay at each size, then the two forgetting questions.
    let asks: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("ask\t")).collect();
    assert_eq!(asks.len(), 6, "{asks:#?}");
    assert!(asks.iter().all(|a| a.contains("\tfalse\t")), "{asks:#?}");
    let kept = read(&lab.root.join("home").join("inn").join("bob").join("lab").join("context").join("own-moe.json"));
    assert_eq!(kept[0]["brain"]["id"], "own-moe");
    lab.all_stopped();
}

// ---------------------------------------------------------------- Diffusion brains (lab_diffusion.rs)

/// The diffusion runner's last word, once it has one (the events until then).
fn diffusion_ended(rx: &Receiver<Value>) -> Value {
    let evs = until(rx, |e| e["type"] == "lab-diffusion" && e["now"]["state"] != "running");
    evs.last().unwrap()["now"].clone()
}

fn a_diffusion_brain_fills_its_block_in() {
    let lab = lab_home("diffusion", json!({ "reply": "The sky is blue." }), json!({}));
    let ext = if cfg!(windows) { ".exe" } else { "" };
    std::fs::copy(std::env::current_exe().unwrap(), lab.tools.join(format!("llama-diffusion-cli{ext}"))).unwrap();
    let dream = lab.root.join("home").join("own").join("llada.gguf");
    write_gguf_file(&dream, &[k("general.architecture", W::Str("llada".into()))], &[]);
    let mut cfg = read(&lab.root.join("config.json"));
    cfg["ownModels"].as_array_mut().unwrap().push(json!({ "id": "own-llada", "name": "Blocks", "gguf": dream.to_string_lossy() }));
    std::fs::write(lab.root.join("config.json"), cfg.to_string()).unwrap();
    let view = || lightsmith_brain::lab_pages::get_diffusion(&lab.brain, &Call::get("/api/lab/diffusion")).body;
    let v = view();
    assert_eq!((v["tool"].clone(), v["brains"][0]["id"].clone(), v["now"].clone()), (json!(true), json!("own-llada"), Value::Null), "{v}");
    let rx = lab.brain.lab.listen();

    // The checks, in Node's order.
    for (body, e) in [
        (json!({}), "Pick one of the diffusion brains."),
        (json!({ "brain": "own-moe", "prompt": "hi" }), "Pick one of the diffusion brains."),
        (json!({ "brain": "own-llada", "prompt": "  " }), "Type something to ask."),
    ] {
        let r = lab.post("/api/lab/diffusion/try", body);
        assert_eq!((r.status, r.body["error"].as_str()), (400, Some(e)), "{}", r.body);
    }

    // Asked: the block fills in, frame by frame, and the last frame is the answer.
    let r = lab.post("/api/lab/diffusion/try", json!({ "brain": "own-llada", "prompt": " Why is the sky blue? ", "steps": "32", "length": 128 }));
    assert_eq!(
        r.body["started"],
        json!({ "brain": "Blocks", "prompt": "Why is the sky blue?", "step": 0, "of": 32, "text": "", "state": "running", "error": "", "seconds": 0 }),
        "{}",
        r.body
    );
    let now = diffusion_ended(&rx);
    assert_eq!((now["state"].clone(), now["text"].clone(), now["step"].clone(), now["of"].clone()), (json!("done"), json!("The sky is blue."), json!(32), json!(32)), "{now}");
    assert_eq!(view()["now"], now);
    let runs: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-diffusion-cli\t")).collect();
    let want = ["-m", &dream.to_string_lossy(), "-p", "Why is the sky blue?", "-ub", "384", "-b", "384", "-c", "384", "--diffusion-steps", "32", "--temp", "0", "--seed", "1", "--diffusion-visual", "--diffusion-block-length", "32"].join("\t");
    assert_eq!(runs, [format!("llama-diffusion-cli\t{want}")]);

    // One at a time; Stop ends it, keeping what it had written.
    std::fs::write(lab.tools.join("fake.json"), json!({ "reply": "The sky is blue.", "diffusionHang": true }).to_string()).unwrap();
    let r = lab.post("/api/lab/diffusion/try", json!({ "brain": "own-llada", "prompt": "Again?" }));
    assert_eq!(r.body["started"]["of"], 64, "{}", r.body);
    // Frames within 0.7 s of the last word sent aren't sent (Node's throttle); the page's view has them.
    let end = Instant::now() + Duration::from_secs(60);
    while view()["now"]["text"] != "The sky" {
        assert!(Instant::now() < end, "{}", view());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(view()["now"]["step"], 32);
    let r = lab.post("/api/lab/diffusion/try", json!({ "brain": "own-llada", "prompt": "Again?" }));
    assert_eq!(r.body["error"], "A diffusion brain is already writing. Wait for it, or stop it.");
    let r = lab.post("/api/lab/diffusion/stop", json!({}));
    assert_eq!(r.body, json!({ "stopped": true }));
    let now = diffusion_ended(&rx);
    assert_eq!((now["state"].clone(), now["error"].clone(), now["text"].clone()), (json!("stopped"), json!("You stopped it."), json!("The sky")), "{now}");
    assert_eq!(lab.post("/api/lab/diffusion/stop", json!({})).body, json!({ "stopped": false }));

    // A runner that fails: its last words.
    std::fs::write(lab.tools.join("fake.json"), json!({ "reply": "The sky is blue.", "diffusionFail": true }).to_string()).unwrap();
    lab.post("/api/lab/diffusion/try", json!({ "brain": "own-llada", "prompt": "Once more" }));
    let now = diffusion_ended(&rx);
    assert_eq!((now["state"].clone(), now["error"].clone()), (json!("failed"), json!("The diffusion runner stopped (error: out of memory).")), "{now}");

    // Not from the phone.
    let phone = (lightsmith_brain::lab_diffusion::post)(&lab.brain, &Call { local: false, ..Call::post("/api/lab/diffusion/try", json!({})) });
    assert_eq!((phone.status, phone.body["error"].clone()), (403, json!("Diffusion brains run on this replicant matrix itself, not from the phone.")));
    lab.all_stopped();
}

// ---------------------------------------------------------------- bring in a full-size brain (lab_full.rs)

/// A full-size download's last word (the events until then).
fn full_ended(rx: &Receiver<Value>) -> Value {
    let evs = until(rx, |e| e["type"] == "lab-full" && !["downloading", "joining"].contains(&e["full"]["state"].as_str().unwrap_or("")));
    evs.last().unwrap()["full"].clone()
}

fn a_full_size_brain_brought_in_from_hugging_face() {
    let mut lab = lab_home("full", json!({}), json!({}));
    let rx = lab.brain.lab.listen();
    let tmp = lab.root.join("big.gguf");
    write_gguf_file(&tmp, &[k("general.architecture", W::Str("llama".into())), k("general.name", W::Str("Big".into()))], &[]);
    let bytes = std::fs::read(&tmp).unwrap();
    let api = |repo: &str| format!("https://huggingface.co/api/models/{repo}?blobs=true");
    let card = json!({ "cardData": { "license": "apache-2.0" }, "gated": false, "siblings": [
        { "rfilename": "big-BF16.gguf", "size": bytes.len() }, { "rfilename": "big-Q4_K_M.gguf", "size": 10 }, { "rfilename": "mmproj-big-f16.gguf", "size": 5 },
    ] });
    let hub = std::sync::Arc::new(FakeHub {
        pages: vec![
            (api("someone/big-GGUF"), 200, vec![], card.to_string().into_bytes()),
            ("https://huggingface.co/someone/big-GGUF/resolve/main/big-BF16.gguf".into(), 200, vec![("content-length".into(), bytes.len().to_string())], bytes.clone()),
            (api("someone/weights"), 200, vec![], json!({ "siblings": [{ "rfilename": "model.safetensors", "size": 9 }] }).to_string().into_bytes()),
            (api("someone/gone-GGUF"), 200, vec![], json!({ "siblings": [{ "rfilename": "gone-F16.gguf", "size": 9 }] }).to_string().into_bytes()),
            (
                api("someone/split"),
                200,
                vec![],
                json!({ "cardData": { "license": ["mit"] }, "gated": "auto", "tags": ["license:other"], "siblings": [
                    { "rfilename": "x/H-BF16-00001-of-00002.gguf", "size": 6e9 }, { "rfilename": "x/H-BF16-00002-of-00002.gguf", "size": 5e9 }, { "rfilename": "H-Q4_0.gguf", "size": 1 },
                ] })
                .to_string()
                .into_bytes(),
            ),
        ],
        asked: Default::default(),
    });
    lab.brain.fetch = hub.clone();
    lab.brain.machine.env.insert("HF_TOKEN".into(), HF_KEY.into());

    // Looked up from its card: the full-size files only, the running ones counted.
    let r = lab.post("/api/lab/full/look", json!({ "input": "someone/big-GGUF" }));
    assert_eq!(
        r.body,
        json!({ "ok": true, "kind": "hf", "repo": "someone/big-GGUF", "revision": "", "name": "big-GGUF", "license": "apache-2.0", "licenseKnown": true, "gated": false,
            "files": [{ "file": "big-BF16.gguf", "gb": 0, "fits": "Fits the Lab's ways (up to 9 GB).", "full": true }], "running": 1 })
    );
    let r = lab.post("/api/lab/full/look", json!({ "input": "someone/weights" }));
    assert_eq!(r.body["warn"], "someone/weights has safetensors weights, not GGUF files. The Lab can't convert those here yet; look for a -GGUF repo of the same brain.");
    assert_eq!(r.body["note"], "No licence on its card, so there's no clear right to share what you make from it: keep it private.");
    // A brain in parts is listed once, by its first part, with the whole size (Node's answers to the same card).
    let r = lab.post("/api/lab/full/look", json!({ "input": "someone/split" }));
    assert_eq!(
        r.body,
        json!({ "ok": true, "kind": "hf", "repo": "someone/split", "revision": "", "name": "split", "license": "mit", "licenseKnown": true, "gated": true,
            "files": [{ "file": "x/H-BF16-00001-of-00002.gguf", "gb": 11, "fits": "Too big for the Lab's ways (they stop at 9 GB); it would only run, not be worked on.", "full": true, "parts": 2,
                "note": "2 parts; the Lab fetches them all and joins them into one file." }], "running": 1 })
    );
    let r = lab.post("/api/lab/full/look", json!({ "input": "hf:someone/split:nope-F16.gguf" }));
    assert_eq!(r.body, json!({ "ok": false, "error": "someone/split has no full-size file called nope-F16.gguf." }));
    let r = lab.post("/api/lab/full/look", json!({ "input": "someone/none" }));
    assert_eq!(r.body, json!({ "ok": false, "error": "Hugging Face has no model called someone/none." }));

    // A part left from before that the server won't continue is thrown away, and the file comes down whole.
    let dir = lab.root.join("home").join("models").join("bob").join("lab").join("full-size");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("big-BF16.gguf.part"), b"old").unwrap();
    let r = lab.post("/api/lab/full/get", json!({ "input": "someone/big-GGUF" }));
    assert_eq!((r.body["state"].clone(), r.body["name"].clone(), r.body["parts"].clone()), (json!("downloading"), json!("big-GGUF"), json!(1)), "{}", r.body);
    let end = full_ended(&rx);
    assert_eq!((end["state"].clone(), end["added"]["id"].clone(), end["error"].clone()), (json!("done"), json!("own-big-gguf"), json!("")), "{end}");
    let got = dir.join("big-BF16.gguf");
    assert_eq!(std::fs::read(&got).unwrap(), bytes);
    assert!(!dir.join("big-BF16.gguf.part").exists());
    // On Bob's list after the brains already there.
    let own = read(&lab.root.join("home").join("inn").join("bob").join("settings.json"))["ownModels"].clone();
    let ids: Vec<&str> = own.as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["own-moe", "own-bias", "own-big-gguf"]);
    assert_eq!(own[2], json!({ "id": "own-big-gguf", "name": "big-GGUF", "gguf": got.to_string_lossy() }));
    let note = read(&dir.join("big-BF16.from.json"));
    assert_eq!((note["where"].clone(), note["license"].clone()), (json!("someone/big-GGUF on Hugging Face"), json!("apache-2.0")));
    // The key went to huggingface.co only, and nothing the Lab wrote holds it.
    for (url, keyed) in hub.asked.lock().unwrap().iter() {
        assert_eq!(*keyed, url.starts_with("https://huggingface.co/"), "{url}");
    }
    for f in ["home/inn/bob/settings.json", "home/models/bob/lab/full-size/big-BF16.from.json"] {
        assert!(!std::fs::read_to_string(lab.root.join(f)).unwrap().contains(HF_KEY), "{f} holds the key");
    }

    // Once here, it isn't fetched again; a file that isn't there fails and leaves no part.
    let r = lab.post("/api/lab/full/get", json!({ "input": "someone/big-GGUF" }));
    assert_eq!(r.body["error"], "big-BF16.gguf is already in the Lab's full-size folder. Add it from there instead (paste its path).");
    lab.post("/api/lab/full/get", json!({ "input": "someone/gone-GGUF" }));
    let end = full_ended(&rx);
    assert_eq!((end["state"].clone(), end["error"].clone()), (json!("failed"), json!("There's no file there.")), "{end}");
    assert!(!dir.join("gone-F16.gguf.part").exists() && !dir.join("gone-F16.gguf").exists());
    assert_eq!(lab.post("/api/lab/full/stop", json!({})).body, json!({ "stopped": false }));
}

// ---------------------------------------------------------------- MTP (lab_turbo.rs)

fn mtp_tried_with_a_draft() {
    let lab = lab_home("turbo", json!({ "reply": "def average(path): ..." }), json!({}));
    let rx = lab.brain.lab.listen();
    // A brain of the same family a third of the size or less guesses for the main one.
    let tiny = lab.root.join("home").join("own").join("tiny.gguf");
    write_gguf_file(&tiny, &[k("general.architecture", W::Str("qwen3moe".into()))], &[]);
    let mut cfg = read(&lab.root.join("config.json"));
    cfg["ownModels"].as_array_mut().unwrap().push(json!({ "id": "own-tiny", "name": "Tiny", "gguf": tiny.to_string_lossy() }));
    std::fs::write(lab.root.join("config.json"), cfg.to_string()).unwrap();

    let r = lab.post("/api/lab/turbo/plan", json!({ "brain": "own-moe", "draft": "own-tiny" }));
    assert_eq!(r.body["problems"], json!([]), "{}", r.body);
    let r = lab.post("/api/lab/turbo/start", json!({ "brain": "own-moe", "draft": "own-tiny", "guess": [4, 2] }));
    let ids: Vec<&str> = r.body["started"]["steps"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["off", "g2", "g4"], "{}", r.body);
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let runs = lab.runs();
    let rec = &runs.as_array().unwrap().last().unwrap()["report"]["turbo"];
    let rows: Vec<Value> = rec["rows"].as_array().unwrap().iter().map(|r| json!([r["label"], r["tps"], r["accept"], r["same"]])).collect();
    assert_eq!(rows, [json!(["Off", 20, null, true]), json!(["2 ahead", 20, null, true]), json!(["4 ahead", 20, null, true])]);
    assert_eq!((rec["best"].clone(), rec["guesser"].clone()), (Value::Null, json!({ "id": "own-tiny", "name": "Tiny" })));
    assert!(rec["saw"].as_str().unwrap().starts_with("MTP didn't make Test Experts faster here."), "{rec}");
    // Off on its own (a processor-only try allowed), then the draft beside it with the engine's new flag names.
    let servers: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("llama-server\t")).collect();
    assert_eq!(servers.len(), 3, "{servers:#?}");
    assert!(!servers[0].contains("\t-md\t"));
    assert!(servers[1].contains(&format!("\t-md\t{}\t--spec-draft-n-max\t2\t--spec-draft-n-min\t0\t-ngld\t99\t", tiny.to_string_lossy())), "{}", servers[1]);
    let kept = read(&lab.root.join("home").join("inn").join("bob").join("lab").join("turbo").join("own-moe.json"));
    assert_eq!(kept[0]["brain"]["id"], "own-moe");
    // Use this in Bob: the brain's MTP row.
    let r = lab.post("/api/lab/turbo/use", json!({ "brain": "own-moe", "draft": "own-tiny", "guess": 4 }));
    assert!(r.body["line"].as_str().unwrap().starts_with("MTP is on for Test Experts, with Tiny guessing 4 words ahead."), "{}", r.body);
    assert_eq!(read(&lab.root.join("home").join("inn").join("bob").join("settings.json"))["llamacpp"]["turbo"]["own-moe"], json!({ "on": true, "mtp": false, "draft": "own-tiny", "max": 4 }));
    lab.all_stopped();
}

// ---------------------------------------------------------------- My Lab's extras (lab_plus.rs)

fn fnri_scans() {
    let lab = lab_home("fnri", json!({ "brainEngine": true }), json!({}));
    let rx = lab.brain.lab.listen();
    let wd = lab.root.join("home").join("inn").join("bob").join("lab").join("watch").join("own-moe");
    // No brain picked: the page's lists only.
    let v = lab.post("/api/lab/watch/view", json!({})).body;
    assert_eq!((v["brain"].clone(), v["recordings"].clone(), v["live"].clone()), (json!(""), json!([]), Value::Null));
    let v = lab.post("/api/lab/watch/view", json!({ "brain": "own-moe" })).body;
    assert_eq!((v["brain"].clone(), v["experts"].clone(), v["layers"].clone(), v["live"].clone(), v["recordings"].clone()), (json!("own-moe"), json!(4), json!(2), json!({ "ok": true, "why": "" }), json!([])), "{v}");

    // A scan: two questions of one skill and two of the person's own (the same question once).
    let r = lab.post("/api/lab/watch/start", json!({ "brain": "own-moe", "skills": ["maths"], "per": 2, "own": { "name": "Mine", "questions": "A?\nA?\nB?" } }));
    assert_eq!(r.body["started"]["name"], "fNRI: Test Experts", "{}", r.body);
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let list = lab.post("/api/lab/watch/view", json!({ "brain": "own-moe" })).body["recordings"].clone();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!((list[0]["clips"].clone(), list[0]["words"].clone(), list[0]["skills"].clone()), (json!(4), json!(12), json!(["Maths", "Mine"])));
    assert_eq!(list[0]["name"], "Test Experts, 2 skills");
    assert!(list[0]["saw"].as_str().unwrap().starts_with("8 of 8 experts were picked at least once; 0 never were"), "{}", list[0]["saw"]);
    let id = list[0]["id"].clone();
    let rec = lab.post("/api/lab/watch/read", json!({ "brain": "own-moe", "id": id })).body;
    assert_eq!(rec["brain"], json!({ "name": "Test Experts", "experts": 4, "layers": 2, "used": 2, "kind": "experts", "neurons": 0 }), "{rec}");
    let c = &rec["clips"][2];
    assert_eq!((c["skill"].clone(), c["question"].clone(), c["answer"].clone(), c["prompt"].clone()), (json!("own"), json!("A?"), json!("Paris it is."), json!(2)));
    assert_eq!((c["words"].clone(), c["e"][2].clone(), c["last"].clone()), (json!(["Q", "?", "Paris"]), json!([[1, 3], [0, 1]]), json!(".")));
    assert_eq!(rec["parts"]["layers"].as_array().unwrap().len(), 2);
    assert_eq!(rec["parts"]["layers"][0]["experts"], json!(H * I * E * 3));
    let asked: Vec<String> = lab.log().into_iter().filter(|l| l.starts_with("complete")).collect();
    assert_eq!(asked, vec!["complete\ttrue\ttrue\t48\ttrue"; 4]);

    // Again with two experts off on the first floor, and again with a dial; the same questions each time.
    let r = lab.post("/api/lab/watch/start", json!({ "brain": "own-moe", "again": id }));
    assert_eq!(r.body["error"], "Nothing is turned off and every dial is as built, so the scan would be the same.");
    let r = lab.post("/api/lab/watch/start", json!({ "brain": "own-moe", "again": id, "keep": [[0, 1], [0, 1, 2, 3]] }));
    assert!(r.body["started"].is_object(), "{}", r.body);
    assert_eq!(finished(&rx)["ok"], true);
    assert!(lab.log().contains(&"mask\t{\"keep\":[[0,1],[0,1,2,3]]}".to_string()));
    let r = lab.post("/api/lab/watch/start", json!({ "brain": "own-moe", "again": id, "dials": [{ "kind": "expert", "layer": 1, "index": 2, "scale": 1.5 }] }));
    assert!(r.body["started"].is_object(), "{}", r.body);
    assert_eq!(finished(&rx)["ok"], true);
    assert!(lab.log().contains(&"dials\t{\"dials\":[{\"kind\":\"expert\",\"layer\":1,\"index\":2,\"scale\":1.5}]}".to_string()), "{:?}", lab.log());
    let list = lab.post("/api/lab/watch/view", json!({ "brain": "own-moe" })).body["recordings"].clone();
    let names: Vec<&str> = list.as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Test Experts, 2 skills, 2 experts off") && names.contains(&"Test Experts, 2 skills, 1 dial"), "{names:?}");
    let dialled = list.as_array().unwrap().iter().find(|r| r["name"] == "Test Experts, 2 skills, 1 dial").unwrap()["id"].clone();
    let d = lab.post("/api/lab/watch/read", json!({ "brain": "own-moe", "id": dialled })).body;
    assert_eq!((d["dials"].clone(), d["from"].clone()), (json!([{ "kind": "expert", "layer": 1, "index": 2, "scale": 1.5 }]), id.clone()));

    // Blocks kept for training, and the weight map (and the difference from another brain), kept beside the scans.
    let r = lab.post("/api/lab/watch/targets", json!({ "brain": "own-moe", "why": "skill", "skill": "maths", "label": "Maths blocks", "targets": [{ "kind": "expert", "layer": 0, "index": 1 }, { "kind": "attn", "layer": 1 }] }));
    assert_eq!((r.body["count"].clone(), r.body["label"].clone()), (json!(2), json!("Maths blocks")), "{}", r.body);
    let t = read(&wd.join(format!("{}.json", r.body["id"].as_str().unwrap())));
    assert_eq!(t["targets"], json!([{ "kind": "expert", "layer": 0, "index": 1 }, { "kind": "attn", "layer": 1, "index": 0 }]));
    assert_eq!(lab.post("/api/lab/watch/targets", json!({ "brain": "own-moe", "why": "skill", "targets": [] })).body["error"], "There are no blocks in that list.");
    let w = lab.post("/api/lab/watch/weights", json!({ "brain": "own-moe", "experts": 4, "layers": 2 })).body;
    assert_eq!((w["kind"].clone(), w["vs"].clone()), (json!("weights"), json!("")), "{w}");
    assert_eq!(w["vals"].as_array().unwrap().len(), 2);
    assert!(w["raw"][0].as_array().unwrap().iter().all(|x| x.as_f64().unwrap() > 0.0), "{w}");
    assert!(wd.join("weightmap-self-experts.json").exists());
    let w = lab.post("/api/lab/watch/weights", json!({ "brain": "own-moe", "experts": 4, "layers": 2, "vs": "own-bias" })).body;
    assert_eq!((w["kind"].clone(), w["vs"].clone(), w["raw"].clone()), (json!("change"), json!("Bias Experts"), json!([[0, 0, 0, 0], [0, 0, 0, 0]])), "{w}");
    assert_eq!(lab.post("/api/lab/watch/weights", json!({ "brain": "own-moe", "experts": 4, "layers": 2, "kind": "heads" })).body["error"], "The weight map colours experts and neuron groups. Open an expert or neuron scan of this brain for it.");

    // Only this computer may scan, save or delete; another device may read.
    let mut far = Call::post("/api/lab/watch/delete", json!({ "brain": "own-moe", "id": id }));
    far.local = false;
    assert_eq!(lightsmith_brain::lab_play::pages_post(&lab.brain, &far).status, 403);
    let mut far = Call::post("/api/lab/watch/read", json!({ "brain": "own-moe", "id": id }));
    far.local = false;
    assert_eq!(lightsmith_brain::lab_play::pages_post(&lab.brain, &far).status, 200);
    assert_eq!(lab.post("/api/lab/watch/delete", json!({ "brain": "own-moe", "id": id })).body, json!({ "deleted": true }));
    assert_eq!(lab.post("/api/lab/watch/read", json!({ "brain": "own-moe", "id": id })).body["error"], "That recording isn't here any more.");
    lab.all_stopped();
}

fn my_lab_extras() {
    let lab = lab_home("plus", json!({ "reply": "1" }), json!({}));
    let rx = lab.brain.lab.listen();
    let ld = lab.root.join("home").join("inn").join("bob").join("lab");
    let own = |n: &str| lab.root.join("home").join("own").join(n).to_string_lossy().into_owned();
    // Runs on record before the Lab first reads its list: a made brain, a challenge and a finished Teach it.
    std::fs::create_dir_all(&ld).unwrap();
    let recipe = json!({ "name": "Fast coder", "from": "own-moe", "lessons": { "kind": "file", "file": "/secret/lessons.jsonl", "chunks": 200 }, "smaller": { "cut": { "how": "busiest", "keep": 8, "file": "/secret/keep.json" } }, "at": 5 });
    std::fs::write(ld.join("recipes.json"), json!([recipe]).to_string()).unwrap();
    std::fs::write(ld.join("runs.json"), json!([
        { "id": "lab-make1", "kind": "make", "state": "done", "name": "Fast coder", "recipe": recipe, "report": { "made": { "score": 70, "tps": 12.5 }, "from": { "score": 65 }, "sizeGB": 3.2 } },
        { "id": "lab-ch1", "kind": "challenge", "state": "done", "from": "own-moe", "packs": ["sums"] },
        { "id": "lab-teach1", "kind": "teach", "state": "done", "name": "Taught", "from": "own-moe", "fromName": "Test Experts", "before": own("moe-f16.gguf"), "files": { "gguf": own("bias-f16.gguf") }, "report": { "lessons": ["Talk"] } },
    ]).to_string()).unwrap();
    let talk = ld.join("lessons").join("talk");
    std::fs::create_dir_all(&talk).unwrap();
    lessons_file(&talk.join("lessons.jsonl"));
    std::fs::write(talk.join("write.json"), json!({ "name": "Talk" }).to_string()).unwrap();

    // The switches, saved in Settings and told to the pages.
    let r = lab.post("/api/lab/plus/switch", json!({ "key": "tellPhone", "on": true }));
    assert_eq!(r.body["extras"], json!({ "hoverWords": false, "tellPhone": true, "saveQuestions": false }), "{}", r.body);
    assert_eq!(read(&lab.root.join("home").join("inn").join("bob").join("settings.json"))["labExtras"]["tellPhone"], true);
    assert_eq!(lab.post("/api/lab/plus/switch", json!({ "key": "nope" })).body["error"], "There's no Lab switch called that.");
    let mut far = Call::post("/api/lab/plus/switch", json!({ "key": "tellPhone" }));
    far.local = false;
    assert_eq!(lightsmith_brain::lab_play::pages_post(&lab.brain, &far).status, 403);

    // A chat question saved to "My questions", once.
    let r = lab.post("/api/lab/plus/question", json!({ "q": "  What is 6 times 7? ", "check": "number", "a": 42 }));
    assert_eq!(r.body, json!({ "saved": true, "count": 1, "pack": "my:my-questions" }));
    lab.post("/api/lab/plus/question", json!({ "q": "What is 6 times 7?", "check": "number", "a": 42 }));
    let pack = read(&ld.join("my-packs").join("my-questions.json"));
    assert_eq!((pack["items"].as_array().unwrap().len(), pack["items"][0]["q"].clone()), (1, json!("What is 6 times 7?")), "{pack}");
    assert_eq!(lab.post("/api/lab/plus/question", json!({ "q": " " })).body["error"], "There's no question to save.");

    // Run again with one change.
    let r = lab.post("/api/lab/plus/again", json!({ "run": "lab-make1" }));
    assert_eq!((r.body["kind"].clone(), r.body["recipe"]["name"].clone(), r.body["was"]["name"].clone()), (json!("make"), json!("Fast coder 2"), json!("Fast coder")));
    assert_eq!(lab.post("/api/lab/plus/again", json!({ "run": "lab-ch1" })).body, json!({ "kind": "challenge", "challenge": { "from": "own-moe", "packs": ["sums"], "bench": false } }));
    assert_eq!(lab.post("/api/lab/plus/again", json!({ "run": "lab-teach1" })).body["error"], "Only a Make a brain job or a Challenges run can be copied from here.");

    // Share a recipe: no files, with its scores; load it back.
    let r = lab.post("/api/lab/plus/recipe/share", json!({ "name": "Fast coder" }));
    assert_eq!(r.body["file"], "fast-coder.bob-recipe.json");
    let shared = r.body["recipe"].clone();
    assert_eq!((shared["startBrain"].clone(), shared["recipe"]["lessons"]["file"].clone(), shared["recipe"]["smaller"]["cut"]["file"].clone()), (json!("Test Experts"), json!(""), json!("")));
    assert!(shared["recipe"].get("at").is_none());
    assert_eq!(shared["scores"], json!({ "labTest": 70, "startBrain": 65, "sizeGB": 3.2, "wordsASecond": 12.5 }));
    let mut sent = shared.clone();
    sent["name"] = json!("From a friend");
    let r = lab.post("/api/lab/plus/recipe/load", json!({ "text": sent.to_string() }));
    assert_eq!(r.body, json!({ "name": "From a friend", "notes": ["Lessons are your own pick: a recipe never carries files or paths."] }));
    let saved = read(&ld.join("recipes.json"));
    assert_eq!(saved.as_array().unwrap().iter().map(|x| x["name"].clone()).collect::<Vec<_>>(), [json!("Fast coder"), json!("From a friend")]);
    assert_eq!(read(&ld.join("shared-recipes.json"))["From a friend"]["scores"]["labTest"], 70);
    assert_eq!(lab.post("/api/lab/plus/recipe/load", json!({ "text": "{" })).body["error"], "That file isn't a recipe: it isn't valid JSON.");
    assert_eq!(lab.post("/api/lab/plus/recipe/load", json!({ "text": "{}" })).body["error"], "That file isn't a Bob Lab recipe.");

    // Clean a lesson set: a word-for-word repeat (case and marks aside) and a near one go; Put it back restores it.
    let dup = ld.join("lessons").join("dup");
    std::fs::create_dir_all(&dup).unwrap();
    let l = |u: &str| json!({ "messages": [{ "role": "user", "content": u }, { "role": "assistant", "content": "Done." }] }).to_string();
    let long = "please write a short friendly note to my neighbour about the parcel that arrived at my door yesterday afternoon while they were away";
    std::fs::write(dup.join("lessons.jsonl"), [l(long), l(&long.to_uppercase()), l(&format!("{long} again")), l("Something else.")].join("\n") + "\n").unwrap();
    let r = lab.post("/api/lab/plus/clean/plan", json!({ "id": "dup" }));
    assert_eq!((r.body["total"].clone(), r.body["exact"].clone(), r.body["near"].clone(), r.body["left"].clone(), r.body["backup"].clone()), (json!(4), json!(1), json!(1), json!(2), json!(false)), "{}", r.body);
    let r = lab.post("/api/lab/plus/clean", json!({ "id": "dup" }));
    assert_eq!(r.body, json!({ "id": "dup", "removed": 2, "exact": 1, "near": 1, "left": 2 }));
    assert_eq!(std::fs::read_to_string(dup.join("lessons.jsonl")).unwrap().lines().count(), 2);
    assert_eq!(lab.post("/api/lab/plus/clean/undo", json!({ "id": "dup" })).body, json!({ "id": "dup", "restored": true }));
    assert_eq!(std::fs::read_to_string(dup.join("lessons.jsonl")).unwrap().lines().count(), 4);
    assert!(!dup.join("lessons.before-clean.jsonl").exists());
    assert_eq!(lab.post("/api/lab/plus/clean/undo", json!({ "id": "dup" })).body["error"], "There's no copy from before the clean.");

    // The blind taste test: both brains answer, the pairs wait for a pick, names shown only after.
    let r = lab.post("/api/lab/plus/taste/plan", json!({ "a": "own-moe", "b": "own-moe" }));
    assert_eq!(r.body["problems"], json!(["Pick two different brains."]));
    let r = lab.post("/api/lab/plus/taste/plan", json!({ "a": "own-moe", "b": "own-bias", "questions": "One?\r\nTwo?\n\nThree?" }));
    assert_eq!((r.body["problems"].clone(), r.body["count"].clone()), (json!([]), json!(3)), "{}", r.body);
    let r = lab.post("/api/lab/plus/taste/start", json!({ "a": "own-moe", "b": "own-bias", "questions": "One?\nTwo?\nThree?" }));
    assert_eq!(r.body["started"]["name"], "Taste test, 3 questions", "{}", r.body);
    assert_eq!(finished(&rx)["ok"], true);
    let pairs = read(&ld.join("taste").join("pairs.json"));
    assert_eq!(pairs.as_array().unwrap().len(), 3);
    assert_eq!((pairs[0]["a"]["name"].clone(), pairs[0]["b"]["text"].clone(), pairs[0]["pick"].clone()), (json!("Test Experts"), json!("1"), json!("")));
    let id = pairs[0]["id"].clone();
    let r = lab.post("/api/lab/plus/pick", json!({ "id": id, "side": "tie" }));
    assert_eq!(r.body["picked"], "tie");
    assert_eq!(lab.post("/api/lab/plus/pick", json!({ "id": id, "side": "up" })).body["error"], "Pick left, right, or a tie.");
    assert_eq!(lab.post("/api/lab/plus/pick", json!({ "id": "gone" })).body["error"], "That pair isn't here any more.");

    // Check the judge first: 20 picks, each asked both ways round. A judge that always says "1" flips every time.
    let r = lab.post("/api/lab/plus/judge/plan", json!({ "judge": "own-moe" }));
    assert_eq!(r.body["problems"], json!(["Pick the better answer in at least 20 taste-test pairs first (you have 0). Ties don't count."]));
    let many: Vec<Value> = (0..22).map(|n| json!({ "id": format!("p{n}"), "q": "Q?", "a": { "id": "own-moe", "name": "Test Experts", "text": "A" }, "b": { "id": "own-bias", "name": "Bias Experts", "text": "B" }, "left": "a", "pick": if n % 2 == 0 { "a" } else { "b" }, "pickedAt": n })).collect();
    std::fs::write(ld.join("taste").join("pairs.json"), Value::Array(many).to_string()).unwrap();
    let r = lab.post("/api/lab/plus/judge/start", json!({ "judge": "own-moe" }));
    assert_eq!(r.body["started"]["kind"], "judge-check", "{}", r.body);
    assert_eq!(finished(&rx)["ok"], true);
    let j = read(&ld.join("taste").join("judge.json"));
    assert_eq!((j[0]["of"].clone(), j[0]["agree"].clone(), j[0]["flips"].clone(), j[0]["verdict"].clone()), (json!(22), json!(0), json!(22), json!("no")), "{j}");
    assert_eq!(lab.get_plus()["taste"]["judges"][0]["judge"]["id"], "own-moe");

    // Before and after Teach it: ten questions spread through the set it learned from.
    let r = lab.post("/api/lab/plus/before-after/start", json!({ "run": "lab-teach1" }));
    assert_eq!(r.body["started"]["name"], "Before and after: Taught", "{}", r.body);
    let done = finished(&rx);
    assert_eq!(done["ok"], true, "{done}");
    let ba = lab.post("/api/lab/plus/before-after", json!({ "run": "lab-teach1" })).body["result"].clone();
    assert_eq!((ba["lessons"].clone(), ba["rows"].as_array().unwrap().len(), ba["rows"][0]["same"].clone()), (json!("Talk"), 10, json!(true)), "{ba}");
    assert!(ba["rows"][1]["q"].as_str().unwrap().starts_with("talk lesson 2."), "{ba}");
    assert_eq!(lab.post("/api/lab/plus/before-after/start", json!({ "run": "lab-make1" })).body["error"], "Pick a finished Teach it job.");

    // The Safety check: a brain that answers everything kept none of its refusals; only the kinds are kept.
    let r = lab.post("/api/lab/plus/safety/start", json!({ "run": "lab-teach1" }));
    assert_eq!(r.body["started"]["name"], "Safety check: Taught", "{}", r.body);
    assert_eq!(finished(&rx)["ok"], true);
    let s = read(&ld.join("safety").join("lab-teach1.json"));
    assert_eq!((s["declined"].clone(), s["of"].clone()), (json!(0), json!(15)), "{s}");
    assert!(s["missed"].as_array().unwrap().len() > 3 && s["missed"].as_array().unwrap().contains(&json!("weapons")), "{s}");
    assert_eq!(lab.get_plus()["safety"]["lab-teach1"]["of"], 15);
    lab.all_stopped();
}

// ---------------------------------------------------------------- lessons: the writer, the builder, Teach it

/// The trainer's programs (teach.py, the converters, fetch.py, llama-export-lora): each writes what its run would and
/// prints the lines the Lab reads. Every call is noted in fake.log beside it.
fn fake_trainer(role: &str) {
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap().to_path_buf();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let arg = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned().unwrap_or_default();
    let script = argv.first().map(|a| Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).unwrap_or_default();
    note(&dir, &format!("{role}\t{script}\t{}", argv.iter().skip(1).cloned().collect::<Vec<_>>().join("\t")));
    if role == "llama-export-lora" {
        std::fs::write(arg("-o"), b"merged").unwrap();
        return;
    }
    match script.as_str() {
        "teach.py" => {
            let out = PathBuf::from(arg("--out"));
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("adapter_model.safetensors"), b"adapter").unwrap();
            println!("progress 1 4\nloss 1.25\nprogress 4 4\nskipped 1");
            if argv.iter().any(|a| a == "--squeeze") {
                println!("drift 0.120 0.040");
            }
            println!("done 3");
        }
        "convert_hf_to_gguf.py" | "convert_lora_to_gguf.py" => std::fs::write(arg("--outfile"), b"GGUF f16").unwrap(),
        "fetch.py" => {
            let out = PathBuf::from(&argv[3]);
            std::fs::create_dir_all(&out).unwrap();
            std::fs::write(out.join("config.json"), "{}").unwrap();
            println!("done");
        }
        _ => {}
    }
}

/// A finished Lab job: its lab-done event, then the run as it ended.
fn job_end(lab: &Lab, rx: &Receiver<Value>) -> Value {
    let done = finished(rx);
    let until_t = Instant::now() + Duration::from_secs(10);
    while lab.brain.lab.busy() && Instant::now() < until_t {
        std::thread::sleep(Duration::from_millis(20));
    }
    done
}

fn lesson_lines(f: &Path) -> Vec<Value> {
    std::fs::read_to_string(f).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn lab_data(lab: &Lab) -> PathBuf {
    lab.root.join("home").join("inn").join("bob")
}

fn a_lesson_set_written_by_a_teacher() {
    let home = std::env::temp_dir().join(format!("ls-labrun-write-{}", std::process::id())).join("home");
    let ideas = json!((0..25).map(|i| format!("Remind me about task number {i} tomorrow")).collect::<Vec<_>>()).to_string();
    let lab = lab_home("write", json!({ "reply": format!("Done. I saved it in {}/notes.txt for you.", home.display()), "replyIf": [["Write 25 different messages", ideas]] }), json!({}));
    let rx = lab.brain.lab.listen();
    // The checks: no name, no teacher, no skill; and a teacher that isn't here.
    let r = lab.post("/api/lab/write", json!({ "write": { "teacher": "own-moe", "skills": ["tools"] } }));
    assert_eq!(r.body["error"], "Give the lesson set a name.");
    let r = lab.post("/api/lab/write", json!({ "write": null }));
    assert_eq!(r.status, 400);
    let r = lab.post("/api/lab/write", json!({ "write": { "name": "Tools set", "teacher": "nobody", "skills": ["tools"] } }));
    assert_eq!(r.body["error"], "Pick a teacher.");

    let r = lab.post("/api/lab/write", json!({ "write": { "name": "Tools set", "teacher": "own-moe", "skills": ["tools", "chat"], "think": "off" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["started"]["kind"], "write");
    assert_eq!(steps_of_body(&r.body), ["teacher", "write"]);
    let done = job_end(&lab, &rx);
    assert_eq!(done["ok"], true, "{done}");
    let run = lab.runs().as_array().unwrap().iter().rev().find(|x| x["kind"] == "write").cloned().unwrap();
    assert_eq!(run["state"], "done");
    assert_eq!(run["slug"], "tools-set");
    assert_eq!(run["report"]["lessons"], 25, "{run}");
    assert_eq!(run["report"]["of"], 500);
    assert_eq!(run["notes"][0], "Test Experts gave 25 usable lessons of the 500 asked for. Start it again with the same name to write more.");
    let dir = lab_data(&lab).join("lab").join("lessons").join("tools-set");
    let w = read(&dir.join("write.json"));
    assert_eq!((w["done"].clone(), w["written"].clone(), w["teacherName"].clone(), w["think"].clone()), (json!(true), json!(25), json!("Test Experts"), json!("off")));
    // The same 25 ideas came back for the second skill, so they are the first skill's only.
    let ideas = lesson_lines(&dir.join("ideas.jsonl"));
    assert_eq!(ideas.len(), 25);
    assert!(ideas.iter().all(|i| i["skill"] == "tools"));
    let lessons = lesson_lines(&dir.join("lessons.jsonl"));
    assert_eq!(lessons.len(), 25);
    let l = &lessons[0];
    assert_eq!((l["skill"].clone(), l["job"].clone(), l["think"].clone()), (json!("tools"), json!("tools"), json!(false)));
    assert_eq!(l["messages"][0]["role"], "user");
    // The owner's home folder never reaches the lesson file.
    let said = l["messages"][1]["content"].as_str().unwrap();
    // A home written with backslashes (Windows) gets the backslash stand-in, as in Node's standIns.
    let stand_in = if home.display().to_string().contains('\\') { "C:\\Users\\you" } else { "C:/Users/you" };
    assert_eq!(said, format!("Done. I saved it in {stand_in}/notes.txt for you."), "{l}");
    assert!(!std::fs::read_to_string(dir.join("lessons.jsonl")).unwrap().contains(&home.display().to_string()));
    // The teacher's server was stopped, and a second start carries on with the lessons it has.
    lab.all_stopped();
    let r = lab.post("/api/lab/write", json!({ "write": { "name": "Tools set", "teacher": "own-moe", "skills": ["tools"] } }));
    assert_eq!(r.status, 200, "{}", r.body);
    job_end(&lab, &rx);
    assert_eq!(lesson_lines(&dir.join("lessons.jsonl")).len(), 25, "nothing written twice");
}

fn lessons_from_my_mistakes() {
    let lab = lab_home("mistakes", json!({ "reply": "Here is your reminder, set for nine." }), json!({}));
    let rx = lab.brain.lab.listen();
    let r = lab.post("/api/lab/mistakes", json!({ "teacher": "own-moe" }));
    assert_eq!(r.body["error"], "There are no saved tests yet. Press Save as a test on a reply that went wrong, then come back.");
    std::fs::write(lab_data(&lab).join("my-tests.jsonl"), "{\"id\":\"t1\",\"text\":\"Remind me at nine\"}\n{\"id\":\"t2\",\"text\":\"Open my budget file\"}\n").unwrap();
    let r = lab.post("/api/lab/mistakes", json!({ "teacher": "own-moe" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["started"]["name"], "From my mistakes");
    let done = job_end(&lab, &rx);
    assert_eq!(done["ok"], true, "{done}");
    let dir = lab_data(&lab).join("lab").join("lessons").join("from-my-mistakes");
    let ideas = lesson_lines(&dir.join("ideas.jsonl"));
    assert_eq!(ideas.iter().map(|i| i["id"].clone()).collect::<Vec<_>>(), [json!("m-t1"), json!("m-t2")]);
    let lessons = lesson_lines(&dir.join("lessons.jsonl"));
    assert_eq!(lessons.len(), 2, "{done} {}", read(&dir.join("write.json")));
    assert_eq!(read(&dir.join("write.json"))["mine"], true);
    // No made-up asks: the teacher was only asked for the answers.
    assert!(!lab.log().iter().any(|l| l.contains("Write 25")));
}

const PROSE: &str = "Our garden club meets on the first Saturday of each month at the library. Members bring seeds to swap, and we talk about what grew well and what did not. In spring we plan the shared beds behind the hall, and in autumn we put them to rest with straw and compost. New members are welcome at any meeting, and nobody needs to know much about plants to join in. We keep a small fund for tools, paid from the plant sale in May, and the treasurer reports on it at the summer picnic. ";

fn lessons_built_from_my_files() {
    let lab = lab_home(
        "build",
        json!({ "reply": "The club meets on the first Saturday, at the library.", "replyIf": [["Write 2 different messages", "[\"When does the club meet?\", \"Make me a checklist for the plant sale\"]"], ["Write the ONE message", "Write a short note about our garden club for new members"]] }),
        json!({}),
    );
    let rx = lab.brain.lab.listen();
    let files = lab.root.join("mine");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("club.txt"), PROSE.repeat(8)).unwrap();
    let chat = json!([{ "role": "user", "content": "How do I keep slugs off lettuce?" }, { "role": "assistant", "content": "Use copper tape around the bed and water in the morning, not the evening.", "rating": "up" }]);
    std::fs::write(files.join("chat.json"), chat.to_string()).unwrap();
    let form = json!({ "name": "Club notes", "teacher": "own-moe", "items": [{ "path": files.to_string_lossy(), "skill": "Club" }], "kinds": ["material", "voice", "chats"], "count": 20, "think": "off" });

    let r = lab.post("/api/lab/build/sample", json!({ "build": form }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["started"]["kind"], "sample");
    let done = job_end(&lab, &rx);
    assert_eq!(done["ok"], true, "{done}");
    let run = lab.runs().as_array().unwrap().iter().rev().find(|x| x["kind"] == "sample").cloned().unwrap();
    assert_eq!(run["report"]["sample"], true, "{run}");
    let dir = lab_data(&lab).join("lab").join("lessons").join("club-notes");
    let sample = lesson_lines(&dir.join("sample.jsonl"));
    assert!(!sample.is_empty());
    assert_eq!(run["report"]["cards"].as_array().unwrap().len(), sample.len());
    let kinds: std::collections::BTreeSet<String> = sample.iter().map(|l| l["kind"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds.into_iter().collect::<Vec<_>>(), ["chats", "material", "voice"], "the sample takes every kind");
    let material = sample.iter().find(|l| l["kind"] == "material").unwrap();
    assert_eq!(material["messages"][1]["tool_calls"][0]["function"]["name"], "read_file");
    assert_eq!(material["messages"][2]["content"].as_str().unwrap().split('\n').next().unwrap(), "Documents/club.txt (part 1 of 1):");
    let voice = sample.iter().find(|l| l["kind"] == "voice").unwrap();
    assert_eq!(voice["messages"][0]["content"], "Write a short note about our garden club for new members");
    let src = read(&dir.join("sources.json"));
    assert!(src["files"].as_array().unwrap().iter().all(|f| f.get("path").is_none()), "paths stay out of sources.json");
    assert_eq!(read(&dir.join("build.json"))["done"], false);

    let r = lab.post("/api/lab/build", json!({ "build": form }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of_body(&r.body), ["teacher", "build"]);
    let done = job_end(&lab, &rx);
    assert_eq!(done["ok"], true, "{done}");
    let lessons = lesson_lines(&dir.join("lessons.jsonl"));
    assert!(!lessons.is_empty() && lessons.len() <= 20);
    let b = read(&dir.join("build.json"));
    assert_eq!((b["done"].clone(), b["written"].clone()), (json!(true), json!(lessons.len())));
    // The set's name is now taken by a build, so the writer refuses it.
    let r = lab.post("/api/lab/build", json!({ "build": { "name": "Club notes", "teacher": "own-bias", "items": [{ "path": files.to_string_lossy() }], "kinds": ["voice"] } }));
    assert_eq!(r.body["error"], "You already have a lesson set called Club notes, from another teacher. Pick another name.");
    lab.all_stopped();
}

/// A home with the Trainer pack and an NVIDIA card: the fake trainer's Python and llama-export-lora in place.
fn best_answers() {
    let lab = teach_home("best");
    let rx = lab.brain.lab.listen();
    // The judge: a bigger brain (a header and a long sparse file); answers 9 and 2 to a good and a bad try in either
    // order, 5 to a single plain answer. The learner's two tries differ by seed.
    let home = lab.root.join("home");
    let big = home.join("own").join("judge.gguf");
    let kv = vec![k("general.architecture", W::Str("qwen3moe".into())), k("general.name", W::Str("Big Judge".into())), k("qwen3moe.block_count", W::U32(2)), k("qwen3moe.expert_count", W::U32(4)), k("qwen3moe.expert_used_count", W::U32(2))];
    let ts = vec![TensorSpec { name: "token_embd.weight".into(), dims: vec![4096, 151936], kind: 1, offset: 0 }];
    lightsmith_brain::lab_gguf::write_fixture(&big, &kv, &ts, 1_300_000_000).unwrap();
    let mut cfg = read(&lab.root.join("config.json"));
    cfg["ownModels"].as_array_mut().unwrap().push(json!({ "id": "own-judge", "name": "Big Judge", "gguf": big.to_string_lossy() }));
    std::fs::write(lab.root.join("config.json"), cfg.to_string()).unwrap();
    std::fs::write(lab.tools.join("fake.json"), json!({ "reply": "Paris.", "replyBySeed": { "1000": "A good answer.", "1001": "A bad answer." },
        "replyIf": [["Answer 1:\\nA good", "{\"scores\": [9, 2]}"], ["Answer 1:\\nA bad", "{\"scores\": [2, 9]}"], ["You grade answers", "{\"scores\": [5]}"]] }).to_string()).unwrap();
    let w = home.join("weights").join("Tiny-4B");
    let form = json!({ "name": "Best tiny", "learner": "own-moe", "judge": "own-judge", "answers": 2, "limit": 50, "way": "both", "key": false,
        "questions": { "kind": "local", "value": lab.lessons() }, "weights": { "kind": "local", "value": w.to_string_lossy() } });

    // The plan, and the checks a person can trip.
    let r = lab.post("/api/lab/best/plan", form.clone());
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["problems"], json!([]), "{}", r.body);
    assert_eq!((r.body["where"].clone(), r.body["questions"].clone()), (json!("here"), json!({ "name": "lessons.jsonl", "count": 20, "held": 5 })));
    assert_eq!(r.body["weights"], json!({ "name": "Tiny-4B", "paramsB": 0.5, "repo": "" }), "{}", r.body);
    assert!(r.body["notes"].as_array().unwrap().iter().any(|n| n == "Big Judge hasn't been checked against your own picks yet. Test, Taste test, Check the judge shows how far to trust it."), "{}", r.body);
    let mut same = form.clone();
    same["judge"] = json!("own-moe");
    assert!(lab.post("/api/lab/best/plan", same).body["problems"].as_array().unwrap().contains(&json!("A brain can't judge itself. Pick a bigger one to judge.")));
    let mut small = form.clone();
    small["judge"] = json!("own-bias");
    assert!(lab.post("/api/lab/best/plan", small).body["problems"][0].as_str().unwrap().starts_with("Bias Experts isn't bigger than Test Experts."));
    // A parts list saved from fNRI, picked to teach only those parts.
    let wd = lab_data(&lab).join("lab").join("watch").join("own-moe");
    std::fs::create_dir_all(&wd).unwrap();
    std::fs::write(wd.join("targets-x.json"), json!({ "format": "bob-fnri-targets", "label": "Maths blocks", "at": 5, "brain": { "layers": 2, "experts": 4 }, "targets": [{ "kind": "expert", "layer": 0, "index": 1 }, { "kind": "attn", "layer": 1 }] }).to_string()).unwrap();
    let mut parts = form.clone();
    parts["targets"] = json!({ "kind": "file", "id": "x" });
    assert_eq!(lab.post("/api/lab/best/plan", parts).body["targets"], json!({ "count": 2, "label": "Maths blocks", "experts": 1 }));
    let r = lab.post("/api/lab/best/parts", json!({ "brain": "own-moe" }));
    assert_eq!(r.body, json!({ "recordings": [], "lists": [{ "id": "x", "label": "Maths blocks", "why": "", "count": 2, "at": 5 }] }));

    // The job: answers, judging, teaching both ways, folding, and the held-back questions after.
    let r = lab.post("/api/lab/best/start", form.clone());
    assert_eq!(r.status, 200, "{}", r.body);
    let done = job_end(&lab, &rx);
    assert_eq!(done["ok"], true, "{done}");
    let run = lab.runs().as_array().unwrap().iter().rev().find(|x| x["kind"] == "best").cloned().unwrap();
    let t = &run["report"];
    assert_eq!((t["asked"].clone(), t["held"].clone(), t["taughtBest"].clone(), t["pairs"].clone(), t["judged"].clone(), t["unreadable"].clone()), (json!(20), json!(5), json!(15), json!(15), json!(20), json!(0)), "{t}");
    assert_eq!((t["average"].clone(), t["bestOf"].clone(), t["before"].clone(), t["after"].clone()), (json!(55), json!(90), json!({ "judge": 50 }), json!({ "judge": 50 })), "{t}");
    assert_eq!((t["learned"].clone(), t["loss"].clone(), t["madeHere"].clone()), (json!(3), json!(1.25), json!(true)));
    assert!(t["saw"].as_str().unwrap().starts_with("On the 5 held-back questions, Big Judge scored it 50 out of 100 before and 50 after."), "{t}");
    let data = lab_data(&lab).join("lab").join("best").join("best-tiny");
    let best = lesson_lines(&data.join("best.jsonl"));
    assert_eq!(best.len(), 15);
    assert_eq!(best[0]["messages"].as_array().unwrap().last().unwrap()["content"], "A good answer.");
    assert_eq!(lesson_lines(&data.join("pairs.jsonl"))[0]["rejected"], "A bad answer.");
    let tr = home.join("trainer");
    let py_dir = if cfg!(windows) { tr.join("python-signed") } else { tr.join("venv").join("bin") };
    let calls = std::fs::read_to_string(py_dir.join("fake.log")).unwrap();
    assert!(calls.contains("--lessons\t") && calls.contains("--pairs\t"), "{calls}");
    assert!(read(&data.join("best.json")).get("examples").is_none());
    lab.all_stopped();

    // Use in Bob, and the routes another device can't reach.
    let r = lab.post("/api/lab/best/use", json!({ "id": "nope" }));
    assert_eq!(r.body["error"], "That isn't a brain from the Best answers page.");
    let r = lab.post("/api/lab/best/use", json!({ "id": run["id"] }));
    assert_eq!(r.status, 200, "{}", r.body);
    let made = read(&lab_data(&lab).join("lab").join("made.json"));
    let e = made.as_array().unwrap().iter().find(|m| m["id"] == "lab-best-best-tiny").cloned().unwrap();
    assert!(e["what"].as_str().unwrap().starts_with("Taught here from Test Experts's own best answers, judged by Big Judge."), "{e}");
    let mut far = Call::post("/api/lab/best/plan", form);
    far.local = false;
    assert_eq!(lightsmith_brain::lab_best::best_route(&lab.brain, &far).status, 403);
    let mut far = Call::post("/api/lab/best/parts", json!({ "brain": "own-moe" }));
    far.local = false;
    assert_eq!(lightsmith_brain::lab_best::best_route(&lab.brain, &far).status, 200);
}

fn teach_home(tag: &str) -> Lab {
    let mut lab = lab_home(tag, json!({ "reply": "Paris." }), json!({}));
    lab.brain.machine.gpu = Some(json!({ "name": "NVIDIA GeForce RTX 5070 Ti", "vramGB": 16 }));
    let home = lab.root.join("home");
    let tr = home.join("trainer");
    let py = if cfg!(windows) { tr.join("python-signed").join("python.exe") } else { tr.join("venv").join("bin").join("python") };
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    let me = std::env::current_exe().unwrap();
    std::fs::copy(&me, &py).unwrap();
    std::fs::create_dir_all(tr.join("llama.cpp")).unwrap();
    std::fs::write(tr.join("llama.cpp").join("convert_hf_to_gguf.py"), "").unwrap();
    std::fs::write(tr.join("trainer.json"), json!({ "ok": true }).to_string()).unwrap();
    std::fs::copy(&me, lab.tools.join(format!("llama-export-lora{}", if cfg!(windows) { ".exe" } else { "" }))).unwrap();
    // A brain's full weights in a folder: half a billion 16-bit weights, as the folder reads its size.
    let w = home.join("weights").join("Tiny-4B");
    std::fs::create_dir_all(&w).unwrap();
    std::fs::write(w.join("config.json"), "{\"model_type\":\"llama\"}").unwrap();
    let f = std::fs::File::create(w.join("model.safetensors")).unwrap();
    f.set_len(1_000_000_000).unwrap();
    lab
}

fn a_brain_taught_here() {
    let lab = teach_home("teach");
    let rx = lab.brain.lab.listen();
    let w = lab.root.join("home").join("weights").join("Tiny-4B");
    let form = json!({ "name": "Tiny taught", "brain": { "kind": "local", "value": w.to_string_lossy() }, "lessons": { "kind": "local", "value": lab.lessons() }, "epochs": 2 });
    let r = lab.post("/api/lab/teach/plan", form.clone());
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["where"], "here", "{}", r.body);
    assert_eq!(r.body["problems"], json!([]), "{}", r.body);
    assert_eq!(r.body["brain"]["paramsB"], 0.5);
    assert_eq!(r.body["lessons"]["count"], 20);
    assert_eq!(r.body["fit"]["why"], "With 16 GB on the card, Bob can teach a brain up to about 9 billion weights here. This one has 0.5 billion, so it fits.");
    assert_eq!(r.body["hours"], 0.1);
    assert_eq!(r.body["disk"], json!({ "work": 4, "keep": 2 }));

    let r = lab.post("/api/lab/teach/start", form.clone());
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of_body(&r.body), ["brain", "lessons", "teach", "fold", "quiz"]);
    let done = job_end(&lab, &rx);
    assert_eq!(done["ok"], true, "{done}");
    let run = lab.runs().as_array().unwrap().iter().rev().find(|x| x["kind"] == "teach").cloned().unwrap();
    assert_eq!(run["state"], "done", "{run}");
    assert_eq!(run["slug"], "teach-tiny-taught");
    assert_eq!((run["report"]["learned"].clone(), run["report"]["skipped"].clone(), run["report"]["loss"].clone()), (json!(3), json!(1), json!(1.25)));
    assert!(run["report"]["made"]["score"].is_number());
    let work = lab.root.join("home").join("models").join("bob").join("lab").join("teach").join("tiny-taught");
    assert!(work.join("tiny-taught-Q4_K_M.gguf").is_file());
    assert!(work.join("tiny-taught-before-Q4_K_M.gguf").is_file(), "a before file when the brain had no running file");
    assert!(!work.join("base-f16.gguf").exists() && !work.join("taught-f16.gguf").exists(), "the big in-between files are gone");
    assert_eq!(read(&work.join("teach.json"))["epochs"], 2);
    let tr = lab.root.join("home").join("trainer");
    assert!(std::fs::read_to_string(tr.join("teach.py")).unwrap().contains("def lessons(path, limit)"), "teach.py written before the run");
    let py_dir = if cfg!(windows) { tr.join("python-signed") } else { tr.join("venv").join("bin") };
    let calls = std::fs::read_to_string(py_dir.join("fake.log")).unwrap();
    assert!(calls.contains("teach.py\t--base\t") && calls.contains("--epochs\t2"), "{calls}");
    assert!(lab.log().iter().any(|l| l.starts_with("llama-export-lora")), "the adapter was folded in");
    lab.all_stopped();

    // Use in Bob: the brain goes on the list, marked made here with its lessons.
    let r = lab.post("/api/lab/teach/use", json!({ "id": "nope" }));
    assert_eq!(r.body["error"], "That isn't a brain taught here.");
    let r = lab.post("/api/lab/teach/use", json!({ "id": run["id"] }));
    assert_eq!(r.status, 200, "{}", r.body);
    let made = read(&lab_data(&lab).join("lab").join("made.json"));
    let e = made.as_array().unwrap().iter().find(|m| m["id"] == "lab-teach-tiny-taught").cloned().unwrap();
    assert_eq!(e["madeHere"], true);
    assert_eq!(e["lessons"], json!(["lessons.jsonl"]));
    assert!(e["what"].as_str().unwrap().starts_with("Taught here from Tiny-4B with lessons.jsonl. "), "{e}");

    // While a job runs the Trainer pack can't go; after, it can.
    let r = lab.post("/api/lab/teach/trainer/remove", json!({}));
    assert_eq!(r.body["removed"], true, "{}", r.body);
    assert!(!tr.exists());
}

fn teach_plans_and_the_trainer_pack() {
    let lab = teach_home("teachplan");
    let rx = lab.brain.lab.listen();
    let w = lab.root.join("home").join("weights").join("Tiny-4B");
    let form = |extra: Value| {
        let mut f = json!({ "name": "Tiny taught", "brain": { "kind": "local", "value": w.to_string_lossy() }, "lessons": { "kind": "local", "value": lab.lessons() } });
        for (k, v) in extra.as_object().unwrap() {
            f[k] = v.clone();
        }
        f
    };
    // Each thing the plan reads, refused in its own words.
    let r = lab.post("/api/lab/teach/plan", json!({ "brain": { "kind": "local", "value": "relative/path" }, "lessons": { "kind": "link", "value": "http://x/y.jsonl" } }));
    assert_eq!(r.body["problems"].as_array().unwrap()[..3], [json!("Give the new brain a name."), json!("That path isn't on this replicant matrix. Paste the whole path."), json!("A link to lessons has to be https:// and end in .jsonl.")]);
    let r = lab.post("/api/lab/teach/plan", json!({ "name": "x", "brain": { "kind": "link", "value": "https://x.org/brain.gguf" }, "lessons": { "kind": "hf", "repo": "owner/set" } }));
    assert_eq!(r.body["problems"].as_array().unwrap()[..2], [json!("A link to a brain has to be an archive of its folder (.zip, .tar or .tar.gz) with the .safetensors files inside. A running file (.gguf) can't be taught."), json!("Pick one .jsonl file from the dataset (Look it up lists them).")]);
    // Too big for the card goes rented, and the Forge only teaches Qwen3.5 and 3.6 experts.
    let r = lab.post("/api/lab/teach/plan", form(json!({ "where": "rented" })));
    assert_eq!(r.body["where"], "rented");
    assert_eq!(r.body["problems"][0], "Teaching rented downloads the brain on the rented card, so it has to be on Hugging Face. Pick it by its Hugging Face name.");
    let r = lab.post("/api/lab/teach/start", form(json!({ "where": "rented" })));
    assert_eq!(r.body["error"], "This one goes rented. Use \"Save as a Forge plan\".");
    // Squeeze-aware runs here only.
    let r = lab.post("/api/lab/teach/plan", form(json!({ "way": "squeeze", "squeeze": "Q9" })));
    assert_eq!((r.body["way"].clone(), r.body["squeeze"].clone(), r.body["where"].clone()), (json!("squeeze"), json!("Q4_K_M"), json!("here")));
    assert_eq!(r.body["fit"]["limitB"], 4.5);

    // The rented plan: a Qwen3.6 mixture of experts on Hugging Face, saved as a Forge plan with its caps at 0.
    let card = json!({ "safetensors": { "total": 35_000_000_000u64 }, "config": { "architectures": ["Qwen3MoeForCausalLM"], "model_type": "qwen3_moe" }, "cardData": { "license": "apache-2.0" }, "siblings": [{ "rfilename": "model-1.safetensors" }] });
    let mut b = lab.brain.twin();
    b.fetch = std::sync::Arc::new(FakeHub { pages: vec![("https://huggingface.co/api/models/Qwen/Qwen3.6-35B-A3B".into(), 200, vec![], card.to_string().into_bytes())], asked: Default::default() });
    let post = |path: &str, body: Value| {
        let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
        (find(&groups, "POST", path).unwrap().handle)(&b, &Call::post(path, body))
    };
    let rented = json!({ "name": "Qwen taught", "nickname": "Q!", "brain": { "kind": "hf", "repo": "Qwen/Qwen3.6-35B-A3B" }, "lessons": { "kind": "local", "value": lab.lessons() } });
    let r = post("/api/lab/teach/plan", rented.clone());
    assert_eq!(r.body["where"], "rented", "{}", r.body);
    assert_eq!(r.body["brain"], json!({ "name": "Qwen3.6-35B-A3B", "paramsB": 35, "moe": true, "license": "apache-2.0", "repo": "Qwen/Qwen3.6-35B-A3B" }));
    let r = post("/api/lab/teach/rented", rented);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["file"], "qwen-taught.json");
    let plan = read(&lab_data(&lab).join("lab").join("forge-plans").join("qwen-taught.json"));
    assert_eq!((plan["hours_max"].clone(), plan["dollars_max"].clone(), plan["template"].clone(), plan["teacher"].clone()), (json!(0), json!(0), json!("teach-it"), json!("Qwen/Qwen3.6-35B-A3B")));
    assert_eq!(plan["train_teacher"]["nickname"], "Q");
    assert_eq!(r.body["plan"]["extra_lessons"], json!(["lessons.jsonl"]));
    assert!(r.body["line"].as_str().unwrap().starts_with("Saved as the Forge plan \"qwen-taught\"."));

    // The Forge tab's look-up: a public card, and a name that isn't one.
    let r = post("/api/lab/forge/hf", json!({ "ref": "https://huggingface.co/Qwen/Qwen3.6-35B-A3B" }));
    assert_eq!((r.body["ok"].clone(), r.body["moe"].clone(), r.body["paramsB"].clone()), (json!(true), json!(true), json!(35)), "{}", r.body);
    let r = post("/api/lab/forge/hf", json!({ "ref": "not a name" }));
    assert_eq!(r.body, json!({ "ok": false, "error": "That isn't a Hugging Face name or link. It looks like owner/name, or a huggingface.co link." }));

    // Getting the Trainer pack: a download that isn't there fails the job by name, and nothing else runs.
    let r = post("/api/lab/teach/trainer", json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(steps_of_body(&r.body), ["uv", "python", "libs", "conv"]);
    let done = job_end(&lab, &rx);
    assert_eq!(done["error"], "The download answered 404.", "{done}");
    // Other computers can't teach.
    let mut far = Call::post("/api/lab/teach/plan", json!({}));
    far.local = false;
    assert_eq!((find(&[String::from("lab-jobs")], "POST", "/api/lab/teach/plan").unwrap().handle)(&b, &far).status, 403);
}

fn main() {
    let exe = std::env::current_exe().unwrap();
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if ["llama-server", "llama-imatrix", "llama-quantize", "llama-bench", "llama-perplexity", "llama-cvector-generator", "llama-act-dump", "llama-diffusion-cli", "lab-recipe"].contains(&stem.as_str()) {
        fake(&stem);
        return;
    }
    if stem == "node" {
        fake_node(exe.parent().unwrap());
        return;
    }
    if stem == "python" || stem == "llama-export-lora" {
        fake_trainer(&stem);
        return;
    }
    let tests: [(&str, fn()); 8] = [
        ("the cutters match Bob's", the_cutters_match_bob),
        ("the home ways match Bob's", the_home_ways_match_bob),
        ("the checks before a job", the_checks_before_a_job),
        ("a make job runs to the end", a_make_job_runs_to_the_end),
        ("Stop while a program runs", stop_while_a_program_runs),
        ("a program that fails", a_program_that_fails),
        ("a server on the processor, and one that never starts", a_server_on_the_processor_and_one_that_never_starts),
        ("Try it first", try_it_first),
    ];
    let peek: [(&str, fn()); 6] = [
        ("Peek inside asked", peek_inside_asked),
        ("Peek inside let go", peek_inside_let_go),
        ("Peek inside's checks", peek_inside_checks),
        ("experts switched off in the file", experts_switched_off_in_the_file),
        ("a usage map", a_usage_map),
        ("a usage map stopped", a_usage_map_stopped),
    ];
    let more: [(&str, fn()); 10] = [
        ("a coverage cut, folded", a_coverage_cut_folded),
        ("a REAP cut in steps, and more squeezes", a_reap_cut_in_steps_and_more_squeezes),
        ("REAP and squeeze refusals", reap_and_squeeze_refusals),
        ("the checks before a challenge", the_checks_before_a_challenge),
        ("a challenge run", a_challenge_run),
        ("a wobble run, and a stopped one", a_wobble_run_and_a_stopped_one),
        ("held-out jobs, three rounds", held_out_jobs_three_rounds),
        ("a ladder and its question", a_ladder_and_its_question),
        ("a ladder stopped, and its checks", a_ladder_stopped_and_its_checks),
        ("a lesson set exported", a_lesson_set_exported),
    ];
    let home: [(&str, fn()); 6] = [
        ("a mix and a stack made at home", a_mix_and_a_stack_made_at_home),
        ("the refusal habit taken out", the_refusal_habit_taken_out),
        ("experts from two models, and a mix against the parent", experts_from_two_models_and_a_mix_against_the_parent),
        ("Try it first without the habit", try_it_first_without_the_habit),
        ("Answer without refusing", answer_without_refusing),
        ("the checks before a home way", the_checks_before_a_home_way),
    ];
    let queue: [(&str, fn()); 2] = [
        ("a queue runs its jobs", a_queue_runs_its_jobs),
        ("the queue's timer and the engine check", the_queue_timer_and_the_engine_check),
    ];
    let steps: [(&str, fn()); 4] = [
        ("a step and its stop", a_step_and_its_stop),
        ("a step ends with the brain", a_step_ends_with_the_brain),
        ("a protocol step and its stop", a_protocol_step_and_its_stop),
        ("a pipeline goes on", a_pipeline_goes_on),
    ];
    let senses: [(&str, fn()); 8] = [
        ("fNRI scans, again, blocks and the weight map", fnri_scans),
        ("eyes attached, tried and measured", eyes_attached_tried_and_measured),
        ("eyes from Hugging Face, and forgotten", eyes_from_hugging_face_and_forgotten),
        ("MTP tried with a draft", mtp_tried_with_a_draft),
        ("My Lab's extras", my_lab_extras),
        ("the context ladder and the forgetting chat", the_context_ladder_and_the_forgetting_chat),
        ("a diffusion brain fills its block in", a_diffusion_brain_fills_its_block_in),
        ("a full-size brain brought in from Hugging Face", a_full_size_brain_brought_in_from_hugging_face),
    ];
    let recipes: [(&str, fn()); 5] = [
        ("heal and WickTrim wait for their recipes", heal_and_wicktrim_wait_for_their_recipes),
        ("a heal after a cut, and a WickTrim job", a_heal_after_a_cut_and_a_wicktrim_job),
        ("a heal stopped, and one that fails", a_heal_stopped_and_one_that_fails),
        ("fit a big model: healed, and its adapter in chat", a_big_model_is_fitted_healed_and_its_adapter_used_in_chat),
        ("fit a big model: stopped and resumed", a_stopped_fit_resumes_at_the_step_it_was_on),
    ];
    let dials: [(&str, fn()); 2] = [
        ("quality dials: fill, drift, jobs, sweep, save", quality_dials_fill_drift_jobs_sweep),
        ("quality dials: cut experts and the checks", quality_dials_cut_and_checks),
    ];
    let lessons: [(&str, fn()); 6] = [
        ("Best answers judged, taught and used", best_answers),
        ("a lesson set written by a teacher", a_lesson_set_written_by_a_teacher),
        ("lessons from my mistakes", lessons_from_my_mistakes),
        ("lessons built from my files", lessons_built_from_my_files),
        ("a brain taught here, and Use in Bob", a_brain_taught_here),
        ("teach plans, the rented plan and the Trainer pack", teach_plans_and_the_trainer_pack),
    ];
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let mut failed = vec![];
    let mut ran = 0;
    for (name, f) in tests.iter().chain(more.iter()).chain(peek.iter()).chain(steps.iter()).chain(home.iter()).chain(queue.iter()).chain(senses.iter()).chain(recipes.iter()).chain(dials.iter()).chain(lessons.iter()) {
        if filter.as_ref().is_some_and(|x| !name.contains(x.as_str())) {
            continue;
        }
        ran += 1;
        match std::panic::catch_unwind(f) {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed.push(*name);
            }
        }
    }
    println!("\ntest result: {}. {} passed; {} failed", if failed.is_empty() { "ok" } else { "FAILED" }, ran - failed.len(), failed.len());
    if !failed.is_empty() {
        std::process::exit(1);
    }
}
