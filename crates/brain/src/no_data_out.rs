// No data out: the off switches for usage data ("telemetry") of every outside program Lightsmith starts.
//
// The owner's rule: nothing Lightsmith ships or starts may send usage data. Each program Lightsmith starts (uv,
// Python with Hugging Face or Gradio, LibreOffice, Bob's Node brain and what it starts: npm, MCP servers, coding
// agents) gets these environment keys, set last so nothing earlier can turn a switch back on. They are always on:
// there is no setting, because sending usage data is never wanted.
//
// The list is Bob's scan (privacy/phone-home-scan-2026-12-07.md in Bob's project, Dec 7, 2026), reused as it
// is. Programs with no switch are listed in NO_SWITCH, with what Lightsmith does about them.
// This file uses only the standard library, so the window (crates/app/src/host.rs) shares it by path without depending on
// the brain.

use std::collections::BTreeMap;
use std::process::Command;

/// One off switch: the environment key, its value, and the program that reads it.
pub struct Switch {
    pub key: &'static str,
    pub value: &'static str,
    pub tool: &'static str,
}

const fn sw(key: &'static str, value: &'static str, tool: &'static str) -> Switch {
    Switch { key, value, tool }
}

/// Every off switch, set on every program Lightsmith starts.
pub const SWITCHES: &[Switch] = &[
    sw("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1", "Claude Code"),
    sw("DISABLE_AUTOUPDATER", "1", "Claude Code"),
    sw("QWEN_USAGE_STATISTICS_ENABLED", "false", "Qwen Code"),
    sw("OPENCODE_DISABLE_AUTOUPDATE", "1", "OpenCode"),
    sw("OPENCODE_DISABLE_MODELS_FETCH", "1", "OpenCode"),
    sw("HF_HUB_DISABLE_TELEMETRY", "1", "Hugging Face libraries"),
    sw("HF_HUB_DISABLE_UPDATE_CHECK", "1", "Hugging Face libraries"),
    sw("DISABLE_TELEMETRY", "1", "Hugging Face libraries, the third-party Blender MCP add-on"),
    sw("DO_NOT_TRACK", "1", "Hugging Face libraries and the shared convention"),
    sw("BLENDERMCP_NO_UPDATE_CHECK", "1", "the third-party Blender MCP add-on"),
    sw("GRADIO_ANALYTICS_ENABLED", "False", "Gradio (Chatterbox, ACE-Step, AudioLDM 2, TRELLIS.2)"),
    sw("OLLAMA_NO_CLOUD", "1", "Ollama, when something Lightsmith starts starts it"),
    sw("npm_config_update_notifier", "false", "npm and npx"),
    sw("npm_config_fund", "false", "npm and npx"),
    sw("npm_config_audit", "false", "npm and npx"),
    sw("UV_MALWARE_CHECK", "0", "uv"),
    sw("TS_NO_LOGS_NO_SUPPORT", "true", "Tailscale (keeps its connection, stops the log upload)"),
    sw("NEXT_TELEMETRY_DISABLED", "1", "Next.js, when an agent runs it"),
    sw("NUXT_TELEMETRY_DISABLED", "1", "Nuxt, when an agent runs it"),
    sw("ASTRO_TELEMETRY_DISABLED", "1", "Astro, when an agent runs it"),
    sw("GATSBY_TELEMETRY_DISABLED", "1", "Gatsby, when an agent runs it"),
    sw("DOTNET_CLI_TELEMETRY_OPTOUT", "1", ".NET, when an agent runs it"),
    sw("POWERSHELL_TELEMETRY_OPTOUT", "1", "PowerShell, when an agent runs it"),
    sw("AZURE_CORE_COLLECT_TELEMETRY", "0", "Azure CLI, when an agent runs it"),
    sw("HOMEBREW_NO_ANALYTICS", "1", "Homebrew, when an agent runs it"),
];

/// Programs whose switch is in a settings file, not the environment. Lightsmith's own code starts none of these; Bob's
/// brain, which the window starts, sets the coding agents' own (Bob PR #469).
pub const FILE_SWITCHES: &[(&str, &str)] = &[
    ("Codex CLI", "-c analytics.enabled=false -c check_for_update_on_startup=false -c feedback.enabled=false on each run"),
    ("Gemini CLI, Qwen Code", "a system settings file (GEMINI_CLI_SYSTEM_SETTINGS_PATH, QWEN_CODE_SYSTEM_SETTINGS_PATH): privacy.usageStatisticsEnabled, general.enableAutoUpdate, general.enableAutoUpdateNotification, telemetry.enabled all false"),
    ("Tailscale (Windows)", "TS_NO_LOGS_NO_SUPPORT=true in %ProgramData%\\Tailscale\\tailscaled-env.txt (its service does not inherit our keys)"),
    ("LibreOffice", "registrymodifications.xcu: update check and usage collection off (office_settings below, written before each office job)"),
];

/// Programs that send something and have no switch, and what Lightsmith does about each.
pub const NO_SWITCH: &[(&str, &str)] = &[
    ("uv", "sends the computer's system details with every package download (no switch); Bob's trimmed build (Bob PR #469, quiet-uv) is to replace it once released"),
    ("Ollama app", "checks for updates (no switch); Lightsmith never starts Ollama, it only talks to one the user runs"),
];

/// Sets every switch on `c`. Call after any other `env`/`envs`, so the switches win.
pub fn apply(c: &mut Command) {
    for s in SWITCHES {
        c.env(s.key, s.value);
    }
}

/// Puts every switch into an environment list (replacing what was there).
pub fn add(env: &mut BTreeMap<String, String>) {
    for s in SWITCHES {
        env.insert(s.key.to_string(), s.value.to_string());
    }
}

/// LibreOffice's settings file (registrymodifications.xcu) with its update check, crash reports and usage
/// collection off. `old` is the file there now, if any: our lines go in before its end, and are not added twice.
pub fn office_settings(old: Option<&str>) -> String {
    const MARK: &str = "<!-- Lightsmith: no data out -->";
    const ITEMS: &str = concat!(
        "<!-- Lightsmith: no data out -->\n",
        "<item oor:path=\"/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job['UpdateCheck']/Arguments\"><prop oor:name=\"AutoCheckEnabled\" oor:op=\"fuse\" oor:type=\"xs:boolean\"><value>false</value></prop></item>\n",
        "<item oor:path=\"/org.openoffice.Office.Common/Misc\"><prop oor:name=\"CrashReport\" oor:op=\"fuse\"><value>false</value></prop></item>\n",
        "<item oor:path=\"/org.openoffice.Office.Common/Misc\"><prop oor:name=\"CollectUsageInformation\" oor:op=\"fuse\"><value>false</value></prop></item>\n",
    );
    match old {
        Some(o) if o.contains(MARK) => o.to_string(),
        Some(o) if o.contains("</oor:items>") => o.replacen("</oor:items>", &format!("{ITEMS}</oor:items>"), 1),
        _ => format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<oor:items xmlns:oor=\"http://openoffice.org/2001/registry\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n{ITEMS}</oor:items>\n"
        ),
    }
}

/// Writes LibreOffice's settings with no data out into the profile folder `profile` (its `user` folder).
/// Failures are left to LibreOffice's own start to report.
pub fn office_profile(profile: &std::path::Path) {
    let user = profile.join("user");
    let file = user.join("registrymodifications.xcu");
    let old = std::fs::read_to_string(&file).ok();
    let new = office_settings(old.as_deref());
    if old.as_deref() != Some(new.as_str()) {
        let _ = std::fs::create_dir_all(&user);
        let _ = std::fs::write(&file, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_set_once_and_wins() {
        let mut keys: Vec<&str> = SWITCHES.iter().map(|s| s.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), SWITCHES.len(), "a key is listed twice");
        let mut env = BTreeMap::from([("HF_HUB_DISABLE_TELEMETRY".to_string(), "0".to_string())]);
        add(&mut env);
        assert_eq!(env["HF_HUB_DISABLE_TELEMETRY"], "1");
        let mut c = Command::new("x");
        c.env("GRADIO_ANALYTICS_ENABLED", "True").env("npm_config_update_notifier", "true");
        apply(&mut c);
        let set: BTreeMap<_, _> = c.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        for s in SWITCHES {
            assert_eq!(set[s.key].as_deref(), Some(s.value), "{}", s.key);
        }
    }

    #[test]
    fn office_settings_are_added_once_and_keep_the_rest() {
        let fresh = office_settings(None);
        assert!(fresh.contains("AutoCheckEnabled") && fresh.contains("CrashReport") && fresh.contains("CollectUsageInformation"));
        assert_eq!(office_settings(Some(&fresh)), fresh, "not added twice");
        let theirs = "<?xml version=\"1.0\"?>\n<oor:items>\n<item oor:path=\"/x\"><prop oor:name=\"Y\"><value>1</value></prop></item>\n</oor:items>\n";
        let merged = office_settings(Some(theirs));
        assert!(merged.contains("oor:name=\"Y\"") && merged.contains("AutoCheckEnabled") && merged.trim_end().ends_with("</oor:items>"));
        assert_eq!(merged.matches("</oor:items>").count(), 1);
    }
}
