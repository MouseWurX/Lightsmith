// What the computer itself says about its graphics, processor and disk (src/platform.js gpuInfo, cpuName's input,
// fs.statfsSync). Read once when the brain starts (`Machine::this_computer`) and kept on the Machine, so handlers and
// tests never read the real computer: tests pass a made-up Machine.

use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Runs a program and gives its standard output, or None when it is missing, fails or takes longer than `timeout`
/// (platform.js run: execFile with a timeout, null on any error).
pub fn run(file: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut kid = Command::new(file).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match kid.try_wait() {
            Ok(Some(st)) => {
                let mut out = String::new();
                use std::io::Read;
                kid.stdout.take()?.read_to_string(&mut out).ok()?;
                return st.success().then_some(out);
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = kid.kill();
                let _ = kid.wait();
                return None;
            }
        }
    }
}

/// Runs a program with `input` on its standard input (execFileSync's `input`), and gives its standard output when it
/// ends well, or None when it is missing, fails or takes longer than `timeout`. Its error output is dropped.
pub fn run_input(file: &str, args: &[&str], input: &[u8], timeout: Duration) -> Option<String> {
    let mut kid = Command::new(file).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    {
        use std::io::Write;
        let mut stdin = kid.stdin.take()?;
        if stdin.write_all(input).is_err() {
            let _ = kid.kill();
            let _ = kid.wait();
            return None;
        }
    }
    // The answer is read on its own thread, so a program that writes more than a pipe holds before it ends can't stall.
    let mut out = kid.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        use std::io::Read;
        out.read_to_end(&mut s).map(|_| s).ok()
    });
    let start = Instant::now();
    loop {
        match kid.try_wait() {
            Ok(Some(st)) => {
                let bytes = reader.join().ok()??;
                return st.success().then(|| String::from_utf8_lossy(&bytes).into_owned());
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = kid.kill();
                let _ = kid.wait();
                return None;
            }
        }
    }
}

/// os.cpus()[0].model: the processor's own name.
pub fn cpu_model(platform: &str) -> String {
    match platform {
        "darwin" => run("sysctl", &["-n", "machdep.cpu.brand_string"], Duration::from_secs(3)).map(|s| s.trim().to_string()).unwrap_or_default(),
        // Windows: the registry's ProcessorNameString is what Node reads; the environment's identifier is a stand-in
        // (unproven in our lab, as we have yet to test on Windows).
        "win32" => std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(),
        _ => std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|t| t.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string()))
            .unwrap_or_default(),
    }
}

/// platform.js unifiedGraphicsGB.
pub fn unified_graphics_gb(total: f64) -> f64 {
    let gb = total / 1024f64.powi(3);
    (gb * if gb >= 36.0 { 0.75 } else { 0.67 }).floor()
}

/// platform.js shownRamGB: the size printed on the box for this much memory.
pub fn shown_ram_gb(total: f64) -> Option<f64> {
    const SIZES: &[f64] = &[2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 18.0, 24.0, 32.0, 36.0, 48.0, 64.0, 96.0, 128.0, 192.0, 256.0, 384.0, 512.0];
    let gib = total / 1024f64.powi(3);
    if gib.is_nan() || gib <= 0.0 {
        return None;
    }
    Some(SIZES.iter().copied().find(|n| *n >= gib - 0.05 && gib >= n * 0.85).unwrap_or(gib.ceil()))
}

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).expect("a fixed pattern")
}

/// platform.js pickIntegrated: the built-in graphics worth using, or None (a separate card, or nothing good).
pub fn pick_integrated(names: &[String], cpu: &str) -> Option<String> {
    let discrete = re(r"(?i)Radeon\s*(?:\(TM\)\s*)?(?:RX|Pro)\b|\bRX\s?\d{3,4}|Arc\s*(?:\(TM\)\s*)?[AB]\d{3}|NVIDIA|GeForce|Quadro");
    let amd_mobile = re(r"(?i)Ryzen.*\b(?:Z\d\b|Z\d\s|AI\b|\d{4}(?:HS|HX|H|U)\b)|Ryzen\s+AI");
    let amd_gpu = re(r"(?i)\bAMD\b|\bATI\b|Radeon");
    let intel_good = re(r"(?i)Intel.*(?:Arc\s*(?:\(TM\)\s*)?Graphics|Iris)");
    let list: Vec<String> = names.iter().map(|n| crate::js::trim(n).to_string()).filter(|n| !n.is_empty()).collect();
    if list.is_empty() || list.iter().any(|n| discrete.is_match(n)) {
        return None;
    }
    list.iter().find(|n| intel_good.is_match(n)).cloned().or_else(|| if amd_mobile.is_match(cpu) { list.iter().find(|n| amd_gpu.is_match(n)).cloned() } else { None })
}

/// platform.js apuGraphicsGB.
pub fn apu_graphics(installed: f64, visible: f64, reserved: f64) -> Value {
    let gb = 1024f64.powi(3);
    let visible_gb = visible / gb;
    let reserved_gb = crate::js::round(reserved / gb * 10.0) / 10.0;
    let installed_gb = shown_ram_gb(if installed > visible { installed } else { visible + reserved }).unwrap_or(crate::js::round(visible_gb));
    let borrow = (visible_gb / 2.0).floor().min((visible_gb - 4.0).floor()).max(0.0);
    let vram = (reserved_gb + borrow).floor().max((visible / gb / 2.0).floor());
    let n = crate::js::num;
    json!({ "vramGB": n(vram), "reservedGraphicsGB": n(reserved_gb), "installedRamGB": n(installed_gb), "visibleRamGB": n(crate::js::round(visible_gb * 10.0) / 10.0), "borrowGB": n(borrow), "auto": reserved_gb < 2.0 })
}

/// platform.js gpuInfo, read once: an NVIDIA card through nvidia-smi, a Mac's share of its memory, or built-in graphics.
pub fn gpu_info(platform: &str, arch: &str, total_mem: f64, cpu: &str, bob_platform: Option<&str>) -> Option<Value> {
    let os = match bob_platform.filter(|s| !s.is_empty()).unwrap_or(platform) {
        "win32" | "win" => "win",
        "darwin" | "mac" => "mac",
        _ => "linux",
    };
    if os == "mac" {
        if arch != "arm64" {
            return None;
        }
        let chip = run("sysctl", &["-n", "machdep.cpu.brand_string"], Duration::from_secs(3)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Apple Silicon".into());
        return Some(json!({ "name": format!("{chip} (shared memory)"), "vramGB": crate::js::num(unified_graphics_gb(total_mem)), "unified": true }));
    }
    let out = run("nvidia-smi", &["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"], Duration::from_secs(5)).unwrap_or_default();
    let first = out.split('\n').next().unwrap_or("");
    let mut parts = first.split(',').map(|s| crate::js::trim(s).to_string());
    let name = parts.next().unwrap_or_default();
    if !name.is_empty() {
        let mb = crate::js::str_number(&parts.next().unwrap_or_default());
        return Some(json!({ "name": name, "vramGB": crate::js::num(crate::js::round(mb / 1024.0)) }));
    }
    let names: Vec<String> = if os == "win" {
        run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", "(Get-CimInstance Win32_VideoController).Name"], Duration::from_secs(8)).unwrap_or_default().lines().map(String::from).collect()
    } else {
        let line = re(r"(?i)VGA compatible|Display controller|3D controller");
        let head = re(r"^\S+\s+[^:]+:\s*");
        run("lspci", &[], Duration::from_secs(4)).unwrap_or_default().split('\n').filter(|l| line.is_match(l)).map(|l| head.replace(l, "").into_owned()).collect()
    };
    let chip = pick_integrated(&names, cpu)?;
    // How much memory is set aside for the built-in graphics. Windows reads it from the registry (not ported: counted as
    // none, so Bob borrows his usual share); Linux from the driver's own file.
    let mut reserved = 0f64;
    if os == "linux" {
        if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("card") && n.len() > 4 && n[4..].bytes().all(|b| b.is_ascii_digit()) {
                    let v = std::fs::read_to_string(format!("/sys/class/drm/{n}/device/mem_info_vram_total")).map(|t| crate::js::str_number(crate::js::trim(&t))).unwrap_or(0.0);
                    if v > reserved {
                        reserved = v;
                    }
                }
            }
        }
    }
    let installed = if os == "linux" { total_mem + reserved } else { 0.0 };
    let share = apu_graphics(installed, total_mem, reserved);
    let rev = re(r"\s*\(rev [^)]*\)$");
    let mut out = json!({ "name": format!("{} (shared memory)", rev.replace(&chip, "")), "vramGB": share["vramGB"].clone(), "unified": true, "integrated": true });
    for (k, v) in share.as_object().unwrap() {
        out[k] = v.clone();
    }
    Some(out)
}

/// fs.statfsSync(dir): the bytes free for Bob on the disk that holds `dir`, or None.
#[cfg(unix)]
pub fn disk_free(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is a valid C string and s a properly sized, writable statfs.
    let r = unsafe { libc::statfs(c.as_ptr(), &mut s) };
    (r == 0).then(|| (s.f_bavail as u64).saturating_mul(s.f_bsize as u64))
}
/// Windows: what the person may still write there (GetDiskFreeSpaceEx, as libuv asks).
#[cfg(windows)]
pub fn disk_free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: w ends in a zero, free is writable, and the two sizes not asked for may be null.
    let r = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (r != 0).then_some(free)
}
#[cfg(not(any(unix, windows)))]
pub fn disk_free(_dir: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_sizes_read_as_the_box_says() {
        assert_eq!(shown_ram_gb(16868556800.0), Some(16.0));
        assert_eq!(shown_ram_gb(31.2 * 1024f64.powi(3)), Some(32.0));
        assert_eq!(shown_ram_gb(0.0), None);
    }

    #[test]
    fn built_in_graphics_are_picked_only_without_a_card() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_integrated(&n(&["Intel(R) Arc(TM) Graphics"]), ""), Some("Intel(R) Arc(TM) Graphics".into()));
        assert_eq!(pick_integrated(&n(&["Intel(R) Arc(TM) Graphics", "NVIDIA GeForce RTX 4060"]), ""), None);
        assert_eq!(pick_integrated(&n(&["AMD Radeon(TM) Graphics"]), "AMD Ryzen Z1 Extreme"), Some("AMD Radeon(TM) Graphics".into()));
        assert_eq!(pick_integrated(&n(&["AMD Radeon(TM) Graphics"]), "AMD Ryzen 9 7950X"), None);
    }

    #[test]
    fn a_shared_memory_machine_borrows_half() {
        let g = 1024f64.powi(3);
        let v = apu_graphics(0.0, 16.0 * g, 0.0);
        assert_eq!(v["vramGB"], json!(8));
        assert_eq!(v["auto"], json!(true));
    }
}
