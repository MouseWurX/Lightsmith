// Bob's loop helpers (loop-help.js, brain-prompting.js helpOff, brain.js plainLoop): the small aids around the job loop
// (mending calls, looks side by side, the repeat key for near searches, error hints, the on-track and pasted-text
// notes, the plan line, the promise check, the last-step tools stop). On unless switched off:
//   - "Better tool calling" (Settings; toolHelp false) switches them all off, and the answer checks too;
//   - loopHelpOff true does the same (the loop test's plain run); loopHelpOff as a list switches off only those named
//     ("mend", "together", "near", "hint", "note", "plan", "promise", "last", "tidy", "meaning");
//   - loopHelpOn lists helpers switched on for the loop test (only "think": every retry thinks it through).
// With all of them off (plain), each request carries one system prompt with the time and the turn's lines in it (as
// before item 1's turn note), and no on-track or last-round note.

use serde_json::Value;

/// brain-prompting.js helpOff: is the helper `name` switched off?
pub fn off(cfg: &Value, name: &str) -> bool {
    cfg.get("toolHelp") == Some(&Value::Bool(false))
        || match cfg.get("loopHelpOff") {
            Some(Value::Bool(true)) => true,
            Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(name)),
            _ => false,
        }
}

/// brain.js plainLoop: every helper off ("Better tool calling" off, or loopHelpOff true).
pub fn plain(cfg: &Value) -> bool {
    cfg.get("toolHelp") == Some(&Value::Bool(false)) || cfg.get("loopHelpOff") == Some(&Value::Bool(true))
}

/// The answer checks (answer-checks.js, verify.js 2d): off only with "Better tool calling" off.
pub fn checks_on(cfg: &Value) -> bool {
    cfg.get("toolHelp") != Some(&Value::Bool(false))
}

/// cfg.loopHelpOn includes `name` (the loop test's extra helpers).
pub fn on(cfg: &Value, name: &str) -> bool {
    cfg.get("loopHelpOn").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x.as_str() == Some(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn helpers_switch_off_as_node_reads_them() {
        let none = json!({});
        assert!(!off(&none, "mend") && !plain(&none) && checks_on(&none) && !on(&none, "think"));
        let better_off = json!({ "toolHelp": false });
        assert!(off(&better_off, "mend") && off(&better_off, "note") && plain(&better_off) && !checks_on(&better_off));
        let all_off = json!({ "loopHelpOff": true });
        assert!(off(&all_off, "hint") && plain(&all_off) && checks_on(&all_off));
        let some = json!({ "loopHelpOff": ["near", "hint"] });
        assert!(off(&some, "near") && off(&some, "hint") && !off(&some, "mend") && !plain(&some));
        assert!(on(&json!({ "loopHelpOn": ["think"] }), "think"));
        // A truthy value that isn't true or a list switches nothing off (Node: o === true || Array.isArray(o)).
        assert!(!off(&json!({ "loopHelpOff": "yes" }), "mend"));
    }
}
