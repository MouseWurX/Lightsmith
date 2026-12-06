//! The helper program end to end, with its stand-in engine: start, look, change threads, survive a kill, stop.
use lightsmith_vision::client::{Helper, HelperSpec};
use lightsmith_vision::{look, Frame, Options};

fn spec() -> HelperSpec {
    HelperSpec {
        exe: env!("CARGO_BIN_EXE_lightsmith-vision").into(),
        engine: "unused".into(),
        weights: "unused".into(),
        threads: 2,
        extra: vec!["--stand-in".into()],
    }
}

/// Linux only: a finished child that was waited for is gone from /proc. Elsewhere this check is skipped.
fn gone(pid: u32) -> bool {
    !cfg!(target_os = "linux") || !std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn the_helper_looks_and_reports_its_threads() {
    let mut h = Helper::start(spec()).unwrap();
    let frame = Frame::new(4, 3, vec![128; 36]).unwrap();
    let seen = h.look(&frame, &Options::text_only()).unwrap();
    assert_eq!(look::description(&seen.record), Some("a 4x3 test picture"));
    assert_eq!(look::text_lines(&seen.record), "SHIELDS 87%");
    assert_eq!(seen.record["threads"], 2);
    h.threads(1).unwrap();
    assert_eq!(h.look(&frame, &Options::default()).unwrap().record["threads"], 1);
}

#[test]
fn an_engine_error_is_reported_and_the_helper_keeps_going() {
    let mut h = Helper::start(spec()).unwrap();
    let frame = Frame::new(1, 1, vec![0; 3]).unwrap();
    let fail = Options { keywords: vec!["stand-in: fail".into()], ..Options::default() };
    assert_eq!(h.look(&frame, &fail).unwrap_err(), "the stand-in was asked to fail");
    assert!(h.look(&frame, &Options::default()).is_ok());
    assert_eq!(h.restarts, 0);
}

#[test]
fn a_killed_helper_is_started_again_once() {
    let mut h = Helper::start(spec()).unwrap();
    let first = h.pid().unwrap();
    kill(first);
    let frame = Frame::new(1, 1, vec![0; 3]).unwrap();
    assert!(h.look(&frame, &Options::default()).is_ok());
    assert_eq!(h.restarts, 1);
    assert_ne!(h.pid().unwrap(), first);
    // The restarted helper keeps the threads it was last given.
    assert_eq!(h.look(&frame, &Options::default()).unwrap().record["threads"], 2);
}

#[test]
fn dropping_the_helper_stops_its_process() {
    let h = Helper::start(spec()).unwrap();
    let pid = h.pid().unwrap();
    drop(h);
    assert!(gone(pid));
}

#[test]
fn a_helper_that_cannot_load_says_why() {
    let s = HelperSpec { extra: vec![], engine: "no-such-engine-file".into(), ..spec() };
    let e = Helper::start(s).err().unwrap();
    assert!(e.contains("can't read the model file") || e.contains("can't open the vision engine"), "{e}");
}

fn kill(pid: u32) {
    #[cfg(unix)]
    let _ = std::process::Command::new("kill").arg("-9").arg(pid.to_string()).status();
    #[cfg(windows)]
    let _ = std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).status();
}
