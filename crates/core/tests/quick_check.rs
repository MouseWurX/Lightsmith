//! `bob-core --quick-check` on the program this build made: it starts in its own temporary home, answers, and leaves
//! nothing behind.
use std::process::Command;

#[test]
fn the_quick_check_starts_this_copy_and_cleans_up() {
    let tmp = std::env::temp_dir().join(format!("ls-qc-test-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_bob-core"));
    c.arg("--quick-check").env("TMPDIR", &tmp).env("TEMP", &tmp).env("TMP", &tmp).env("BOB_CONFIG", "nowhere/config.json");
    let out = c.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    for want in ["PASS Lightsmith starts and its settings load", "PASS it says its version", "PASS it says the state of its engine"] {
        assert!(said.contains(want), "{want}\n{said}");
    }
    // The window program is not built for this test, so only that line may fail.
    assert!(out.status.success() || said.matches("FAIL ").count() == 1 && said.contains("FAIL the Lightsmith program"), "{said}");
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "nothing left behind");
    let _ = std::fs::remove_dir_all(&tmp);
}
