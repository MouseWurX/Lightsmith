//! A stand-in program for the parity homes on Windows, where their small shell scripts can't run. The harness copies
//! this program over each script and adds what the script does to its end: "\0stand-in\0", the exit code, a new line,
//! then the text it prints. Windows runs a program whatever its name ends with and ignores what follows it.

fn main() {
    const MARK: &[u8] = b"\0stand-in\0";
    let me = std::fs::read(std::env::current_exe().expect("own path")).expect("own bytes");
    let Some(at) = me.windows(MARK.len()).rposition(|w| w == MARK) else { std::process::exit(0) };
    let said = String::from_utf8_lossy(&me[at + MARK.len()..]).into_owned();
    let (code, out) = said.split_once('\n').unwrap_or((said.as_str(), ""));
    print!("{out}");
    std::process::exit(code.trim().parse().unwrap_or(0));
}
