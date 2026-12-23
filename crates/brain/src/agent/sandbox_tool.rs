//! run_in_sandbox (Bob's sandbox-code.js): a few lines of JavaScript run in the same locked box as made tools, with no
//! files, internet or programs, for exact sums, dates and sorting. Lightsmith offers run_code in its place, but a model
//! that calls it by name (from its lessons, or a hat's list) still gets it. Python goes through run_code's Python.
//! No click is asked: nothing outside the throwaway folder can change.

use super::Env;
use crate::js;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

pub const OFF: &str = "The sandbox is off. It can be turned on in Settings, Tools, Code sandbox.";
const PYTHON_OFF: &str = "Python in the sandbox is off. It can be turned on in Settings, Tools, Python in the sandbox. Use JavaScript instead.";
const MAX_CODE: usize = 20_000;
const SECONDS: u64 = 20;

/// The model writes the body of a function (imports at the top allowed); this makes it a module with run(input).
pub fn wrap(code: &str) -> String {
    let src = code.replace("\r\n", "\n");
    if super::jsre::test(r"\bexport\s+(?:async\s+)?function\s+run\s*\(|\bexport\s+default\b", "", &src) {
        return src;
    }
    let mut imports: Vec<String> = Vec::new();
    let mut rest = src.as_str();
    while let Some(m) = super::jsre::first(r#"^\s*import\s+(?:[\w*{}\s,$]+?\s+from\s*)?['"][^'"\n]+['"]\s*;?"#, "", rest) {
        let whole = m[0].clone().map(|x| x.1).unwrap_or_default();
        imports.push(whole.trim().to_string());
        rest = &rest[whole.len()..];
    }
    format!("{}\nexport async function run(input) {{\n{rest}\n}}\n", imports.join("\n"))
}

fn python(args: &Value) -> bool {
    js::string_or_empty(args.get("language")).to_lowercase() == "python"
}

/// Python runs as run_code's does: the input is read as `data`, and `result` is what it answers.
fn python_program(code: &str, input: &Value) -> String {
    let data = serde_json::to_string(&input.to_string()).unwrap_or_else(|_| "\"{}\"".into());
    format!("import json as _json\ndata = _json.loads({data})\nresult = None\n{code}\nif result is not None:\n    print(\"Result:\", result if isinstance(result, str) else _json.dumps(result, default=str, ensure_ascii=False))\n")
}

pub fn run(env: &Env, args: &Value, stop: &AtomicBool) -> Result<String, String> {
    if !super::is_true(&env.cfg, "/sandboxCode") {
        return Ok(OFF.into());
    }
    let code = args.get("code").and_then(Value::as_str).unwrap_or("");
    if js::trim(code).is_empty() {
        return Err("There was no code to run.".into());
    }
    if js::len16(code) > MAX_CODE {
        return Err(format!("That's {} characters of code; up to {MAX_CODE} here.", js::len16(code)));
    }
    let input = match args.get("input").filter(|v| js::truthy(Some(v))) {
        None => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(v) => json!({ "value": v }),
    };
    if python(args) {
        if !super::self_help::tool_on(&env.cfg, "python") {
            return Ok(PYTHON_OFF.into());
        }
        let real = super::run_code::Real::new(&env.home.agent_dir, &env.home_dir);
        return super::run_code::run_code(&real, &json!({ "language": "python", "code": python_program(code, &input) }));
    }
    let m = env.machine.as_ref().ok_or("The sandbox can't run here.")?;
    let tools = super::maker_hand::tools_dir(&env.cfg);
    let h = super::sandbox::holds(m, &tools, false);
    if !h.ok {
        return Err(format!("The sandbox doesn't hold on this computer ({}), so no code is run here. Work it out by hand instead.", if h.why.is_empty() { "no answer" } else { &h.why }));
    }
    let module = wrap(code);
    let problems = super::maker_hand::code_problems(&env.cfg, m, &module, false);
    if !problems.is_empty() {
        let said: Vec<String> = problems
            .iter()
            .map(|p| {
                let p = super::jsre::replace(r", but the card says it doesn't\..*$", "", p, ", and the sandbox has no internet.");
                p.replace("(a tool is a plain module that uses import)", "(use import at the top)").replace("A tool can only", "The sandbox can only").replace("which a tool may never do", "which the sandbox never allows")
            })
            .collect();
        return Err(format!("That code can't run: {}", said.join(" ")));
    }
    let id: String = super::live::random_bytes(6).iter().map(|b| format!("{b:02x}")).collect();
    let dir = tools.join("_scratch").join(id);
    std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("tool.mjs"), &module)).map_err(|e| e.to_string())?;
    let engine = super::sandbox::engine(m)?;
    let job = super::sandbox::Job { dir: &dir, file: "tool.mjs", input: &input, reads: &[], writes: &[], internet: false, timeout_sec: SECONDS };
    let r = super::sandbox::run(m, &engine, &job, stop);
    let _ = std::fs::remove_dir_all(&dir);
    crate::logbook::log(&env.cfg, "sandbox", &format!("{}: {}", if r.ok { "ran" } else { "refused or failed" }, js::slice(&js::squash_space(code), 120)));
    let log = js::trim(&r.log);
    let printed = js::slice_from(log, js::len16(log).saturating_sub(3000));
    let printed = if printed.is_empty() { String::new() } else { format!("\nPrinted:\n{printed}") };
    if r.ok { Ok(format!("Result: {}{printed}", r.out)) } else { Err(format!("{}{printed}", r.error)) }
}

pub fn summary(args: &Value) -> String {
    format!("sandbox{}: {}", if python(args) { " (python)" } else { "" }, js::slice(&js::squash_space(&js::string_or_empty(args.get("code"))), 160))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_runs_in_the_box_and_nothing_is_left() {
        let mut env = Env::test(json!({}));
        let d = std::env::temp_dir().join(format!("ls-sandbox-tool-{}", std::process::id()));
        env.cfg["innDir"] = json!(js::ps(&d));
        env.cfg["dataDir"] = json!(js::ps(&d));
        let go = |env: &Env, a: Value| run(env, &a, &AtomicBool::new(false));
        env.cfg["sandboxCode"] = json!(false);
        assert_eq!(go(&env, json!({ "code": "return 1" })).unwrap(), OFF);
        env.cfg["sandboxCode"] = json!(true);
        assert_eq!(go(&env, json!({ "code": "console.log('hi');\nreturn input.a.reduce((x, y) => x + y, 0) / 4", "input": { "a": [1, 2, 3] } })).unwrap(), "Result: 1.5\nPrinted:\nhi");
        assert_eq!(go(&env, json!({ "code": "import path from 'node:path'; return path.posix.join('a', 'b')" })).unwrap(), "Result: a/b");
        assert!(go(&env, json!({ "code": "throw new Error('no such sum')" })).unwrap_err().contains("no such sum"));
        assert!(go(&env, json!({ "code": "return fetch('https://example.com')" })).unwrap_err().starts_with("That code can't run: "));
        assert!(go(&env, json!({ "code": "  " })).is_err());
        assert!(go(&env, json!({ "code": "x", "language": "python" })).unwrap().starts_with("Python in the sandbox is off."));
        assert_eq!(std::fs::read_dir(d.join("tools/_scratch")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
