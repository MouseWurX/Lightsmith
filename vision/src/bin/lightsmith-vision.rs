//! The vision helper. Lightsmith starts it with `serve`; people and agents can use `install` and `look` to fetch the
//! model and time it on a picture.
//!
//!     lightsmith-vision install DIR
//!     lightsmith-vision look PICTURE.png --dir DIR [--threads N] [--runs N] [--text-only] [--shrink PX]
//!     lightsmith-vision serve --engine LIB --weights FILE --threads N     (the pipe in protocol.rs)
use lightsmith_vision::engine::{Engine, StandIn};
use lightsmith_vision::{cactus::Cactus, fetch, look, server, threads, Frame, Options};
use serde_json::json;
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::time::Instant;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("serve") => serve(&args),
        Some("install") => install(&args),
        Some("look") => look_cmd(&args),
        _ => {
            eprintln!("usage: lightsmith-vision install DIR | look PICTURE.png --dir DIR [--threads N] [--runs N] [--text-only] [--shrink PX] | serve --engine LIB --weights FILE --threads N");
            2
        }
    };
    std::process::exit(code);
}

fn serve(args: &[String]) -> i32 {
    let threads = arg(args, "--threads").and_then(|t| t.parse().ok()).unwrap_or_else(|| threads::threads_for(cores(), false));
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    // --stand-in: a fixed answer and no engine, for Lightsmith's own tests.
    let mut engine: Box<dyn Engine> = if flag(args, "--stand-in") {
        let mut s = StandIn::default();
        s.set_threads(threads);
        Box::new(s)
    } else {
        let (Some(lib), Some(weights)) = (arg(args, "--engine"), arg(args, "--weights")) else {
            let _ = writeln!(out, "{}", json!({"ready": false, "error": "the vision helper needs --engine and --weights"}));
            return 2;
        };
        match Cactus::open(&PathBuf::from(lib), &PathBuf::from(weights), threads) {
            Ok(c) => Box::new(c),
            Err(e) => {
                let _ = writeln!(out, "{}", json!({"ready": false, "error": e}));
                return 1;
            }
        }
    };
    let _ = writeln!(out, "{}", json!({"ready": true, "threads": threads}));
    let _ = out.flush();
    let stdin = std::io::stdin();
    let mut input = BufReader::new(stdin.lock());
    match server::serve(&mut input, &mut out, engine.as_mut()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn install(args: &[String]) -> i32 {
    let Some(dir) = args.get(1) else {
        eprintln!("usage: lightsmith-vision install DIR");
        return 2;
    };
    let Some(tag) = fetch::platform_tag() else {
        eprintln!("Cactus publishes no vision engine for this computer.");
        return 1;
    };
    match fetch::install(&PathBuf::from(dir), tag, &fetch::Net, &fetch::PINNED) {
        Ok(f) => {
            println!("{}", json!({"engine": f.engine, "weights": f.weights}));
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn read_png(path: &str) -> Result<Frame, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("can't open {path} ({e})"))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("{path} is not a PNG picture ({e})"))?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("the picture is too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("can't read {path} ({e})"))?;
    let px = &buf[..info.buffer_size()];
    let (w, h) = (info.width, info.height);
    match info.color_type {
        png::ColorType::Rgb => Frame::new(w, h, px.to_vec()),
        png::ColorType::Rgba => Frame::from_four(w, h, px, false),
        png::ColorType::Grayscale => Frame::new(w, h, px.iter().flat_map(|g| [*g, *g, *g]).collect()),
        png::ColorType::GrayscaleAlpha => Frame::new(w, h, px.chunks_exact(2).flat_map(|g| [g[0], g[0], g[0]]).collect()),
        png::ColorType::Indexed => Err("indexed colour was not expanded".into()),
    }
}

fn look_cmd(args: &[String]) -> i32 {
    let run = || -> Result<(), String> {
        let picture = args.get(1).ok_or("usage: lightsmith-vision look PICTURE.png --dir DIR")?;
        let dir = arg(args, "--dir").ok_or("look needs --dir, the folder `install` filled")?;
        let tag = fetch::platform_tag().ok_or("Cactus publishes no vision engine for this computer")?;
        let files = fetch::install(&PathBuf::from(dir), tag, &fetch::Net, &fetch::PINNED)?;
        let threads = arg(args, "--threads").and_then(|t| t.parse().ok()).unwrap_or_else(|| threads::threads_for(cores(), false));
        let runs: usize = arg(args, "--runs").and_then(|t| t.parse().ok()).unwrap_or(10).max(1);
        let mut frame = read_png(picture)?;
        if let Some(px) = arg(args, "--shrink").and_then(|t| t.parse().ok()) {
            frame = frame.shrink_to(px);
        }
        let options = if flag(args, "--text-only") { Options::text_only() } else { Options::default() };
        let t = Instant::now();
        let mut engine = Cactus::open(&files.engine, &files.weights, threads)?;
        let load_ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut record = engine.describe(&frame, &options)?; // warm-up
        let mut ms = Vec::with_capacity(runs);
        for _ in 0..runs {
            let t = Instant::now();
            record = engine.describe(&frame, &options)?;
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        ms.sort_by(|a, b| a.total_cmp(b));
        let p = |q: f64| ms[((ms.len() as f64 - 1.0) * q).round() as usize];
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "picture": {"width": frame.width, "height": frame.height},
                "threads": threads,
                "load_ms": (load_ms * 10.0).round() / 10.0,
                "median_ms": (p(0.5) * 10.0).round() / 10.0,
                "p95_ms": (p(0.95) * 10.0).round() / 10.0,
                "text": look::text_lines(&record),
                "record": record,
            }))
            .unwrap_or_default()
        );
        Ok(())
    };
    match run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
