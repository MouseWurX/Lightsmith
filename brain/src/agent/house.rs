//! Lightsmith's wording where Bob's words point at things Lightsmith does not have, or fall below Lightsmith's
//! standard (emoji, the old name, buttons that don't exist in this app, places in Bob's settings). Each pair is Bob's
//! exact text and what Lightsmith says instead.
//!
//! [`PROMPT`] pairs are applied by the prompt builder to Bob's generated words (words.rs, which is not edited by hand).
//! [`TOOLS`] pairs record the tool results and checks whose wording was changed in place in the source. The parity
//! tests apply every pair to Bob's recorded answers before comparing, so every other byte must still match Bob.

/// Pairs applied to the prompt at build time: (Bob's text, Lightsmith's text).
pub const PROMPT: &[(&str, &str)] = &[
    // web.js webPrompt: Lightsmith's chat page has no Web search button; the switch is in Settings, Tools.
    ("can click \"\u{1F310} Web search\" next to Effort on the chat page, or turn on \"Web search\" in Settings", "can turn on Web search in Settings, Tools"),
];

/// Pairs already changed in the source (web.rs, calc.rs, compare.rs, data.rs, flow.rs FACTS_ANNOUNCE, live.rs): (Bob's, Lightsmith's).
pub const TOOLS: &[(&str, &str)] = &[
    ("Web search is still off. It's in Settings, How Bob works.", "Web search is still off. It's in Settings, Tools."),
    ("(Windows NT 10.0; Win64; x64) Bob/0.1", "(Windows NT 10.0; Win64; x64) Lightsmith/0.1"),
    ("first because Private web is on", "first because Private browsing is on"),
    ("\u{1F4CC} Facts first: I note what I remember", "Facts first: I note what I remember"),
    ("(a robot check)", "(a CAPTCHA)"),
    ("DuckDuckGo showed its robot check", "DuckDuckGo showed a CAPTCHA"),
    ("showed a robot check, so I'm leaving it alone for", "showed a CAPTCHA, so it is skipped for"),
    ("showed a robot check). I don't get round those.", "showed a CAPTCHA). CAPTCHAs are never bypassed."),
    (" A search service with your own key can stand in: Settings, Connections, Search API keys (each off unless you turn it on).", " A search provider with your own API key can stand in: Settings, Tools, Search provider (each is off until you turn it on)."),
    (" The search service you turned on has no key yet: Settings, Connections, Search API keys.", " The search provider you turned on has no API key yet: Settings, Tools, Search provider."),
    ("No results: I keep to the free search pages' manners.", "No results: the free search pages limit how often they can be used."),
    (" A search service with your own key can stand in: Settings, Connections, Search API keys.", " A search provider with your own API key can stand in: Settings, Tools, Search provider."),
    ("A SOCKS route (like Tor) works in the Bob desktop app for now, so I stopped instead of going direct. Settings, Connections, Private web.", "Web requests through a SOCKS proxy (such as Tor) are not supported yet, so the request was stopped rather than sent directly. Settings, Tools, Proxy."),
    ("Your proxy route works in the Bob desktop app for now, so I stopped instead of going direct. Settings, Connections, Private web.", "Web requests through a proxy are not supported yet, so the request was stopped rather than sent directly. Settings, Tools, Proxy."),
    ("The calculator is off. It's in Settings, How Bob works, \u{1F9F0} More tools: \"Let Bob use a calculator\".", "The calculator is off. It can be turned on in Settings, Tools, Calculator."),
    ("Comparing files is off. It's in Settings, How Bob works, \u{1F9F0} More tools: \"Let Bob compare files\".", "Compare files is off. It can be turned on in Settings, Tools, Compare files."),
    ("Asking questions of data files is off. It's in Settings, How Bob works, \u{1F9F0} More tools: \"Let Bob ask questions of data files\".", "Query data files is off. It can be turned on in Settings, Tools, Query data files."),
    ("Drawing charts from data is off. It's in Settings, How Bob works, \u{1F9F0} More tools: \"Let Bob draw charts from data\".", "Charts are off. They can be turned on in Settings, Tools, Charts."),
    ("Only the search words and page addresses leave your replicant matrix (your computer).", "Only search terms and page addresses leave this computer."),
];

/// `s` with the [`PROMPT`] pairs applied (what the prompt builder sends).
pub fn reword(s: &str) -> String {
    PROMPT.iter().fold(s.to_string(), |acc, (bob, ours)| acc.replace(bob, ours))
}

/// Bob's recorded text as Lightsmith says it: every pair applied. For the parity tests.
pub fn as_lightsmith(s: &str) -> String {
    PROMPT.iter().chain(TOOLS).fold(s.to_string(), |acc, (bob, ours)| acc.replace(bob, ours))
}

/// [`as_lightsmith`] on every string inside a recorded value.
pub fn value_as_lightsmith(v: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::String(t) => Value::String(as_lightsmith(t)),
        Value::Array(a) => Value::Array(a.iter().map(value_as_lightsmith).collect()),
        Value::Object(o) => {
            let mut o: serde_json::Map<String, Value> = o.iter().map(|(k, v)| (k.clone(), value_as_lightsmith(v))).collect();
            // The Web search card's place (live.rs offer_switch): Settings, Tools, where Bob's said How Bob works.
            if o.get("need").and_then(Value::as_str) == Some("web") && o.get("where").and_then(Value::as_str) == Some("Settings, How Bob works") {
                o.insert("where".into(), Value::String(WEB_PLACE.into()));
            }
            Value::Object(o)
        }
        other => other.clone(),
    }
}

/// Where the Web search switch lives in Lightsmith's settings (Bob's said "Settings, How Bob works").
pub const WEB_PLACE: &str = "Settings, Tools";

#[cfg(test)]
mod tests {
    use super::*;

    fn emoji(s: &str) -> bool {
        s.chars().any(|c| ('\u{1F300}'..='\u{1FAFF}').contains(&c) || ('\u{2600}'..='\u{27BF}').contains(&c))
    }

    #[test]
    fn prompt_pairs_still_match_bobs_words_and_nothing_ours_has_emoji_or_the_old_name() {
        let all = [super::super::words::WEB_OFF_DESK, super::super::words::WEB_OFF_HAT].concat();
        for (bob, _) in PROMPT {
            assert!(all.contains(bob), "Bob's words no longer hold {bob:?}; update the pair");
        }
        assert!(!emoji(&reword(&all)), "no emoji left in the web lines");
        for (_, ours) in PROMPT.iter().chain(TOOLS) {
            assert!(!emoji(ours) && !ours.contains("Bob") && !ours.contains("replicant"), "{ours:?}");
        }
    }
}
