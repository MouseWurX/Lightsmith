// The checks Bob's loop runs on every reply and every tool round (always on in Node): claims with no tool behind them
// (brain-words.js claimsPcAction, claimsObservation), "I can't" and empty replies (toolbox.js saysCant, cant-retry.js),
// promises (loop-help.js promisesAction), said but not done (said-done.js), the answer against the turn's record
// (honest.js checkRecord), the end-of-turn check (verify.js afterTurn, answer-checks.js), hints after a tool error
// (loop-help.js errorHint), what goes into a call (loop-help.js fixCalls), the repeat guard (brain.js repeatCheck) and
// the progress guards (loop-guard.js).
//
// Pure functions over text and the turn's record: flow.rs runs them in Node's order. The patterns are Bob's own,
// copied as written and run through jsre.rs, so they match what his do. tests/checks.rs compares each exported check
// with Node's answers on a list of sentences (tests/golden/checks.json, made by tests/prompts/gen-checks.mjs).

use super::jsre::{all, first, js, replace, replace_js, test};
use crate::js as jsx;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// One tool run in the turn's record (handoff.js Ledger.action): the input as JSON (2,000 characters at most), whether
/// it worked, the result (1,000 characters at most), and what verify.js found.
#[derive(Debug, Clone, Default)]
pub struct Action {
    pub name: String,
    pub args: String,
    pub ok: bool,
    pub text: String,
    pub declined: bool,
    pub why: Option<String>,
    pub info: bool,
    pub partly: bool,
    pub files: Vec<String>,
}

impl Action {
    /// handoff.js clip: white space squashed, cut at n (UTF-16 units).
    pub fn clip(x: &str, n: usize) -> String {
        jsx::slice(&replace(r"\s+", "g", x, " "), n)
    }
    pub fn new(name: &str, args: &Value, ok: bool, text: &str) -> Action {
        let a = match args {
            Value::String(s) => s.clone(),
            Value::Null => "{}".to_string(),
            v => serde_json::to_string(v).unwrap_or_default(),
        };
        Action { name: name.into(), args: Action::clip(&a, 2000), ok, text: Action::clip(text, 1000), ..Default::default() }
    }
    /// verify.js ok / honest.js okRun.
    fn ok_run(&self) -> bool {
        self.ok && !self.declined
    }
    fn args_value(&self) -> Value {
        serde_json::from_str(&self.args).unwrap_or(json!({}))
    }
}

// ---- small text helpers ----------------------------------------------------------------------------------------

/// honest.js plain: curly quotes and apostrophes as plain ones.
pub fn plain(t: &str) -> String {
    t.chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{00b4}' | '`' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{00ab}' | '\u{00bb}' | '\u{201e}' => '"',
            '\u{a0}' => ' ',
            c => c,
        })
        .collect()
}

/// `text.split(re)` for a pattern with no capture groups.
fn split_re(src: &str, flags: &str, text: &str) -> Vec<String> {
    let re = js(src, flags);
    let mut out = Vec::new();
    let mut last = 0;
    for m in re.find_iter(text).flatten() {
        if m.end() == m.start() {
            continue;
        }
        out.push(text[last..m.start()].to_string());
        last = m.end();
    }
    out.push(text[last..].to_string());
    out
}

/// honest.js sentences.
pub fn sentences(t: &str) -> Vec<String> {
    let s = replace(r"```[\s\S]*?```", "g", &plain(t), " ");
    let s = replace(r"\s+", "g", &s, " ");
    split_re(r"(?<=[.!?])\s+", "", &s).into_iter().filter(|x| !x.is_empty()).collect()
}

/// said-done.js sentences (no code blocks taken out, no plain()).
fn said_sentences(t: &str) -> Vec<String> {
    let s = replace(r"\s+", "g", t, " ");
    split_re(r"(?<=[.!?])\s+", "", &s).into_iter().filter(|x| !x.is_empty()).collect()
}

fn trim(s: &str) -> &str {
    jsx::trim(s)
}

fn len(s: &str) -> usize {
    jsx::len16(s)
}

// ---- claims with no tool behind them (brain-words.js) ------------------------------------------------------------

const L: &str = r"\p{L}\p{N}_";

/// honest.js rx: \b< and \b> as Unicode-aware word edges.
fn hrx(s: &str) -> String {
    s.replace(r"\b<", &format!("(?<![{L}])")).replace(r"\b>", &format!("(?![{L}])"))
}

fn htest(s: &str, flags: &str, text: &str) -> bool {
    test(&hrx(s), flags, text)
}

const FR_DID: &str = "ouvert|lancé|démarré|tapé|cliqué|appuyé|déplacé|copié|renommé|compressé|décompressé|exécuté|supprimé|enregistré|sauvegardé|fermé";
const FR_DO: &str = "ouvrir|lancer|démarrer|taper|cliquer|appuyer|déplacer|copier|renommer|compresser|décompresser|exécuter|supprimer|enregistrer|sauvegarder|fermer";
const ES_DID: &str = "abierto|lanzado|iniciado|escrito|hecho clic|pulsado|movido|copiado|renombrado|comprimido|descomprimido|ejecutado|borrado|eliminado|guardado|cerrado";
const ES_DO: &str = "abrir|lanzar|iniciar|escribir|pulsar|mover|copiar|renombrar|comprimir|descomprimir|ejecutar|borrar|eliminar|guardar|cerrar";
const FR_THING: &str = r"bloc-notes|notepad|paint|calculatrice|application|appli|fenêtre|programme|fichier|dossier|script|commande|document|onglet|[\w-]+\.\w{2,4}";
const ES_THING: &str = r"bloc de notas|notepad|paint|calculadora|aplicación|app|ventana|programa|archivo|fichero|carpeta|script|comando|documento|pestaña|[\w-]+\.\w{2,4}";

fn claims_pc_action_fr_es(t: &str) -> bool {
    let s = plain(t);
    let fr = format!(r"\b<(?:j'ai\s+(?:bien\s+|déjà\s+|maintenant\s+)?(?:{FR_DID})|je viens d(?:'|e\s+)(?:{FR_DO}))\b>[^.!?\n]{{0,60}}\b<(?:{FR_THING})\b>");
    let es = format!(r"\b<(?:(?:ya\s+)?he\s+(?:ya\s+)?(?:{ES_DID})|acabo de\s+(?:{ES_DO}))\b>[^.!?\n]{{0,60}}\b<(?:{ES_THING})\b>");
    htest(&fr, "iu", &s) || htest(&es, "iu", &s)
}

/// brain-words.js claimsPcAction: "I've opened Notepad" with no tool behind it.
pub fn claims_pc_action(text: &str) -> bool {
    if claims_pc_action_fr_es(text) {
        return true;
    }
    test(r"\bI(?:'ve| have|)\s+(?:just\s+|now\s+|already\s+|successfully\s+)?(?:opened|launched|started|typed|clicked|pressed|moved|copied|renamed|zipped|unzipped|ran|deleted|saved|closed)\b[^.!?\n]{0,60}\b(?:notepad|paint|app|application|window|program|file|folder|script|command|document|tab|\w+\.\w{2,4}|it for you)", "i", text)
}

/// brain-words.js claimsObservation.
pub fn claims_observation(text: &str) -> bool {
    if test(r"\b(?:earlier|last time|yesterday|before you asked)\b", "i", text) {
        return false;
    }
    test(r"\bI(?:'ve| have|'m| am| was|'d| had|)\s+(?:just\s+|been\s+|also\s+|quietly\s+)*(?:observ|notic|monitor|scout|measur|watch|analy[sz]|profil|scann|investigat|benchmark|keeping an eye|looking into|checking|checked|poking at|digging into)\w*\b[^.!?\n]{0,100}\b(?:system|cpu|gpu|vram|memory|ram|files?|cache|caching|loop|process(?:es)?|threads?|disk|network|logs?|queue|code|performance|utili[sz]ation|handles?|drivers?|registry|pc|computer|server|kernel|latency|throughput|background|job|task|steps?|big brain)\b", "i", text)
        || test(r"\b(?:CPU|GPU|VRAM|RAM|disk|network) (?:utili[sz]ation|usage|load|temperature|temps?) (?:is|are|looks?|has been|seems?)\b", "i", text)
}

pub const CLAIM_CORRECTION: &str = "Nothing was actually done on this replicant matrix in that reply. Bob said he did, but no action ran.";
pub const CLAIM_NUDGE: &str = "You just said you did something on the PC, but no tool did it in this turn. Never claim that. If it should be done, call the right tool now; if you cannot, say plainly that you have not done it and why (the tool's own words if it gave an error).";
pub const OBSERVE_CORRECTION: &str = "Nothing was actually checked in that reply. Bob said he checked, but no check ran.";
pub const OBSERVE_NUDGE: &str = "You described noticing, watching or checking something on the PC, but no tool ran this turn, so it was invented. Answer again in a line or two, using only the \"Right now\" line (and the Meanwhile line, if there is one), the chat, or what {{USER}} said. No made-up system details, and no question unless you need the answer.";
pub const CANT_NUDGE: &str = "You now have every tool you can use on this PC. If one of them does what was asked, call it now, then give your whole answer again: it replaces your last one. If none does, say so in one line.";
pub const EMPTY_NUDGE: &str = "Your last reply was empty. You now have every tool you can use on this PC. Do what was asked: call the right tool now (for a picture, make_image), or answer in words.";
pub const EMPTY_NOTE: &str = "Bob didn't answer that one. Send it again, or put it another way.";
pub const PROMISE_NUDGE: &str = "You said you would do it, but no tool ran: nothing happens until you call the tool. Call it now, in this reply. If no tool you have can do it, say so in one line.";
pub const PROMISE_UNDONE_LINE: &str = "\n\n(I said I'd do that, but no tool ran, so it isn't done. Ask me again, or try a bigger brain for it.)";
pub const REPEAT_STOP_LINE: &str = "(I asked for the same thing three times, so I've stopped. Could you point me at what I'm missing?)";
pub const ANSWER_NOW_NUDGE: &str = "You have called the same tools with the same input several times; the results will not change. Answer now from the results above, with no more tool calls. Say plainly what you found and what you could not find.";
pub const REPEATS_THEN_ANSWER: usize = 3;
/// How many calls one reply may run. Bob ran 6 and dropped the rest (brain.js MAX_CALLS_PER_REPLY), which cut
/// parallel work short (handoffs issue 38). Lightsmith runs every call a reply holds; this ceiling only stops a broken
/// model that writes calls without end, and no real job comes near it.
pub const MAX_CALLS_PER_REPLY: usize = 64;
pub const STRIKES: usize = 5;

/// brain.js repeatNote.
pub fn repeat_note(text: &str) -> String {
    format!("(Not done again: that exact call already ran this turn. Its result: {}) Use it, or try something different.", jsx::slice(text, 300))
}

/// toolbox.js saysCant: "I can't", "no web access", or nothing at all.
pub fn says_cant(text: &str) -> bool {
    if trim(text).is_empty() {
        return true;
    }
    if test(r"\b(?:no|don(?:'|’)?t\s+have|do\s+not\s+have)\s+(?:live\s+|real-time\s+)?(?:web|internet|online)\s+access\b", "i", text) {
        return true;
    }
    test(r"\b(?:I\s*(?:can(?:'|’)?t|cannot|am not able to|'m not able to|am unable to|'m unable to)|I\s+don(?:'|’)?t\s+have\s+(?:a|the|any)\s+(?:tool|way|ability|access))\b", "i", text)
}

/// Whether an answer says that he doesn't know: the name means nothing to him, he has nothing on it, or he asks which one
/// is meant. "I can't open it" is another matter (`says_cant`).
pub fn says_unknown(text: &str) -> bool {
    const KNOW: &str = r"\bI(?:'|’)?(?:m| am) (?:not (?:aware|familiar|sure|certain)|unaware|unfamiliar)\b|\bI (?:do not|don(?:'|’)?t|did not|didn(?:'|’)?t|could not|couldn(?:'|’)?t|cannot|can(?:'|’)?t|can not) (?:actually |currently |reliably |really )?(?:know\b|recogni[sz]e|(?:find|locate|confirm|verify|determine|identify|tell|say)\b|see (?:any|a) (?:record|mention)|have (?:any |a |enough |specific |reliable |verified |detailed |more |the )*(?:information|info|details?|data|records?|knowledge|context|answer)\b)";
    const NONE: &str = r"\b(?:there(?:'|’)?s|there is|found|have|has|with) no (?:\w+ ){0,3}(?:information|record|records|mention|details|data|knowledge|results|evidence)\b|\b(?:need|provide|give me|share) (?:me )?(?:a (?:bit|little) )?(?:some )?(?:more|additional|further) (?:\w+ )?(?:information|info|details?|context)\b|\b(?:not|n(?:'|’)t) (?:appear to be|seem to be|be) (?:a |an )?(?:\w+ )?(?:well-known|widely known|known|real|recogni[sz]ed)\b|\b(?:could|can) you (?:please )?(?:clarify|specify|tell me (?:which|more|where))\b|\b(?:is|are|may be|might be|seems to be|appears to be) (?:a |an )?(?:fictional|made[- ]up|invented|not (?:publicly|widely) (?:known|available|documented))\b";
    test(KNOW, "i", text) || test(NONE, "i", text)
}

/// The names in an answer that `known` (everything the model was given) doesn't hold, as they were written, neighbours
/// together: "Pevrel Lunt". A capital that only starts a sentence isn't a name, unless the sentence is hardly more than
/// that word ("Answer: Dorath"). Headings, code, links, months and words all in capitals don't count.
pub fn names_from_nowhere(said: &str, known: &str) -> Vec<String> {
    const TIME: &[&str] = &["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let pieces = |t: &str| t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
    let known: std::collections::HashSet<String> = pieces(known).into_iter().collect();
    let has = |w: &str| pieces(w).iter().all(|p| known.contains(p) || known.contains(p.trim_end_matches('s')) || TIME.contains(&p.as_str()));
    let (mut out, mut code): (Vec<String>, bool) = (Vec::new(), false);
    for line in said.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        if code || line.starts_with('#') || line.starts_with('|') || (line.starts_with("**") && line.ends_with("**")) || line.ends_with(':') {
            continue;
        }
        // Sentences, and what follows a colon, start with a capital of their own.
        let mut sentences: Vec<Vec<&str>> = vec![Vec::new()];
        for w in line.split_whitespace().filter(|w| !w.contains("://") && !w.contains('`')) {
            sentences.last_mut().unwrap().push(w);
            if w.trim_end_matches(['*', '_', '"', '\u{201d}', ')']).ends_with(['.', '!', '?', ':', ';']) {
                sentences.push(Vec::new());
            }
        }
        for s in sentences {
            let mut name: Vec<String> = Vec::new();
            for (i, w) in s.iter().enumerate() {
                let bare = w.trim_matches(|c: char| !c.is_alphanumeric());
                let bare = bare.strip_suffix("'s").or(bare.strip_suffix("\u{2019}s")).unwrap_or(bare);
                let capital = bare.chars().next().is_some_and(char::is_uppercase) && bare.chars().any(char::is_lowercase) && bare.chars().count() > 1;
                if capital && !has(bare) && (i > 0 || (s.len() <= 2 && !w.contains(':'))) {
                    name.push(bare.to_string());
                    if w.ends_with(|c: char| c.is_alphanumeric()) {
                        continue;
                    }
                }
                if !name.is_empty() {
                    out.push(std::mem::take(&mut name).join(" "));
                }
            }
            if !name.is_empty() {
                out.push(name.join(" "));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|n| seen.insert(n.clone()));
    out
}

/// Bob's Hands: id and label (hands-settings.js HANDS).
pub const HANDS: &[(&str, &str)] = &[("files", "Files"), ("sort", "Sort and rename"), ("run", "Run programs and scripts"), ("schedules", "Schedules"), ("apps", "Open and use apps"), ("office", "Office documents and converting"), ("security", "Security and privacy"), ("maker", "Make his own tools"), ("browser", "Use a browser"), ("mcp", "Connected apps (MCP)"), ("routines", "Routines"), ("packs", "Tool packs from other people")];

fn esc(x: &str) -> String {
    let mut o = String::new();
    for c in x.chars() {
        if ".*+?^${}()|[]\\".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// cant-retry.js cantReason with every Hand off (Hands are refused by check_settings otherwise).
pub fn cant_reason(text: &str, turn: &[Value]) -> String {
    if turn.iter().any(|m| m["role"] == "tool" && test(r"off limits|not allowed|outside (?:any|the|a) (?:project|allowed)|read-only|said no|access is denied|EACCES|EPERM|refus", "i", &jsx::slice(m["content"].as_str().unwrap_or(""), 400))) {
        return "a tool was refused this turn".into();
    }
    for (id, label) in HANDS {
        let first_word = label.split_whitespace().next().unwrap_or("");
        let mut names: Vec<String> = vec![label.to_string()];
        if !test(r"^(?:use|open|make|tool|connected)$", "i", first_word) && !names.contains(&first_word.to_string()) {
            names.push(first_word.into());
        }
        if !names.contains(&id.to_string()) {
            names.push(id.to_string());
        }
        let l = names.iter().map(|n| esc(n)).collect::<Vec<_>>().join("|");
        if test(&format!(r"\b(?:{l})\b[^.\n]{{0,40}}\bHand\b|\bHand\b[^.\n]{{0,20}}\b(?:{l})\b"), "i", text) {
            return format!("the {label} Hand is off");
        }
    }
    String::new()
}

/// loop-help.js promisesAction: "I'll look that up." at the end of the reply.
pub fn promises_action(text: &str) -> bool {
    let t = trim(text);
    if t.is_empty() || len(t) > 600 {
        return false;
    }
    if test(r"\?\s*$", "", t) || test(r"\b(?:if you(?:'d| would)? like|if you want|want me to|shall i|should i|would you like|do you want|could you|can you|once you|when you|after you|let me know)\b", "i", t) {
        return false;
    }
    let parts = split_re(r"(?<=[.!])\s+", "", t);
    let tail = parts[parts.len().saturating_sub(2)..].join(" ");
    test(r"\b(?:let me|i(?:'ll| will| am going to|'m going to| shall)|i'?m (?:now )?(?:going to|about to)|(?:give me|one) (?:a )?(?:sec|second|moment|minute)|hold on|stand by)\b[^.!?\n]{0,60}?\b(?:search|look(?:ing)? (?:it |that |this )?up|look (?:for|into|at)|check|find|fetch|read|open|grab|pull up|browse|google|make|draw|paint|create|generate|write|save|run|start|do (?:that|it|this) now|get (?:that|it|this|started))\b", "i", &tail)
}

/// hand-off-promise.js handOffPromise with every Hand off: the Hand the ask needs that he promised anyway, or "".
/// hand-off-promise.js HAND_OFF_LINE, as Lightsmith says it (no hand sign, "this computer").
pub fn hand_off_line(name: &str) -> String {
    format!("\n\nCorrection: I haven't done any of that, and I can't yet. \"{name}\" is off, so I have no way to do it on this computer. Press **Switch it on** on the card below and I'll carry on.")
}

pub fn hand_off_promise(ask: &str, reply: &str, usable: &dyn Fn(&str) -> bool) -> &'static str {
    let said = replace(r"📝 Noted:[^\n]*", "g", reply, " ");
    if !test(r"\b(?:i(?:'ll| will| am going to|'m going to)|let me|i'?m (?:now )?(?:going to|about to)|first,? i'?ll)\b[^.!?\n]{0,80}?\b(?:create|make|add|write|save|run|execute|move|copy|rename|zip|unzip|put|set up|start)\b", "i", &said)
        || test(r"\bHands?\b[^.\n]{0,60}\b(?:off|turned off|switched off|not on)\b|\bSwitch it on\b|\bcan(?:no|')t (?:do|run|create|make|touch)\b", "i", &said)
    {
        return "";
    }
    if test(r"\b(?:run|execute|launch|start)\b[^.?!\n]{0,60}\b(?:script|program|command|it|them|\.py|\.bat|\.cmd|\.ps1|\.sh|\.exe|python|node|powershell)\b|\b(?:python|node|powershell)\s+\S+\.(?:py|js|ps1)\b", "i", ask) && !usable("run_command") {
        return "hand:run";
    }
    if test(r"\b(?:make|create|new|move|copy|rename|zip|unzip|organi[sz]e|tidy|sort out|clean up)\b[^.?!\n]{0,60}\b(?:folders?|director(?:y|ies)|files)\b", "i", ask) && !usable("file_hands") && !usable("write_file") {
        return "hand:files";
    }
    ""
}

// ---- hints after a tool error (loop-help.js) --------------------------------------------------------------------

/// loop-help.js errorHint.
pub fn error_hint(name: &str, text: &str) -> String {
    if !test(r"^Error:|^\(Not run", "i", text) && !test(r"\b(error|failed|couldn'?t)\b", "i", &jsx::slice(text, 160)) {
        return String::new();
    }
    let hints: [(&str, String); 7] = [
        (r"no such file|not found|doesn'?t exist|cannot find|ENOENT|isn'?t there", if name == "read_file" || name == "edit_file" { "Check the exact name first: list_folder on the folder it should be in, then use the full path it shows.".into() } else { "Check the exact name or path first (list_folder), then try again with it.".into() }),
        (r"appears \d+ times|more than once|not unique", "Add a few nearby lines to find, so it matches only one place.".into()),
        (r"isn'?t in the file|no match|not in the file|couldn'?t find the text", "Read the file (read_file) and copy the text exactly as it is there, spaces and all.".into()),
        (r"time(?:d)? ?out|didn'?t answer in time|took too long", "Try once more with something smaller (a shorter page part, a narrower search), or say it timed out.".into()),
        (r"not allowed|off limits|outside|permission|read-only|access is denied|EACCES|EPERM", "That place is off limits to you; don't try other ways into it. Say so and ask where to put it instead.".into()),
        (r"no results|nothing found|found nothing|0 results", if name == "web_search" { "Try fewer, plainer words, or different ones.".into() } else { "Try a shorter or different search word.".into() }),
        (r"invalid url|bad url|not a valid (?:web )?address|unsupported protocol", "Give the whole address, starting with https://.".into()),
    ];
    for (rx, hint) in hints {
        if test(rx, "i", text) {
            return format!(" (Hint: {hint})");
        }
    }
    String::new()
}

/// brain-words.js ALT_ROUTE_NUDGE and ALT_ROUTE_DONE.
pub fn alt_route_nudge(who: &str) -> String {
    format!(" (If another route could still do this, try ONE other way now: for example, if a file or command tool failed, do it in the app with the Apps hand; if the Apps hand failed, use write_file (documents group), the Files Hand or the Run Hand, whichever you have; call use_tools for its group first. Then tell {who} which way worked, or say plainly that neither did.)")
}
pub fn alt_route_done(who: &str) -> String {
    format!(" (You already tried another way this turn. Stop here and tell {who} plainly what failed, in the tools' own words.)")
}
pub fn strike_note(tool: &str, who: &str) -> String {
    format!(" ({tool} has failed {STRIKES} times in a row in this job, so it's set aside now: try one other way, or tell {who} plainly what's in the way.)")
}
pub fn struck_out(tool: &str, who: &str, last: &str) -> String {
    format!("Error: not run. {tool} failed {STRIKES} times in this job{}, so it isn't tried again. Use another way, or tell {who} what failed.", if last.is_empty() { String::new() } else { format!(" (last time: {last})") })
}
/// retry.js fixOffer.
pub fn fix_offer(tools: &[String]) -> String {
    let mut list: Vec<String> = Vec::new();
    for t in tools {
        if !t.is_empty() && !list.contains(t) {
            list.push(t.clone());
        }
    }
    list.truncate(4);
    if list.is_empty() {
        return String::new();
    }
    let names = if list.len() == 1 { list[0].clone() } else { format!("{} and {}", list[..list.len() - 1].join(", "), list[list.len() - 1]) };
    let it = if list.len() == 1 { "it" } else { "them" };
    format!("{names} kept failing on this job, so I set {it} aside. I kept a record of each miss. Want me to look at {it} harder and try to fix {it}?")
}
/// retry.js badAddress.
pub fn bad_address(text: &str) -> bool {
    test(r"\bENOTFOUND\b|getaddrinfo|ERR_NAME_NOT_RESOLVED|no such host|name (?:or service )?not (?:known|resolved)|could not resolve host|\.invalid\b|\b404\b[^.\n]{0,20}not found|\bnot found \(404\)", "i", text)
}

/// retry.js ToolStrikes: a tool that failed STRIKES times in a row in this job is set aside.
#[derive(Debug, Default, Clone)]
pub struct Strikes {
    fails: HashMap<String, usize>,
    pub off: Vec<String>,
    last: HashMap<String, String>,
}

impl Strikes {
    pub fn blocked(&self, tool: &str) -> bool {
        self.off.iter().any(|t| t == tool)
    }
    pub fn last_error(&self, tool: &str) -> String {
        self.last.get(tool).cloned().unwrap_or_default()
    }
    pub fn record(&mut self, tool: &str, ok: bool, text: &str) -> usize {
        if ["use_tools", "ask_user", "show_plan", "ask_together", "offer_setup", "walk_me_through"].contains(&tool) {
            return 0;
        }
        if ok {
            self.fails.remove(tool);
            return 0;
        }
        let t = replace(r"\s+", "g", &replace(r"^Error:\s*", "", text, ""), " ");
        self.last.insert(tool.into(), jsx::slice(&t, 160));
        let n = self.fails.get(tool).copied().unwrap_or(0) + 1;
        self.fails.insert(tool.into(), n);
        if n >= STRIKES && !self.blocked(tool) {
            self.off.push(tool.into());
        }
        n
    }
}

// ---- said but not done (said-done.js) ---------------------------------------------------------------------------

/// A switch that is off (setup-offer.js switchFor, honest.js MORE_SWITCHES): key, name, where, the words for it.
#[derive(Debug, Clone)]
pub struct Off {
    pub key: String,
    pub name: String,
    pub r#where: String,
    pub words: Option<String>,
}

const WEB_FR_ES: &str = "recherche (?:sur le |sur )?(?:web|internet)|accès (?:à )?internet|búsqueda (?:web|en internet)|buscar en internet|acceso a internet";

fn switch_words(key: &str) -> Option<String> {
    Some(match key {
        "web" => format!("web search(?:ing)?|search(?:ing)? the (?:web|internet)|internet search|web access|the web|{WEB_FR_ES}"),
        "workshop" => "the workshop|advanced workshop|comfy ?ui".into(),
        "hand:files" => "files? hands?|the files hand|file hands".into(),
        "hand:sort" => "sort and rename".into(),
        "hand:run" => r"run(?:ning)? (?:programs|commands|scripts)|run programs and scripts".into(),
        "hand:apps" => "apps? hands?|using apps|app control".into(),
        "hand:screen" => "screen use|the screen hand".into(),
        _ => return None,
    })
}

const HONEST_NOT_YET: &str = r"\b<(?:not|n't|never|once|when|if|after|until|as soon as|would|could|should|earlier|before|yesterday|last time|previously)\b>|\b<(?:ne|n'|pas|jamais|quand|si|une fois|dès que|pourrai[st]?|devrai[st]?|hier|avant|la dernière fois)\b>|\b<(?:no|nunca|cuando|si|una vez|en cuanto|podría|debería|ayer|antes|la última vez)\b>|\?\s*$";

fn not_yet_all(s: &str) -> bool {
    test(r"\b(?:not|n't|once|when|if|after|until|as soon as|press|tap|click|needs?|waiting|would|could|should|ask|want)\b|\?\s*$", "i", s) || htest(HONEST_NOT_YET, "iu", s)
}

/// honest.js MORE_SWITCHES that are off (moreSwitchesOff).
pub fn more_switches_off(cfg: &Value) -> Vec<Off> {
    const MORE: &[(&str, &str, &str, &str)] = &[
        ("quickNotes", "Quick notes", "quick notes?|prise de notes|notas rápidas", "Settings, How Bob works"),
        ("docTools", "Read and search documents", "document (?:tools|search|reading)|reading (?:your |my )?documents|search(?:ing)? (?:your |my )?documents", "Settings, How Bob works"),
        ("sandboxCode", "Code sandbox", "(?:the |a |code |my )?sandbox|bac à sable|caja de arena", "Settings, How Bob works"),
        ("planFirst", "Plan before big jobs", "plans? (?:first|before big jobs)|plan mode|show(?:ing)? (?:my |the )?plan", "Settings, How Bob works"),
        ("resumeJobs", "Resume jobs after restart", "pick up where (?:i|bob) left off|resum(?:e|ing) jobs|carry on after a restart", "Settings, How Bob works"),
        ("memoryRecall", "Relevant memories only", "remember only what fits|memory recall", "Settings, Speed & memory"),
        ("toolLearning", "Learn from tool errors", "learn(?:ing)? from (?:my|his) tools|tool learning", "Settings, How Bob works"),
        ("chatFiles", "Export and import chats", "sav(?:e|ing) chats as files|bring(?:ing)? chats in", "Settings, How Bob works"),
    ];
    MORE.iter().filter(|m| cfg.get(m.0) != Some(&Value::Bool(true))).map(|m| Off { key: m.0.into(), name: m.1.into(), r#where: m.3.into(), words: Some(m.2.into()) }).collect()
}

/// said-done.js saidNotDone: (kind, note), or None.
pub fn said_not_done(reply: &str, actions: &[Action], off: &[Off], pending: &HashSet<String>) -> Option<(String, String)> {
    let t = plain(reply);
    if trim(&t).is_empty() {
        return None;
    }
    let on_fr_es = r"\b<(?:(?:est|sont)\s+(?:maintenant\s+|désormais\s+)?(?:activée?s?|allumée?s?|en marche)|j'ai\s+activé|c'est\s+activé|(?:está|están)\s+(?:ahora\s+|ya\s+)?(?:activad[oa]s?|encendid[oa]s?)|(?:ya\s+)?he\s+activado|ya\s+puedo)\b>";
    for s in said_sentences(&t) {
        let on = test(r"\b(?:(?:is|are|'s|'re)\s+(?:now\s+|all\s+)?(?:on|enabled|switched on|turned on|active|live|ready to go)|(?:turned|switched|flipped)\s+(?:it\s+)?on|enabled|activated|have access(?: now)?|can now)\b", "i", &s) || htest(on_fr_es, "iu", &s);
        if !on || not_yet_all(&s) {
            continue;
        }
        for sw in off {
            let words = switch_words(&sw.key).or_else(|| sw.words.clone()).unwrap_or_else(|| esc(&sw.name));
            if !words.is_empty() && test(&format!(r"(?<![\p{{L}}\p{{N}}_])(?:{words})(?![\p{{L}}\p{{N}}_])"), "iu", &s) {
                let tail = if pending.contains(&sw.key) { "It switches on when you press Switch it on on the card.".to_string() } else { format!("It's in {}.", sw.r#where) };
                return Some(("switch".into(), format!("Not yet: {} is still off. {tail}", sw.name)));
            }
        }
    }
    let ran: Vec<&str> = actions.iter().filter(|a| a.ok_run()).map(|a| a.name.as_str()).collect();
    let sent_fr_es = r"\b<(?:j'ai\s+(?:bien\s+)?(?:envoyé|posté|transmis)|(?:le message|l'e-mail|le mail|le courriel|la note)\s+(?:a été|est)\s+(?:envoyée?|postée?)|(?:ya\s+)?he\s+(?:enviado|mandado|publicado)|(?:el mensaje|el correo)\s+(?:ha sido|fue|está)\s+enviado)\b>";
    let sent = said_sentences(&t).iter().any(|s| (test(r"\b(?:i(?:'ve| have)?\s+(?:just\s+)?(?:sent|emailed|messaged|posted|texted)|(?:it|the (?:message|email|note|report))(?:'s| is| has been| was)\s+(?:now\s+)?(?:sent|posted|delivered))\b", "i", s) || htest(sent_fr_es, "iu", s)) && !not_yet_all(s));
    if sent && !ran.iter().any(|n| test("send|post|email|discord|telegram|notify|tell_phone", "", n)) {
        return Some(("sent".into(), "Nothing was sent this time: no message went out.".into()));
    }
    let looked_fr_es = r"\b<(?:j'ai\s+(?:cherché|recherché|vérifié)\s+(?:en ligne|sur (?:le )?web|sur internet)|d'après (?:ma|la) recherche|(?:ya\s+)?he\s+(?:buscado|consultado|comprobado)\s+(?:en internet|en línea|en la web)|según (?:mi|la) búsqueda)\b>";
    let looked = test(r"\b(?:i (?:just )?(?:looked (?:it |that |this )?up|searched (?:the web|online|for it)|checked (?:online|the web))|according to (?:my|the) (?:search|web search)|i found (?:online|on the web))\b", "i", &t) || htest(looked_fr_es, "iu", &t);
    if looked && !ran.iter().any(|n| ["web_search", "fetch_page", "browse", "browser_open", "browser_read"].contains(n)) {
        return Some(("looked".into(), "I didn't look anything up this time, so that comes from what I already know.".into()));
    }
    None
}

// ---- the answer against the record (honest.js) ------------------------------------------------------------------

struct Family {
    id: &'static str,
    what: &'static str,
    en: &'static str,
    fr: &'static str,
    es: &'static str,
    obj: &'static str,
    in_chat: bool,
    tools: &'static str,
}

const FAMILIES: &[Family] = &[
    Family { id: "edit", what: "changed a file", en: "edited|changed|updated|fixed|modified|patched|rewrote|rewritten", fr: "modifié|changé|mis à jour|corrigé|réécrit", es: "editado|cambiado|modificado|actualizado|corregido|arreglado|reescrito", obj: r"file|files|config|document|fichier|fichiers|archivo|archivos|fichero|[\w-]+\.[a-z0-9]{1,6}", in_chat: true, tools: "^(edit_file|write_file|office_edit|file_hands|work_on_repo|run_command|edit_my_message)$" },
    Family { id: "run", what: "ran something", en: "ran(?! into| out| across)|executed|run(?! into| out| across)", fr: "exécuté|lancé", es: "ejecutado|corrido|lanzado", obj: r"tests?|command|script|build|program|npm|node|python|pip|git|cargo|make|tests|commande|programme|comando|programa|pruebas|[\w-]+\.(?:py|js|mjs|sh|ps1|bat|cmd|exe)", in_chat: false, tools: "^(run_command|run_recipe|run_in_sandbox|work_on_repo|use_my_tool|use_pack_tool|mcp_use|calculate)$" },
    Family { id: "delete", what: "deleted something", en: "deleted|removed|recycled|trashed|erased|cleared out", fr: "supprimé|effacé|mis à la corbeille", es: "borrado|eliminado|suprimido", obj: r"files?|folders?|directory|director(?:y|ies)|fichiers?|dossiers?|archivos?|ficheros?|carpetas?|[\w-]+\.[a-z0-9]{1,6}", in_chat: false, tools: "^(file_hands|sort_files|undo_files|run_command|forget_topic|notes|notice_board|remember|reminders|change_schedule)$" },
    Family { id: "move", what: "moved or renamed files", en: "moved|renamed|copied|zipped|unzipped|sorted|organi[sz]ed", fr: "déplacé|renommé|copié|compressé|décompressé|trié|rangé", es: "movido|renombrado|copiado|comprimido|descomprimido|ordenado|organizado", obj: r"files?|folders?|photos?|songs?|music|videos?|pictures?|fichiers?|dossiers?|archivos?|ficheros?|carpetas?|fotos?|canciones|vídeos?|[\w-]+\.[a-z0-9]{1,6}", in_chat: false, tools: "^(file_hands|sort_files|undo_files|run_command|convert_file)$" },
    Family { id: "schedule", what: "set a reminder or schedule", en: "scheduled|set (?:up )?(?:a |the |your )?(?:reminder|alarm|timer)|added (?:it |that |this )?to (?:your |the )?calendar", fr: "programmé|planifié|créé un rappel|mis un rappel|ajouté (?:au|à ton|à votre) (?:calendrier|agenda)", es: "programado|creado un recordatorio|puesto un recordatorio|añadido (?:al|a tu) calendario", obj: "", in_chat: false, tools: "^(schedule_job|change_schedule|set_reminder|reminders|add_event)$" },
    Family { id: "note", what: "noted something down", en: "noted (?:it|that|this) down|made a note|taken a note|took a note|saved (?:it |that |this )?(?:to|in) (?:my |your )?(?:memory|notes)|added (?:it |that |this )?to (?:my |your )?(?:memory|notes|notice board)", fr: "pris note|noté (?:ça|cela)|enregistré dans (?:ma|la) mémoire|ajouté (?:à|aux) (?:mes|tes|vos) notes", es: "tomado nota|anotado|guardado en (?:mi|la) memoria|añadido a (?:mis|tus) notas", obj: "", in_chat: false, tools: "^(remember|notes|take_note|notice_board|pass_note|save_reference)$" },
    Family { id: "install", what: "installed or downloaded something", en: "installed|downloaded", fr: "installé|téléchargé", es: "instalado|descargado", obj: "[^.!?]{1,40}", in_chat: false, tools: "^(run_command|run_recipe|offer_setup|work_on_repo|file_hands|fetch_page)$" },
];

fn family_re(f: &Family) -> String {
    let en = format!(r"\b<I(?:'ve| have|)\s+(?:just\s+|now\s+|already\s+|also\s+|successfully\s+|gone ahead and\s+|went ahead and\s+)?(?:{})\b>", f.en);
    let fr = format!(r"\b<j'ai\s+(?:bien\s+|déjà\s+|aussi\s+|maintenant\s+|également\s+)?(?:{})\b>", f.fr);
    let es = format!(r"\b<(?:ya\s+|también\s+)?he\s+(?:ya\s+|también\s+)?(?:{})\b>", f.es);
    hrx(&format!(r"(?:{en}|{fr}|{es})((?:[^.!?\n]|\.(?=\S)){{0,80}})"))
}

/// honest.js unbackedClaims: (family, what, said, file). nothing: the "Check done when nothing was found" switch, where
/// a step whose result says nothing was found or removed backs no claim.
fn unbacked_claims(reply: &str, actions: &[Action], nothing: bool) -> Vec<(String, String, String, Option<String>)> {
    let mut out: Vec<(String, String, String, Option<String>)> = Vec::new();
    let ok: Vec<&Action> = actions.iter().filter(|a| a.ok_run() && a.text != "declined" && !(nothing && says_nothing(&a.text))).collect();
    let shows_code = reply.contains("```");
    for s in sentences(reply) {
        if htest(HONEST_NOT_YET, "iu", &s) {
            continue;
        }
        for f in FAMILIES {
            if out.iter().any(|o| o.0 == f.id) || (f.in_chat && shows_code) {
                continue;
            }
            let Some(m) = first(&family_re(f), "iu", &s) else { continue };
            let tail = m.get(1).cloned().flatten().map(|x| x.1).unwrap_or_default();
            if !f.obj.is_empty() && !htest(&format!(r"\b<(?:{})\b>", f.obj), "iu", &tail) {
                continue;
            }
            let did: Vec<&&Action> = ok.iter().filter(|a| test(f.tools, "", &a.name)).collect();
            let said = jsx::slice(trim(&s), 140);
            if did.is_empty() {
                out.push((f.id.into(), f.what.into(), said, None));
                continue;
            }
            let names: Vec<String> = all(r"(?<![\w/\\])[\w-]+\.[a-z][a-z0-9]{0,5}(?![\w])", "gi", &tail).into_iter().filter_map(|m| m[0].clone().map(|x| x.1.to_lowercase())).filter(|n| !test(r"^(?:e\.g|i\.e|etc\.?|vs|mr|mrs|dr|no)$", "i", n) && !test(r"^\d+\.\d+$", "", n)).collect();
            if !names.is_empty() && !names.iter().any(|n| did.iter().any(|a| format!("{} {}", a.args, a.text).to_lowercase().contains(n.as_str()))) {
                out.push((f.id.into(), f.what.into(), said, Some(names[0].clone())));
            }
        }
    }
    out
}

const URL_RX: &str = r#"\bhttps?:\/\/[^\s<>"'`)\]]+"#;

fn clean_url(u: &str) -> String {
    replace(r#"[.,;:!?)\]}>'"*_]+$"#, "", u, "")
}
fn url_key(u: &str) -> String {
    let s = clean_url(u).to_lowercase();
    let s = replace(r"^https?:\/\/", "", &s, "");
    let s = replace(r"^www\.", "", &s, "");
    let s = replace(r"#.*$", "", &s, "");
    replace(r"\/+$", "", &s, "")
}

/// honest.js unseenLinks.
fn unseen_links(reply: &str, sources: &[String]) -> Vec<String> {
    let seen = sources.join("\n");
    let keys: Vec<String> = all(URL_RX, "gi", &seen).into_iter().filter_map(|m| m[0].clone()).map(|m| url_key(&m.1)).collect();
    let flat = seen.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    for raw in all(URL_RX, "gi", &plain(reply)).into_iter().filter_map(|m| m[0].clone()) {
        let u = clean_url(&raw.1);
        let k = url_key(&u);
        if k.is_empty() || test(r"^(?:localhost|127\.0\.0\.1|\[::1\]|0\.0\.0\.0)(?::\d+)?(?:\/|$)", "", &k) || !k.contains('/') {
            continue;
        }
        if keys.contains(&k) || keys.iter().any(|x| x.starts_with(&k) || k.starts_with(&format!("{x}?"))) || flat.contains(&k) {
            continue;
        }
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

fn squash_words(t: &str) -> String {
    trim(&replace(r"[^\p{L}\p{N}]+", "gu", &plain(t).to_lowercase(), " ")).to_string()
}

/// honest.js unseenQuotes.
fn unseen_quotes(reply: &str, sources: &[String]) -> Vec<String> {
    let t = replace(r"```[\s\S]*?```", "g", &plain(reply), " ");
    let hay = format!(" {} ", squash_words(&sources.join("\n")));
    let mut quotes: Vec<String> = all(r#""([^"\n]{20,600})""#, "g", &t).into_iter().filter_map(|m| m[1].clone().map(|x| x.1)).collect();
    quotes.extend(all(r"^>\s?(.{20,600})$", "gm", &t).into_iter().filter_map(|m| m[1].clone().map(|x| x.1)));
    let mut out = Vec::new();
    for q in quotes {
        let parts: Vec<String> = split_re(r"\.\.\.|…|\[\.\.\.\]", "", &q).iter().map(|p| squash_words(p)).filter(|p| p.split(' ').count() >= 3).collect();
        if parts.is_empty() || squash_words(&q).split(' ').count() < 6 {
            continue;
        }
        if parts.iter().all(|p| hay.contains(&format!(" {p} "))) {
            continue;
        }
        out.push(jsx::slice(trim(&q), 120));
    }
    out
}

fn to_num(int: &str, frac: Option<&str>) -> f64 {
    let i: String = int.chars().filter(|c| !matches!(c, ',' | ' ' | '\u{202f}') && !c.is_whitespace()).collect();
    format!("{i}{}", frac.map(|f| format!(".{f}")).unwrap_or_default()).parse().unwrap_or(f64::NAN)
}

/// honest.js numbersIn.
fn numbers_in(t: &str) -> Vec<f64> {
    all(r"\d{1,3}(?:[,\s ]\d{3})+(?:[.,]\d+)?|\d+(?:[.,]\d+)?", "g", &plain(t))
        .into_iter()
        .filter_map(|m| m[0].clone())
        .map(|m| {
            let s = replace(r"[,\s ](?=\d{3}(?!\d))", "g", &m.1, "");
            s.replacen(',', ".", 1).parse::<f64>().unwrap_or(f64::NAN)
        })
        .filter(|n| n.is_finite())
        .collect()
}

fn near(n: f64, v: f64, d: usize) -> bool {
    (n - v).abs() <= if d > 0 { 0.5 * 10f64.powi(-(d as i32)) + 1e-9 } else { (v.abs() * 0.005).max(0.5) }
}

/// honest.js workedOut.
fn worked_out(n: f64, groups: &[Vec<f64>], d: usize) -> bool {
    let mut all_n: Vec<f64> = Vec::new();
    for g in groups {
        for x in g {
            if !all_n.iter().any(|y| y == x) {
                all_n.push(*x);
            }
        }
    }
    all_n.truncate(80);
    if all_n.iter().any(|a| near(n, *a, d)) {
        return true;
    }
    for g in groups {
        if g.is_empty() {
            continue;
        }
        let sum: f64 = g.iter().sum();
        if near(n, sum, d) || near(n, sum / g.len() as f64, d) || near(n, g.len() as f64, d) {
            return true;
        }
    }
    for i in 0..all_n.len() {
        for j in i + 1..all_n.len() {
            let (a, b) = (all_n[i], all_n[j]);
            let vs = [a + b, a - b, b - a, a * b, if b != 0.0 { a / b } else { f64::NAN }, if a != 0.0 { b / a } else { f64::NAN }, if b != 0.0 { 100.0 * a / b } else { f64::NAN }, if a != 0.0 { 100.0 * b / a } else { f64::NAN }];
            if vs.iter().any(|v| v.is_finite() && near(n, *v, d)) {
                return true;
            }
        }
    }
    false
}

const NUM: &str = r"(\d{1,3}(?:[,\s ]\d{3})+|\d+)(?:[.,](\d+))?";
const COUNT_NOUN: &str = "files?|folders?|lines?|items?|results?|errors?|warnings?|tests?|songs?|tracks?|photos?|pictures?|images?|videos?|emails?|messages?|rows?|entries|entry|pages?|words?|characters?|commits?|issues?|matches|hits?|fichiers?|dossiers?|lignes?|éléments?|résultats?|erreurs?|archivos?|ficheros?|carpetas?|líneas?|elementos?|resultados?|errores?";

fn size_unit(u: &str) -> f64 {
    match u.to_lowercase().as_str() {
        "b" | "byte" | "bytes" => 1.0,
        "kb" | "kib" | "ko" => 1024.0,
        "mb" | "mib" | "mo" => 1024f64.powi(2),
        "gb" | "gib" | "go" => 1024f64.powi(3),
        "tb" | "tib" | "to" => 1024f64.powi(4),
        _ => f64::NAN,
    }
}

/// honest.js unbackedNumbers, with no sandbox results (the Code sandbox is refused by check_settings).
fn unbacked_numbers(reply: &str, sources: &[String], lists: &[String]) -> Vec<String> {
    let t = replace(r"```[\s\S]*?```", "g", &plain(reply), " ");
    let t = replace(URL_RX, "gi", &t, " ");
    let t = replace(r"(?:[A-Za-z]:\\|\/)[^\s]+", "g", &t, " ");
    let seen = plain(&sources.join("\n"));
    let nums: Vec<f64> = numbers_in(&seen);
    let groups: Vec<Vec<f64>> = sources.iter().map(|s| numbers_in(s)).filter(|g| !g.is_empty()).collect();
    let size_rx = hrx(&format!(r"\b<{NUM}\s?(bytes?|b|kib|kb|mib|mb|gib|gb|tib|tb|ko|mo|go|to)\b>"));
    let count_rx = hrx(&format!(r"\b<{NUM}\s+(?:[\p{{L}}-]+\s+)?({COUNT_NOUN})\b>"));
    let mut sizes: Vec<f64> = all(&size_rx, "giu", &seen).into_iter().map(|m| to_num(&m[1].clone().unwrap().1, m[2].as_ref().map(|x| x.1.as_str())) * size_unit(&m[3].clone().unwrap().1)).collect();
    sizes.extend(nums.iter().filter(|n| **n >= 1024.0));
    let lines = lists.iter().map(|s| s.split('\n').filter(|l| !trim(l).is_empty()).count()).max().unwrap_or(0);
    let mut out: Vec<String> = Vec::new();
    for m in all(&size_rx, "giu", &t) {
        let frac = m[2].as_ref().map(|x| x.1.clone());
        let n = to_num(&m[1].clone().unwrap().1, frac.as_deref());
        let bytes = n * size_unit(&m[3].clone().unwrap().1);
        if nums.contains(&n) || sizes.iter().any(|s| (s - bytes).abs() <= bytes * 0.06) || worked_out(n, &groups, frac.as_deref().map(len).unwrap_or(0)) {
            continue;
        }
        out.push(trim(&m[0].clone().unwrap().1).to_string());
    }
    for m in all(&count_rx, "giu", &t) {
        let frac = m[2].as_ref().map(|x| x.1.clone());
        let n = to_num(&m[1].clone().unwrap().1, frac.as_deref());
        if nums.contains(&n) || n <= (lines + 1) as f64 || worked_out(n, &groups, frac.as_deref().map(len).unwrap_or(0)) {
            continue;
        }
        out.push(trim(&m[0].clone().unwrap().1).to_string());
    }
    let mut uniq: Vec<String> = Vec::new();
    for o in out {
        if !uniq.contains(&o) {
            uniq.push(o);
        }
    }
    uniq.truncate(3);
    uniq
}

/// What a check under the answer found: its notes, kinds, and whether it counts as a claim.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub notes: Vec<String>,
    pub kinds: Vec<String>,
    pub strike: bool,
}

// ---- "Check done when nothing was found" (tool-gaps.js, the honestNothing switch) ---------------------------------

const NOTHING: &str = r"^(?:nothing (?:in memory |was |removed|matches|to )|there'?s no (?:topic|memory|reminder|line|file|item)|no (?:memory|line|topic|reminder|item|file|match)(?:es)? (?:like|matches|called|with)|not found|didn't find|couldn't find|nothing removed)";

/// tool-gaps.js saysNothing: a tool result that says nothing was found, matched or removed.
pub fn says_nothing(text: &str) -> bool {
    test(NOTHING, "i", trim(text)) || test(r"\b(?:so )?nothing was (?:removed|deleted|forgotten|changed)\b", "i", text)
}

const GONE: &str = r"\b(?:(?:is|are|has been|have been|was|were|now)\s+(?:now\s+|all\s+|completely\s+)?(?:gone|wiped|deleted|removed|erased|forgotten|cleared)|I(?:'ve| have)?\s+(?:now\s+|just\s+)?(?:forgotten|forgot|wiped|erased|removed|deleted|cleared))\b";
const ABOUT_MEMORY: &str = r"\b(?:memor(?:y|ies)|remember(?:ed)?|topic|entry|entries|line|note|forgotten|forget)\b";

/// tool-gaps.js goneWithoutStep: sentences saying a memory is gone with no step that really removed one.
pub fn gone_without_step(said: &[String], actions: &[Action]) -> Vec<String> {
    let removed = actions.iter().any(|a| a.ok && test("^(?:remember|forget_topic|notes|take_note|memory)$", "", &a.name) && !says_nothing(&a.text) && test(r"\b(?:forgot|gone|removed|earlier line it corrects is gone)\b", "i", &a.text));
    if removed {
        return Vec::new();
    }
    said.iter().filter(|s| test(GONE, "i", s) && test(ABOUT_MEMORY, "i", s) && !test(r"\?\s*$", "", s) && !test(r"\b(?:not|n't|never|couldn't|can't|wasn't)\b", "i", s)).cloned().collect()
}

const CARD_CLAIM: &str = r#"\b(?:(?:a|the)\s+(?:setup |set-up |one-button |"set it up" )?card\s+(?:is |has been |now )*(?:under|below|in|on)\b|press(?:ing)? (?:the )?(?:"?set it up"?|"?switch it on"?|"?use it"?)(?: button)?|(?:put|added|shown|showed|placed)\s+(?:a|the)\s+(?:setup |set-up )?card)"#;

/// tool-gaps.js cardWithoutStep: "a card is under the chat" only when a step this turn really put a card up.
pub fn card_without_step(said: &[String], actions: &[Action]) -> Vec<String> {
    let shown = actions.iter().any(|a| a.ok && test(r"\bcard\b", "i", &a.text) && !test(r"^(?:not done|not here|there's no setting|that setting is already on)", "i", trim(&a.text)));
    if shown {
        return Vec::new();
    }
    said.iter().filter(|s| test(CARD_CLAIM, "i", s) && !test(r"\b(?:if|once|when|could|would|can't|cannot|no card)\b", "i", s)).cloned().collect()
}

/// honest.js checkRecord (no sandbox). nothing: the "Check done when nothing was found" switch (honestNothing).
pub fn check_record(reply: &str, actions: &[Action], seen: &[String], chat: &[String], nothing: bool) -> Option<Record> {
    if trim(reply).is_empty() {
        return None;
    }
    let (mut notes, mut kinds) = (Vec::new(), Vec::new());
    let mut claims = unbacked_claims(reply, actions, nothing);
    if nothing && claims.is_empty() {
        let said: Vec<String> = sentences(reply).into_iter().filter(|s| !htest(HONEST_NOT_YET, "iu", s)).collect();
        if let Some(g) = gone_without_step(&said, actions).first() {
            claims.push(("forget".into(), "removed a memory".into(), jsx::slice(trim(g), 140), None));
        }
        if let Some(c) = card_without_step(&said, actions).first() {
            kinds.push("card".to_string());
            notes.push(format!("The answer says \"{}\" No card was shown this turn.", jsx::slice(trim(c), 140)));
        }
    }
    if let Some(c) = claims.first() {
        kinds.push("record".to_string());
        notes.push(match &c.3 {
            Some(f) => format!("The answer says \"{}\" No step this turn touched {f}.", c.2),
            None => format!("The answer says \"{}\" No step this turn did that.", c.2),
        });
    }
    let sources: Vec<String> = seen.iter().chain(chat.iter()).cloned().collect();
    let links = unseen_links(reply, &sources);
    if !links.is_empty() {
        kinds.push("link".into());
        notes.push(format!("The answer gives {} no search or page this turn showed: {}", if links.len() == 1 { "a link" } else { "links" }, links.iter().take(2).cloned().collect::<Vec<_>>().join(" ")));
    }
    let read_something = actions.iter().any(|a| a.ok_run() && a.text != "declined" && test("read|fetch|search|browse|look|recall|find|office_read|inspect|git_look|code_map|list", "", &a.name));
    if read_something && !seen.is_empty() {
        let quotes = unseen_quotes(reply, &sources);
        if let Some(q) = quotes.first() {
            kinds.push("quote".into());
            notes.push(format!("The answer quotes \"{q}\" That isn't word for word in what Bob read this turn."));
        }
    }
    if !seen.is_empty() {
        let nums = unbacked_numbers(reply, &sources, seen);
        if !nums.is_empty() {
            kinds.push("number".into());
            let one = nums.len() == 1;
            notes.push(format!("The answer says {}; no result this turn has {}, and {} can't be worked out from the results.", nums.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", "), if one { "that number" } else { "those numbers" }, if one { "it" } else { "they" }));
        }
    }
    if notes.is_empty() {
        return None;
    }
    notes.truncate(2);
    Some(Record { notes, kinds, strike: !claims.is_empty() })
}

// ---- what the user asked for (verify.js expectFrom) --------------------------------------------------------------

const ART: &str = r"(?:a|an|some|another|one|two|three|four|\d+|the|that|this|my|your|our|his|her|new|few|couple of)";
const WHO: &str = r"(?:me|us|him|her|them|my \w+)";
const GAP: &str = r"(?:[\w'-]+\s+){0,4}?";
const NOT_THE_THING: &str = r"(?!\s+(?:prompts?|ideas?|descriptions?|briefs?|sizes?|formats?|editors?|models?|settings?|generators?|games?|tools?|apps?|files? names?)\b)";
const PIC_NOUN: &str = r"(?:picture|image|photo|pic|drawing|painting|portrait|illustration|wallpaper|logo|icon|sketch|artwork|poster|avatar|selfie|render|sprite|concept art)s?";
const VID_NOUN: &str = r"(?:video|clip|animation|movie|film|gif)s?";
const MUSIC_NOUN: &str = r"(?:song|music|tune|track|melody|jingle|beat|soundtrack|chiptune)s?";
const SOUND_NOUN: &str = r"(?:sound effect|sfx|sound|noise)s?";
const FILE_NOUN: &str = r"(?:file|document|doc|txt|text file|csv|spreadsheet|note file|readme|markdown file|log file)s?";
const APPS: &str = r"(?:notepad|paint|calculator|calc|blender|word|excel|powerpoint|outlook|file explorer|explorer|chrome|firefox|edge|vs ?code|visual studio code|android studio|unreal(?: engine)?|steam|discord|spotify|obs|gimp|krita|photoshop|[\w-]+ app)";

/// What the turn asked for (verify.js expectFrom): its kind, its words, and any other kinds.
#[derive(Debug, Clone, PartialEq)]
pub struct Expect {
    pub kind: String,
    pub words: String,
    pub also: Vec<String>,
}

fn ask_rx(kind: &str) -> (String, &'static str) {
    match kind {
        "video" => (format!(r"\b(?:make|create|generate|render|film|animate|produce|do|show|give|send)\b(?:\s+{WHO})?\s+(?:{ART}\s+)?{GAP}{VID_NOUN}\b{NOT_THE_THING}"), "i"),
        "music" => (format!(r"\b(?:make|compose|create|generate|produce|play|give|do)\b(?:\s+{WHO})?\s+(?:{ART}\s+)?{GAP}{MUSIC_NOUN}\b{NOT_THE_THING}"), "i"),
        "sound" => (format!(r"\b(?:make|create|generate|produce|give|do)\b(?:\s+{WHO})?\s+(?:{ART}\s+)?{GAP}{SOUND_NOUN}\b{NOT_THE_THING}"), "i"),
        "show" => (format!(r"\bshow\s+{WHO}\s+(?:the|that|this|those|these|your|it|them)\b\s*{GAP}{PIC_NOUN}\b{NOT_THE_THING}"), "i"),
        "picture" => (format!(r"\b(?:make|draw|paint|generate|create|render|sketch|design|give|show|send|produce|do|whip up|illustrate)\b(?:\s+{WHO})?\s+(?:{ART}\s+)?{GAP}{PIC_NOUN}\b{NOT_THE_THING}"), "i"),
        "drawCmd" => (r"^(?:(?:hey\s+)?bob[,:]?\s+)?(?:please\s+|pls\s+|can you\s+|could you\s+|would you\s+|will you\s+)?(?:draw|paint|sketch|illustrate)\s+(?:me\s+|us\s+)?(?:a|an|some|the|my|our|his|her|two|three|\d+)\b".into(), "i"),
        "file" => (format!(r"\b(?:save|write|create|make|put|export|store)\b(?:\s+{WHO})?\s+(?:(?:{ART}|it|this|that|them|everything|all of (?:it|this|that))\s+)?{GAP}(?:{FILE_NOUN}\b|(?:as|to|in|into)\s+(?:a\s+)?(?:[A-Za-z]:\\|~|/|\w+\.(?:txt|md|csv|json|html|js|py|log))|on (?:my|the) desktop|in (?:my|the) (?:documents|downloads|desktop))"), "i"),
        "saveIt" => (r"\bsave\s+(?:it|this|that|them|the (?:text|list|notes?|story|poem|code|table|results?))\b".into(), "i"),
        "editPic" => (r"\b(?:edit|change|restyle|recolou?r|retouch|fix|clean up|upscale|make (?:it|this|her|him|them|the \w+)|turn (?:it|this|her|him|them) into|add|remove|put|swap|replace|give (?:it|her|him|them))\b".into(), "i"),
        "app" => (format!(r"\b(?:open|launch|start|fire up|bring up|pull up|load up)\s+(?:up\s+)?(?:the\s+|an?\s+|my\s+)?{APPS}\b|\b(?:type|write|paste|put)\b[^.?!\n]{{0,80}}\b(?:in|into)\s+(?:the\s+|a\s+|an?\s+new\s+)?{APPS}\b|\b(?:take the wheel|take (?:over|control of) (?:my|the) (?:pc|screen|computer|mouse)|drive my (?:pc|screen|computer)|use my (?:screen|mouse|keyboard))\b"), "i"),
        "diagram" => (r"\b(?:flow ?charts?|diagrams?|mind ?maps?|org(?:ani[sz]ation(?:al)?)? charts?|family trees?|decision trees?|process (?:map|chart)s?|gantt(?: chart)?s?|timelines?|pie charts?|swim ?lanes?)\b".into(), "i"),
        "todo" => (r"\b(?:add|put|stick|pop|jot|throw|write|pin)\b[^.?!\n]{0,70}?\b(?:on|to|onto|in)\s+(?:my|the|our)\s+(?:to-?do(?:\s+list)?|to-?dos|task list|tasks|list|notice ?board|board|chores)\b".into(), "i"),
        "reminder" => (r"\bremind\s+(?:me|us)\s+(?:to|at|in|on|tomorrow|tonight|this|next|every|before|after)\b".into(), "i"),
        _ => (String::new(), ""),
    }
}

const NEGATED: &str = r"\b(?:don'?t|do not|didn'?t|no need to|never|stop|without|not)\s+(?:\w+\s+){0,2}?(?:make|draw|paint|open|save|write|show|create|generate|launch|start|type|compose|film|put|add|remind)\b";

/// verify.js expectFrom. `pics`: pictures are attached to the message, so changing words ask for a picture edit.
pub fn expect_from(text: &str, pics: bool) -> Option<Expect> {
    let t = trim(&replace(r"\s+", "g", text, " ")).to_string();
    if t.is_empty() {
        return None;
    }
    let neg = test(NEGATED, "i", &t);
    let how = test(r"^(?:how|why|what|when|where|which|who|did|have you|has|had|is|was|were|does|do you (?:know|remember|think)|remember)\b", "i", &t);
    let mut found: Vec<(String, String)> = Vec::new();
    let add = |found: &mut Vec<(String, String)>, kind: &str, m: Option<Vec<Option<(usize, String)>>>, whole: bool| {
        let Some(m) = m else { return };
        if found.iter().any(|f| f.0 == kind) {
            return;
        }
        let (at, m0) = m[0].clone().unwrap();
        let words = jsx::slice(trim(if whole { &t } else { &m0 }), 120);
        if test(r"\b(?:idea|ideas|prompt|prompts|description|name|title|caption|tips?|advice)\b", "i", &m0) || test(r"\b(?:how (?:to|do|can|would|should|does)|tell me about|explain|teach me|what'?s the best way to|tips? (?:on|for)|ideas? for|prompt for)\b", "i", &t[..at + m0.len()]) {
            return;
        }
        found.push((kind.to_string(), words));
    };
    let m = |kind: &str| {
        let (src, flags) = ask_rx(kind);
        first(&src, flags, &t)
    };
    if !how {
        let diagram = if test(r"\b(?:make|draw|create|do|give|show|sketch|map|lay|chart|put together|build|design|whip up)\b", "i", &t) { m("diagram") } else { None };
        let has_diagram = diagram.is_some();
        if has_diagram {
            add(&mut found, "diagram", diagram, true);
        }
        for kind in ["reminder", "todo", "video", "music", "sound", "show", "picture", "file", "app"] {
            if !(has_diagram && (kind == "picture" || kind == "show")) {
                add(&mut found, kind, m(kind), false);
            }
        }
        if !has_diagram && !found.iter().any(|f| f.0 == "picture" || f.0 == "show") {
            add(&mut found, "picture", m("drawCmd"), true);
        }
        if !found.iter().any(|f| f.0 == "file") {
            add(&mut found, "file", m("saveIt"), false);
        }
        if pics && !found.iter().any(|f| ["picture", "show", "video"].contains(&f.0.as_str())) {
            add(&mut found, "picture", m("editPic"), true);
        }
    }
    let ability = test(r"^(?:can|could|are|do|will|would|is it possible)\b[^?]*\?\s*$", "i", &t);
    let real: Vec<(String, String)> = found.into_iter().filter(|f| !(ability && !test(r"\b(?:me|us|a|an|some|the|one|two|three|\d+|my|another|of|with|for|showing|about|called|named)\b", "i", &replace(r"^\S+\s*", "", &f.1, "")))).collect();
    if real.is_empty() {
        return None;
    }
    if neg {
        let low = t.to_lowercase();
        let all_neg = real.iter().all(|f| {
            let at = low.find(&f.1.to_lowercase()).map(|i| i as isize).unwrap_or(-1);
            let end = (at + f.1.len() as isize).max(0) as usize;
            let end = end.min(t.len());
            let end = (0..=end).rev().find(|e| t.is_char_boundary(*e)).unwrap_or(0);
            test(NEGATED, "i", &t[..end])
        });
        if all_neg {
            return None;
        }
    }
    let (kind, words) = real[0].clone();
    Some(Expect { kind, words, also: real[1..].iter().map(|f| f.0.clone()).collect() })
}

/// verify.js fileAsked.
pub fn file_asked(text: &str) -> String {
    first(r#"\b(?:read|open|show(?: me)?|summari[sz]e|look (?:at|in|through)|check|go through|what(?:'s| is) (?:in|on)|what does|lis|lire|ouvre|ouvrir|r[ée]sume)\b[^\n]{0,40}?(?:^|[\s"'`(])((?:[\w.~-]+[\\/])*[\w~-][\w .-]{0,60}?\.(?:txt|md|markdown|csv|tsv|json|jsonl|log|ini|cfg|conf|toml|ya?ml|xml|html?|js|mjs|ts|py|ps1|bat|sh|docx?|xlsx?|pptx?|odt|ods|odp|rtf|pdf|epub))\b"#, "i", text)
        .and_then(|m| m[1].clone())
        .map(|m| trim(&m.1).to_string())
        .unwrap_or_default()
}

// ---- job-steps.js -------------------------------------------------------------------------------------------------

const STEP_VERBS: &str = "add|put|remind|remember|save|write|make|draw|paint|create|search|look up|find|read|open|send|convert|email|set|fix|run|list|delete|move|rename|copy|zip|download|fetch|check|schedule|edit|update|change|note|jot|book|cancel|remove";

/// job-steps.js askedSteps: the things to do in one ask, when there are two or more.
pub fn asked_steps(text: &str) -> Vec<String> {
    let t = trim(&replace(r"\s+", "g", text, " ")).to_string();
    if t.is_empty() || len(&t) > 1200 || test(r"^(?:how|why|what|when|where|which|who|is|are|does|do you|can you tell|could you tell|should)\b[^.!]*\?\s*$", "i", &t) {
        return Vec::new();
    }
    let split = r"\s*(?:,?\s+and then\s+|,?\s+then\s+|;\s*|\.\s+(?=[A-Z])|,\s+and\s+|\s+and\s+(?=(?:also\s+)?(?:add|put|remind|remember|save|write|make|draw|paint|create|search|look up|find|read|open|send|convert|email|set|fix|run|list|delete|move|rename|copy|zip|download|fetch|check|schedule|edit|update|change|note|jot|cancel|remove)\b)|,\s+(?=(?:add|put|remind|remember|save|write|make|draw|create|search|find|read|open|send|convert|set|fix|run|schedule)\b))";
    let parts: Vec<String> = split_re(split, "i", &t).iter().map(|s| replace(r"[\s,.!?]+$", "", &replace(r"^[\s,.]+", "", s, ""), "")).filter(|s| !s.is_empty()).collect();
    let steps: Vec<String> = parts.into_iter().filter(|p| test(&format!(r"^(?:please\s+|pls\s+|also\s+|then\s+|and\s+|can you\s+|could you\s+)*({STEP_VERBS})\b"), "i", p)).map(|p| jsx::slice(&p, 80)).collect();
    if steps.len() >= 2 {
        steps.into_iter().take(6).collect()
    } else {
        Vec::new()
    }
}

/// job-steps.js planLine.
pub fn plan_line(steps: &[String]) -> String {
    format!("This asks for {} things: {}. Do each with its tool, in that order; answer only once all are done or you know why one can't be.", steps.len(), steps.iter().enumerate().map(|(i, s)| format!("{}) {s}", i + 1)).collect::<Vec<_>>().join("; "))
}

fn steps_nudge(steps: &[String], actions: &[Action], who: &str) -> String {
    if steps.len() < 2 {
        return String::new();
    }
    let done = actions.iter().filter(|a| a.ok_run() && !["use_tools", "ask_user", "ask_together", "show_plan", "bob_help", "pick_session", "offer_setup", "walk_me_through"].contains(&a.name.as_str())).count();
    if done >= steps.len() {
        return String::new();
    }
    format!("{who} asked for {} things ({}), but only {done} tool step{} ran. Do the rest now with the right tools, or say plainly which one wasn't done and why. If one tool already did more than one of them, say so. Then give your whole answer again: it replaces your last one.", steps.len(), steps.iter().enumerate().map(|(i, s)| format!("{}) {s}", i + 1)).collect::<Vec<_>>().join("; "), if done == 1 { "" } else { "s" })
}

// ---- the end of a turn (verify.js afterTurn, answer-checks.js) ----------------------------------------------------

/// What afterTurn decided: one more go (`nudge`, with the tool groups it needs) and/or a note under the answer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Verdict {
    pub nudge: Option<String>,
    pub groups: Vec<String>,
    pub note: Option<String>,
    pub strike: bool,
}

/// What afterTurn reads about the turn.
pub struct TurnView<'a> {
    pub who: &'a str,
    pub turn_text: &'a str,
    pub expect: Option<&'a Expect>,
    pub actions: &'a [Action],
    pub outputs: usize,
    pub nudged: bool,
    pub claim_checked: bool,
    pub steps_asked: &'a [String],
    pub usable: &'a dyn Fn(&str) -> bool,
    pub exists: &'a dyn Fn(&str) -> bool,
    pub tool_help: bool,
}

const MEDIA: &[(&str, &str)] = &[("make_image", "image"), ("make_video", "video"), ("make_music", "audio"), ("make_sound", "audio"), ("workshop_run", "")];
const FILE_TOOLS: &[&str] = &["write_file", "edit_file", "save_spreadsheet", "file_hands", "sort_files", "convert_file", "office_make", "office_edit", "strip_metadata"];
const APP_TOOLS: &[&str] = &["open_app", "app_act"];

fn is_media(n: &str) -> bool {
    MEDIA.iter().any(|m| m.0 == n)
}
fn is_doing(n: &str) -> bool {
    is_media(n) || FILE_TOOLS.contains(&n) || APP_TOOLS.contains(&n) || ["run_command", "run_recipe", "schedule_job", "change_schedule", "undo_files"].contains(&n)
}

fn base_name(p: &str) -> String {
    p.rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// verify.js describe.
pub(crate) fn describe(name: &str, args: &Value) -> String {
    let s = |k: &str| args.get(k).filter(|v| jsx::truthy(Some(v))).map(|v| jsx::string(Some(v)));
    let base = |p: Option<String>| p.map(|p| base_name(&p)).unwrap_or("a file".into());
    match name {
        "make_image" => "Making the picture".into(),
        "make_video" => "Making the clip".into(),
        "make_music" => "Making the music".into(),
        "make_sound" => "Making the sound".into(),
        "workshop_run" => format!("Running the \"{}\" workflow", s("workflow").unwrap_or("workshop".into())),
        "write_file" => format!("Saving {}", base(s("path"))),
        "edit_file" => format!("Changing {}", base(s("path"))),
        "save_spreadsheet" => format!("Saving the spreadsheet{}", s("name").map(|n| format!(" \"{n}\"")).unwrap_or_default()),
        "open_app" => format!("Opening {}", s("name").unwrap_or("the app".into())),
        "run_command" => format!("Running {}", s("cmd").unwrap_or("the command".into())),
        "schedule_job" => "Setting up the schedule".into(),
        other => other.replace('_', " "),
    }
}

fn past_step(a: &Action) -> String {
    let d = describe(&a.name, &a.args_value());
    let pairs = [("Making", "made"), ("Saving", "saved"), ("Opening", "opened"), ("Changing", "changed"), ("Running", "ran"), ("Typing", "typed"), ("Clicking", "clicked"), ("Pressing", "pressed"), ("Setting up", "set up"), ("Moving", "moved"), ("Copying", "copied"), ("Renaming", "renamed"), ("Zipping", "zipped"), ("Unzipping", "unzipped"), ("Tidying", "tidied"), ("Undoing", "undid")];
    let mut d = d;
    for (from, to) in pairs {
        if let Some(rest) = d.strip_prefix(from) {
            d = format!("{to}{rest}");
            break;
        }
    }
    let files = if is_media(&a.name) && !a.files.is_empty() { format!(" ({})", a.files.iter().map(|f| base_name(f)).collect::<Vec<_>>().join(", ")) } else { String::new() };
    format!("{d}{files}")
}

/// verify.js plainWhy.
fn plain_why(text: &str) -> String {
    let s = replace(r"^Error:\s*", "", text, "");
    let s = replace(r"\s*\((?:[^()]*\b(?:Bob|Tell|tell|don'?t|Do not|do not|Use app_look|Report)\b[^()]*)\)", "g", &s, "");
    jsx::slice(trim(&replace(r"\s+", "g", &s, " ")), 200)
}

fn plain_reason(why: &str) -> String {
    let s = trim(why);
    let reasons: &[(&str, &str)] = &[
        (r"out of (?:graphics |video |GPU )?memory|\bOOM\b|CUDA error", "the graphics card ran out of memory"),
        (r"time(?:d)? ?out|didn'?t finish in time|ran too long|ran past the", "it took too long and was stopped"),
        (r"exit code -?[1-9]\d*", "the program finished with an error"),
        (r"ECONNREFUSED|ECONNRESET|fetch failed|socket hang up|not ready|still loading", "the engine it needed wasn't ready"),
        (r"ENOENT|isn'?t there|no such file|not found", "a file it needed wasn't there"),
        (r"EACCES|EPERM|access is denied|permission denied", "Windows didn't allow it"),
        (r"no new window appeared", "no window appeared"),
        (r"couldn'?t confirm|wasn'?t there|read it back", "the app couldn't confirm it worked"),
        (r"no (?:picture|clip|sound file|file) came out", "nothing came out of it"),
        (r"isn'?t what Bob wrote|isn'?t what was written", "what got saved isn't what Bob wrote"),
        (r"isn'?t a real|is empty|0 bytes|can'?t be read", "the file came out broken"),
    ];
    for (re, words) in reasons {
        if test(re, "i", s) {
            return words.to_string();
        }
    }
    if s.is_empty() || test(r"\b(?:E[A-Z]{3,}|0x[0-9a-f]{4,}|errno|HRESULT|stack|undefined|null|NaN|\w+Error|exception|segfault|assert|traceback|at \w+\.\w+|\.(?:js|py|cpp|ps1):\d+)\b|[{}[\]<>]|\\\\", "", s) || len(s) > 140 {
        return String::new();
    }
    replace(r"[.\s]+$", "", s, "")
}

fn fail_note(a: &Action) -> String {
    let r = plain_reason(&a.why.clone().unwrap_or_else(|| plain_why(&a.text)));
    let d = describe(&a.name, &a.args_value());
    if r.is_empty() {
        format!("{d} didn't work. Ask Bob what went wrong.")
    } else {
        format!("{d} didn't work: {r}.")
    }
}

fn admits_trouble(t: &str) -> bool {
    htest(r"\b<(?:didn't|did not|couldn't|could not|wasn't|weren't|failed|fail|error|errors|not done|not all|only some|only part|partly|half|except|but not|unable|problem|went wrong|skipped|left out|pas pu|n'a pas|n'ont pas|échou\p{L}*|erreur|impossible|pas réussi|seulement une partie|en partie|sauf|no pude|no se pudo|no ha|fall\p{L}*|error(?:es)?|imposible|no funcionó|solo una parte|en parte|excepto)\b>", "iu", &plain(t))
}

fn cap(s: &str, n: usize) -> String {
    if len(s) > n {
        format!("{}…", jsx::slice(s, n - 1))
    } else {
        s.to_string()
    }
}

/// answer-checks.js filesNamed.
fn files_named(text: &str) -> Vec<String> {
    let ext = r"(?:txt|md|csv|tsv|json|ya?ml|xml|log|ini|cfg|conf|toml|py|js|mjs|ts|sh|bat|cmd|ps1|html?|css|sql|docx?|xlsx?|pptx?|pdf|rtf|odt|zip|png|jpe?g|gif|bmp|webp|mp3|wav|mp4|mov|exe|dll)";
    let made = |i: usize| {
        let from = i.saturating_sub(60);
        let from = (0..=from).rev().find(|f| text.is_char_boundary(*f)).unwrap_or(0);
        test(r#"(?:sav(?:e|ing)|writ(?:e|ing)|creat(?:e|ing)|mak(?:e|ing)|export(?:ing)?|generat(?:e|ing)|rename[ds]?|call(?:ed)?|name[ds]?|convert(?:ed|ing)?|new file)\b[^.!?\n]{0,40}$|\b(?:as|into|to)\s+['"`‘“]?$"#, "i", &text[from..i])
    };
    let mut out: Vec<String> = Vec::new();
    for m in all(&format!(r#"(?:[A-Za-z]:[\\/]|~[\\/])[^\s'"`<>|*?]*?\.{ext}(?![\w.])"#), "gi", text) {
        let (at, s) = m[0].clone().unwrap();
        if !made(at) && !out.contains(&s) {
            out.push(s);
        }
    }
    for m in all(&format!(r"(?<![\w.\\/-])([\w-]{{1,60}}\.{ext})(?![\w.])"), "gi", text) {
        let (at, _) = m[0].clone().unwrap();
        let one = m[1].clone().unwrap().1;
        if !made(at) && !out.iter().any(|p| p.to_lowercase().ends_with(&one.to_lowercase())) && !out.contains(&one) {
            out.push(one);
        }
    }
    out
}

fn cut_off(reply: &str) -> bool {
    let t = replace(r"\s+$", "", reply, "");
    if len(&t) < 15 {
        return false;
    }
    let fences = t.matches("```").count();
    if test(r"```\s*$", "", &t) && fences.is_multiple_of(2) {
        return false;
    }
    let last = trim(t.split('\n').next_back().unwrap_or(""));
    if test(r"[:,(—–-]$", "", last) && !test(r"^\|", "", last) {
        return true;
    }
    if test(r"^(?:\*\*)?\d+[.)](?:\*\*)?$|^[-*•](?:\s*\*\*)?$", "", last) {
        return true;
    }
    if test(r"\b(?:and|or|the|a|an|to|of|with|for|in|is|that|which|because|but|so|if|then|by|from|on|at|as|your|my)$", "i", last) && !test(r"^[#|>-]", "", last) {
        return true;
    }
    test(r"^```", "", last) || fences % 2 == 1
}

/// answer-checks.js answerChecks: (kind, nudge, groups, claim).
fn answer_checks(v: &TurnView, said: &str, already: &str) -> Vec<(String, String, Vec<String>, bool)> {
    let mut out: Vec<(String, String, Vec<String>, bool)> = Vec::new();
    let said = trim(said);
    let ask = v.turn_text;
    let who = v.who;
    if said.is_empty() {
        return out;
    }
    let acts = v.actions;
    const LOOKS: &[&str] = &["read_file", "office_read", "inspect_file", "find_in_documents", "search_files", "query_data", "compare_files", "read_spreadsheet", "list_folder", "file_hands", "edit_file", "write_file", "doc_index"];
    const WEB: &[&str] = &["web_search", "fetch_page", "news", "search_news", "deep_search"];
    let looked = acts.iter().any(|a| LOOKS.contains(&a.name.as_str()));
    let touched = |f: &str| {
        let tail = f.to_lowercase().replace('/', "\\");
        let tail = tail.rsplit('\\').next().unwrap_or("").to_string();
        acts.iter().any(|a| serde_json::to_string(&a.args).unwrap_or_default().to_lowercase().replace("\\\\", "\\").contains(&tail))
    };
    let can_look = (v.usable)("read_file") || (v.usable)("list_folder") || (v.usable)("search_files");
    let blocked = acts.iter().any(|a| a.name == "offer_setup") || test(r"\bSwitch it on\b|\bHand\b[^.\n]{0,40}\boff\b", "", said);
    let busy = acts.iter().any(|a| !test(r"^(?:use_tools|notice_board|recall|memory|remember)$", "", &a.name));
    if can_look && !blocked {
        let named: Vec<String> = files_named(ask).into_iter().filter(|f| !touched(f) && !already.to_lowercase().contains(&f.to_lowercase())).collect();
        let there = named.iter().find(|f| (f.contains('/') || f.contains('\\')) && (v.exists)(f));
        let bare = named.iter().find(|f| !f.contains('/') && !f.contains('\\'));
        if let Some(t) = there {
            out.push(("look_first".into(), format!("{who} named {t}, and it is there, but nothing looked at it this turn. Read it now (read_file, or inspect_file for a program or a picture) and answer from what it says. Don't say you can't open it until a tool says so."), vec!["documents".into()], false));
        } else if let Some(b) = bare.filter(|_| !looked) {
            out.push(("look_first".into(), format!("{who} named the file {b}, but nothing looked for it this turn. Call read_file with just the name \"{b}\": it looks in every folder you may read. Ask where it is only if read_file can't find it."), vec!["documents".into()], false));
        } else if !looked && !busy && test(r"\b(?:my|the|this|our|that)\s+(?:[\w-]+\s+){0,2}?(?:script|code|log|logs|file|files|csv|spreadsheet|document|doc|report|config|notes|photos?|pictures?|folder|project|repo|essay|draft|resume|invoice|data|export|backup|presentation|deck|readme|error log)\b", "i", ask) && !test(r"\b(?:save|write|make|create|export|new)\b", "i", ask) && test(r"\b(?:where (?:is|are|do you keep|did you (?:save|put))|which (?:file|folder|one of)|(?:the )?(?:exact |full )?(?:file )?path\b|paste (?:it|the|in)|upload (?:it|the)|share (?:the|it)|point me (?:at|to)|send (?:me )?(?:the|it)|attach)|\b(?:couldn'?t|can'?t|cannot|unable to) (?:find|locate|see|open|access)\b|\bisn'?t (?:there|anywhere)\b|\bnot (?:found|able to (?:find|open|read))\b", "i", said) {
            out.push(("look_first".into(), format!("Before asking {who} or saying you can't find it, look: list the Documents, Desktop and Downloads folders with list_folder (or search_files for a word from the request). Ask only if it really isn't there, and then say where you looked."), vec!["documents".into()], false));
        }
    }
    let not_done = r"^(?:Error\b|There(?:'s| is) no\b|No such\b|Nothing (?:to|was|matched|found)\b|Not done\b|Not on yet\b|Couldn'?t\b|Can'?t\b|Didn'?t\b|Failed\b|.{0,80}\b(?:isn'?t there|doesn'?t exist|wasn'?t found|not found)\b)";
    let undo = r"^(?:forget_topic|remember|file_hands|notice_board|reminders|undo_files|forget|memory)$";
    let last_no = acts.iter().enumerate().rev().find(|(i, a)| test(undo, "", &a.name) && test(not_done, "i", &a.text) && !acts[i + 1..].iter().any(|b| b.name == a.name && b.ok_run() && !test(not_done, "i", &b.text)));
    if let Some((_, a)) = last_no {
        let s2 = replace(r"\b(?:say the word|just say|if you want|want me to|shall i|should i)\b[^.!?\n]{0,60}\b(?:done|gone|deleted|removed)\b", "i", said, " ");
        if test(r"\b(?:is|are|was|were|has been|have been|now|all)\s+(?:already\s+)?(?:gone|forgotten|wiped|removed|deleted|erased|cleared)\b|(?:^|\n)\s*(?:Done|All set|Got it)\b[^.!?\n]{0,30}(?:forgotten|removed|deleted|cleared|wiped|done)?|\bI(?:'ve| have) (?:forgotten|removed|deleted|cleared|wiped|erased)\b", "i", &s2) && !test(r"\b(?:nothing (?:to|was)|there (?:was|is) no|wasn'?t|isn'?t|didn'?t|couldn'?t|no (?:such|topic|file|folder|match))\b", "i", said) {
            out.push(("said_done".into(), format!("{} said: \"{}\". So it isn't done. Don't say it is: tell {who} plainly what really happened, and what you can do instead.", a.name, cap(trim(&replace(r"\s+", "g", &a.text, " ")), 160)), vec![], true));
        }
    }
    if test(r"\bI(?:'ve| have)?(?: also)? (?:noted|remembered|made a note|stored|saved|recorded|logged|written down)\b[^.!?\n]{0,50}\b(?:that|you|your|preference|timezone|time zone|name|birthday|diet|allerg)|\bI'?ll remember (?:that|this|you)|\b(?:noted|saved) (?:to|in) (?:my )?memory\b", "i", said) && !acts.iter().any(|a| a.name == "remember" && a.ok_run()) && (v.usable)("remember") {
        out.push(("memory_claim".into(), format!("You said you noted or saved something about {who}, but nothing called remember this turn. Call remember now with that fact, or don't say it was saved."), vec!["memory".into()], true));
    }
    if test(r"\b(?:I )?(?:opened|visited|loaded|fetched|browsed|went to|checked) (?:it|the (?:site|page|link|website|url)|(?:https?:\/\/)?[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})\b[^.!?\n]{0,40}\b(?:loads?|works?|fine|up|down|shows?|says?|safe)\b|\bread (?:them|it|all three|each|both) in full\b", "i", said) && !acts.iter().any(|a| WEB.contains(&a.name.as_str()) && a.ok_run()) && !acts.iter().any(|a| test(r"^(?:open_url|osint_lookup|check_link|app_look)$", "", &a.name) && a.ok_run()) {
        out.push(("page_claim".into(), "You said you opened or read a page, but no page was read this turn. Read it now with fetch_page, or say you haven't looked.".into(), vec!["web".into()], true));
    }
    let unseen = r"\b(?:the\s+)?(?:hash|sha-?256|checksum|link|links|url|path|code|results?|list|output|details|figures|numbers|commands?)\s+(?:provided|shown|given|listed|printed)(?:\s+above)?\b|\b(?:see|shown|listed|as noted|mentioned) above\b|\b(?:results|details|answer) (?:are|is) above\b";
    let unseen_hit = test(unseen, "i", said);
    if unseen_hit && acts.iter().any(|a| a.ok_run()) {
        let m = first(unseen, "i", said).and_then(|m| m[0].clone()).map(|m| m.1).unwrap_or_default();
        out.push(("unseen".into(), format!("{who} can't see tool results, only your answer. You wrote \"{}\": put that thing itself in the answer (the hash, link, path, list or numbers), word for word.", cap(trim(&replace(r"\s+", "g", &m, " ")), 60)), vec![], false));
    }
    let points_back = r"^(?:\W{0,3})(?:I(?:'ve| have)? already (?:gave|given|searched|pulled|ran|run|scanned|answered|told|shown|showed|listed|checked|did|done|covered|sent|written|wrote)|I(?:'ve| have) given you (?:the|my|an?) (?:answer|list|script|code|steps))\b|\b(?:in|from) my (?:last|previous|earlier|first) (?:reply|answer|message|turn)\b|\b(?:the|my|that|this) (?:script|code|list|table|answer|summary|steps|results?|tree|plan) (?:I gave|I wrote|I showed )?(?:you )?above\b";
    let holds = test(r"```|^\s*\|.*\|\s*$|^\s*(?:\d+[.)]|[-*•])\s+\S", "m", said);
    if let Some(pb) = first(points_back, "i", said).and_then(|m| m[0].clone()).map(|m| m.1) {
        if !unseen_hit && !(holds && test(r"\babove\b", "i", &pb) && !test(r"^\W{0,3}I", "", &pb)) {
            out.push(("points_back".into(), format!("{who} sees only this answer: not your steps, plans, tool results or earlier replies. You wrote \"{}\". Give the thing itself now, in full (the list, script, results or answer), with no \"already\" or \"above\".", cap(trim(&replace(r"\s+", "g", &pb, " ")), 60)), vec![], false));
        }
    }
    if cut_off(said) {
        out.push(("cut_off".into(), "Your answer stops in the middle. Give the whole answer again, finished, in one reply.".into(), vec![], false));
    }
    let web_n = acts.iter().filter(|a| WEB.contains(&a.name.as_str()) && a.ok_run()).count();
    if test(r"\b(?:research|look up|find out about|compare|comparison|studies|study|reports|sources|cite|citations?|literature|evidence|survey of|overview of the (?:research|literature))\b", "i", ask) && len(ask) >= 60 && web_n == 1 && (v.usable)("web_search") && len(said) > 400 {
        out.push(("one_search".into(), format!("One search isn't enough for what {who} asked. Search again for the parts not covered yet, and read the best result with fetch_page, then answer only from what you found. Say where data was missing; leave out anything no result showed."), vec!["web".into()], false));
    }
    let seen = replace(r"[,\s](?=\d{3}\b)", "g", &format!("{ask} {}", acts.iter().map(|a| a.text.clone()).collect::<Vec<_>>().join(" ")), "");
    let near_nums: Vec<String> = all(r"\b(?:total|sum|average|mean|net|altogether|in all|comes? to|adds? up to)\b[^.\n]{0,40}?([$€£¥]?\d[\d,]*(?:\.\d+)?)|=\s*\**([$€£¥]?\d[\d,]*(?:\.\d+)?)", "gi", said).into_iter().map(|m| m[1].clone().or(m[2].clone()).map(|x| x.1).unwrap_or_default()).map(|n| replace(r"[$€£¥,]", "g", &n, "")).collect();
    let worked: Vec<&String> = near_nums.iter().filter(|n| len(n) > 1 && !test(&format!(r"(?<![\d.]){}(?![\d])", n.replacen('.', "\\.", 1)), "", &seen)).collect();
    const MATHS_TOOLS: &[&str] = &["calculate", "query_data", "read_spreadsheet", "save_spreadsheet", "run_code"];
    if test(r"\b(?:total|sum|add (?:up|them)|average|mean|median|how much (?:in total|altogether|is that|did i)|percent(?:age)?|difference|net|subtotal|per month|per year|annual|grand total|work out|calculate|balance)\b", "i", ask) && !worked.is_empty() && !acts.iter().any(|a| MATHS_TOOLS.contains(&a.name.as_str()) && a.ok_run()) && (v.usable)("calculate") {
        out.push(("maths".into(), "Check the maths before giving totals: work each sum out with calculate, then answer with the numbers it gives.".into(), vec!["maths".into()], false));
    }
    if test(r"\b(?:e-?mails?|inbox|mail(?:box)?|messages? from|newsletters?|spam|unread)\b", "i", ask) && test(r"\b(?:trash|archive|delete|bin|move|label|mark|unsubscribe|clean (?:up|out)|tidy|sort|file away|reply|answer|respond|draft|write back|summari[sz]e|go through)\b", "i", ask) && !test(r"\b(?:safe|phishing|scam|spoof|genuine|legit(?:imate)?|breach(?:es|ed)?|pwned|headers?|spf|dkim|dmarc)\b|\be-?mail (?:it|this|that|them|the file) to\b|\be-?mail (?:logs?|files?|csv|exports?|addresses|list)\b", "i", ask) && ((v.usable)("read_email") || (v.usable)("manage_email")) && !acts.iter().any(|a| test(r"^(?:read_email|manage_email|[a-z0-9]*_?(?:gmail|outlook|mail)[a-z0-9_]*)$", "i", &a.name)) {
        out.push(("mail_route".into(), "mail".into(), vec!["mail".into()], false));
    }
    out
}

/// verify.js afterTurn, for a turn that made nothing (no pictures, clips or sounds: their tools aren't ported).
pub fn after_turn(v: &TurnView, reply_text: &str) -> Option<Verdict> {
    let reply = reply_text;
    let said = trim(reply).to_string();
    let who = v.who;
    let actions = v.actions;
    let mut nudges: Vec<String> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let push = |nudges: &mut Vec<String>, groups: &mut Vec<String>, n: String, gs: &[String]| {
        nudges.push(n);
        for g in gs {
            if !groups.contains(g) {
                groups.push(g.clone());
            }
        }
    };
    let pic_fr_es = r"\b<(?:j'ai\s+(?:fait|créé|dessiné|généré|peint|réalisé)|(?:ya\s+)?he\s+(?:hecho|creado|dibujado|generado|pintado))\b>[^.!?\n]{0,60}\b<(?:image|photo|dessin|illustration|peinture|portrait|logo|icône|fond d'écran|imagen|foto|dibujo|ilustración|pintura|retrato|icono|fondo de pantalla)s?\b>";
    let file_fr_es = r"\b<(?:j'ai\s+(?:enregistré|sauvegardé|écrit|créé|exporté|mis)|(?:ya\s+)?he\s+(?:guardado|escrito|creado|exportado|puesto))\b>[^.!?\n]{0,60}\b<(?:fichier|document|tableur|csv|txt|bureau|téléchargements|archivo|fichero|documento|hoja de cálculo|escritorio|descargas)s?\b>";
    let pic_claim = test(&format!(r"\b(?:here(?:'s| is| are| you go)|I(?:'ve| have)?\s+(?:just\s+|now\s+|gone and\s+)?(?:made|painted|drawn|drew|created|generated|rendered|sketched|whipped up|put together|done))\b[^.!?\n]{{0,60}}?\b{PIC_NOUN}\b{NOT_THE_THING}"), "i", reply) || htest(pic_fr_es, "iu", &plain(reply));
    let vid_claim = test(&format!(r"\b(?:here(?:'s| is| are| you go)|I(?:'ve| have)?\s+(?:just\s+|now\s+)?(?:made|filmed|created|generated|rendered|animated|put together))\b[^.!?\n]{{0,60}}?\b{VID_NOUN}\b{NOT_THE_THING}"), "i", reply);
    let audio_claim = test(&format!(r"\b(?:here(?:'s| is| are| you go)|I(?:'ve| have)?\s+(?:just\s+|now\s+)?(?:made|composed|created|generated|recorded|produced|put together))\b[^.!?\n]{{0,60}}?\b(?:{MUSIC_NOUN}|{SOUND_NOUN})\b{NOT_THE_THING}"), "i", reply);
    let audio_done = test(&format!(r"\b(?:{MUSIC_NOUN})\b[^.!?\n]{{0,50}}?\b(?:is|was|are|were|'s)\s+(?:now\s+|all\s+)?(?:ready|done|finished|saved|playing)\b|\b(?:{MUSIC_NOUN})\b[^.!?\n]{{0,50}}?\b(?:played|finished playing|ended)\b|\bsaved (?:it|the (?:{MUSIC_NOUN}))? ?as an? \.?(?:wav|mp3|ogg|flac)\b"), "i", reply);
    let file_claim = test(r"\bI(?:'ve| have|)\s+(?:just\s+|now\s+|also\s+)?(?:saved|written|wrote|created|stored|exported|put)\b[^.!?\n]{0,60}?\b(?:file|document|spreadsheet|csv|txt|desktop|documents folder|downloads)\b", "i", reply) || htest(file_fr_es, "iu", &plain(reply));
    let app_claim = test(r"\bI(?:'ve| have|)\s+(?:just\s+|now\s+|already\s+|successfully\s+|gone ahead and\s+)?(?:opened|launched|started|typed|clicked|pressed|pasted|entered|written)\b[^.!?\n]{0,60}?\b(?:notepad|paint|calculator|app|application|window|program|tab|in (?:the |a )?(?:text box|document|field))\b", "i", reply);
    let ok_named = |f: &dyn Fn(&str) -> bool| actions.iter().any(|a| a.ok_run() && f(&a.name));
    let mut claims: Vec<&str> = Vec::new();
    if pic_claim && !ok_named(&|n| n == "make_image") {
        claims.push("picture");
    }
    if vid_claim && !ok_named(&|n| n == "make_video") {
        claims.push("clip");
    }
    if (audio_claim || audio_done) && !ok_named(&|n| n == "make_music" || n == "make_sound") {
        claims.push("sound");
    }
    if file_claim && !ok_named(&|n| FILE_TOOLS.contains(&n)) {
        claims.push("file");
    }
    if !v.claim_checked && app_claim && !ok_named(&|n| APP_TOOLS.contains(&n)) {
        claims.push("app");
    }
    let mut missing: Vec<String> = Vec::new();
    for m in all(r#"\b(?:saved|written|wrote|created|stored|exported|put)\s+(?:it\s+|that\s+|this\s+|them\s+|everything\s+|the [\w ]{1,30}?\s+)?(?:as|to|at|in|into)\s+[`"'*]*((?:[A-Za-z]:\\|\/)[^\s`"'*]+)"#, "gi", reply) {
        let p = replace(r"[.,;:)]+$", "", &m[1].clone().unwrap().1, "");
        if test(r"\.\w{1,8}$", "", &p) && !(v.exists)(&p) {
            missing.push(p);
        }
    }
    let claim_note = |c: &str| match c {
        "picture" => "Nothing was actually made in that reply. Bob said he made a picture, but no picture was made.",
        "clip" => "Nothing was actually made in that reply. Bob said he made a clip, but no clip was made.",
        "sound" => "Nothing was actually made in that reply. Bob said he made a sound, but no sound was made.",
        "file" => "Nothing was actually saved in that reply. Bob said he saved a file, but no file was saved.",
        _ => "Nothing was actually done in that reply. Bob said he did it in the app, but no action ran.",
    };
    let save_denial = r"\b(?:no (?:function|tool|way|option)|(?:can'?t|cannot|unable to|not able to|don'?t have (?:a|any) (?:way|function|tool) to))\b[^.!?\n]{0,80}?\b(?:sav|record|keep|persist|stor)\w*\b[^.!?\n]{0,80}?\b(?:music|songs?|tracks?|audio|sounds?|make_music|make_sound|wav)\b|\b(?:music|songs?|tracks?|make_music)\b[^.!?\n]{0,80}?\b(?:can'?t|cannot|isn'?t|aren'?t|won'?t|doesn'?t)\b[^.!?\n]{0,20}?\b(?:be )?(?:saved|kept|stored|persistent|recorded)\b";
    let correction: String = if let Some(c) = claims.first() {
        claim_note(c).into()
    } else if test(save_denial, "i", reply) {
        "That isn't right: every song and sound Bob makes is saved as a .wav file. Find it in Made by Bob, under Sounds.".into()
    } else if !missing.is_empty() {
        format!("There's no file at {}, though Bob said he saved it there. Ask him to save it again.", missing.iter().map(|m| base_name(m)).collect::<Vec<_>>().join(", "))
    } else {
        String::new()
    };
    // 1. Actions that failed and weren't put right later in the turn.
    let failed_left: Vec<&Action> = actions.iter().enumerate().filter(|(i, a)| !a.ok && is_doing(&a.name) && !actions[i + 1..].iter().any(|b| b.ok_run() && is_doing(&b.name) && is_media(&a.name) == is_media(&b.name))).map(|(_, a)| a).collect();
    let done_steps: Vec<&Action> = actions.iter().filter(|a| a.ok_run() && is_doing(&a.name) && !a.info).collect();
    let partly: Vec<&Action> = actions.iter().filter(|a| a.ok_run() && a.partly).collect();
    fn last2<'a>(v: &[&'a Action]) -> Vec<&'a Action> {
        v[v.len().saturating_sub(2)..].to_vec()
    }
    if (!failed_left.is_empty() && !done_steps.is_empty()) || !partly.is_empty() {
        if said.is_empty() || !admits_trouble(&said) {
            let mut did: Vec<String> = Vec::new();
            for a in done_steps.iter().filter(|a| !a.partly) {
                let p = past_step(a);
                if !did.contains(&p) {
                    did.push(p);
                }
            }
            did.truncate(3);
            let mut not: Vec<String> = Vec::new();
            for a in last2(&failed_left) {
                let n = replace(r"\.$", "", &fail_note(a), "");
                if !not.contains(&n) {
                    not.push(n);
                }
            }
            for a in &partly {
                let why = replace(r"^\d+ done, some not: ", "", a.why.as_deref().unwrap_or(""), "some not done: ");
                let n = replace(r"[.\s]+$", "", &format!("{}: {why}", describe(&a.name, &a.args_value())), "");
                if !not.contains(&n) {
                    not.push(n);
                }
            }
            not.truncate(3);
            notes.push(format!("Only part of this worked.{} Not done: {}.", if did.is_empty() { String::new() } else { format!(" Done: {}.", did.join("; ")) }, not.join("; ")));
        } else {
            for a in last2(&failed_left) {
                notes.push(fail_note(a));
            }
        }
    } else {
        for a in last2(&failed_left) {
            notes.push(fail_note(a));
        }
    }
    // 2. What the user asked for, from their words.
    if let Some(ex) = v.expect {
        let kind = ex.kind.as_str();
        let tool = match kind {
            "todo" => "notice_board",
            "reminder" => "reminders",
            "diagram" => "make_diagram",
            "picture" | "show" => "make_image",
            "video" => "make_video",
            "music" => "make_music",
            "sound" => "make_sound",
            "file" => "write_file",
            _ => "open_app",
        };
        let parse_action = |a: &Action| a.args_value().get("action").map(|x| jsx::string(Some(x))).unwrap_or_default();
        let (met, tried, blocked) = match kind {
            "file" => (actions.iter().any(|a| a.ok_run() && FILE_TOOLS.contains(&a.name.as_str())), actions.iter().any(|a| FILE_TOOLS.contains(&a.name.as_str())), false),
            "diagram" => (actions.iter().any(|a| a.ok_run() && a.name == "make_diagram"), actions.iter().any(|a| a.name == "make_diagram"), false),
            "todo" | "reminder" => (actions.iter().any(|a| a.ok_run() && a.name == tool && test("^(?:add|write)$", "", &parse_action(a))), actions.iter().any(|a| a.name == tool), false),
            "app" => (actions.iter().any(|a| a.ok_run() && APP_TOOLS.contains(&a.name.as_str())), actions.iter().any(|a| APP_TOOLS.contains(&a.name.as_str()) || a.name == "app_look"), false),
            _ => (actions.iter().any(|a| a.ok_run() && is_media(&a.name) && !a.files.is_empty()), actions.iter().any(|a| is_media(&a.name)), actions.iter().any(|a| is_media(&a.name) && (a.declined || test(r"^Didn'?t paint\b(?! yet)", "", &a.text)))),
        };
        let asking = test(r"\?\s*$", "", &said) && kind != "picture" && kind != "show";
        if !met && !tried && !blocked && !asking {
            if !(v.usable)(tool) {
                if said.is_empty() {
                    notes.push(match kind {
                        "picture" | "show" => "Bob can't make pictures yet: he needs a picture model. Get one in Get models.".into(),
                        "video" => "Bob can't make clips yet: he needs a video model. Get one in Get models.".into(),
                        "music" => "Bob can't make music yet: he needs a music model. Get one in Get models.".into(),
                        "sound" => "Bob can't make sounds yet: he needs a sound model. Get one in Get models.".into(),
                        "app" => "Bob can't do that yet: the Open and use apps Hand is off. Turn it on in Settings, Hands.".into(),
                        _ => "Bob can't do that on this replicant matrix yet.".to_string(),
                    });
                }
            } else {
                let how = match kind {
                    "todo" => "Call notice_board now with action add".to_string(),
                    "reminder" => "Call reminders now with action add, the local time and what it is about".into(),
                    "file" => "Call write_file now (save_spreadsheet for a table)".into(),
                    "app" => "Call open_app now (then app_look and app_act), each shows a card to click".into(),
                    _ => format!("Call {tool} now with a good prompt"),
                };
                let what = match kind {
                    "todo" => "something put on their to-do list",
                    "reminder" => "a reminder",
                    "diagram" => "a diagram",
                    "picture" | "show" => "a picture",
                    "video" => "a clip",
                    "music" => "some music",
                    "sound" => "a sound",
                    "file" => "a file saved",
                    _ => "something done in an app",
                };
                let gs: Vec<String> = match kind {
                    "diagram" => vec!["diagrams".into()],
                    "picture" | "show" | "video" | "music" | "sound" => vec!["pictures".into()],
                    "file" => vec!["documents".into()],
                    "app" => vec!["apps".into()],
                    _ => vec![],
                };
                push(&mut nudges, &mut groups, format!("{who} asked for {what} (\"{}\"), but nothing did it this turn. {how}. Don't describe it instead of doing it.", ex.words), &gs);
                if v.nudged && correction.is_empty() {
                    let didnt = match kind {
                        "todo" => "put it on the to-do list",
                        "reminder" => "set the reminder",
                        "diagram" => "draw the diagram",
                        "picture" | "show" => "make a picture",
                        "video" => "make a clip",
                        "music" => "make the music",
                        "sound" => "make the sound",
                        "file" => "save the file",
                        _ => "do it in the app",
                    };
                    notes.push(format!("Bob didn't {didnt} you asked for. Ask again, or put it another way."));
                }
            }
        }
    }
    // 2b. Several things asked in one message.
    if nudges.is_empty() && !v.steps_asked.is_empty() && !test(r"\?\s*$", "", &said) {
        let n = steps_nudge(v.steps_asked, actions, who);
        if !n.is_empty() {
            push(&mut nudges, &mut groups, n, &[]);
        }
    }
    // 2c. A file asked for by name must be read this turn.
    let named = file_asked(v.turn_text);
    const READS_FILE: &[&str] = &["read_file", "office_read", "inspect_file", "find_in_documents", "search_files", "query_data", "compare_files", "read_spreadsheet"];
    if nudges.is_empty() && !named.is_empty() && !test(r"\?\s*$", "", &said) && (v.usable)("read_file") && !actions.iter().any(|a| READS_FILE.contains(&a.name.as_str()) && (a.ok_run() || serde_json::to_string(&a.args).unwrap_or_default().to_lowercase().contains(&named.to_lowercase()))) {
        push(&mut nudges, &mut groups, format!("{who} asked about the file {named}, but nothing read it this turn. You can read files by name: call read_file now with just the name, path \"{named}\", and it looks in every folder you may read. Don't say it's restricted or missing until read_file says so. Then answer from what it says; what an earlier message in this chat said about it doesn't count."), &["documents".into()]);
    }
    // 2d. The real-jobs checks.
    if v.tool_help && !v.nudged {
        let more = answer_checks(v, &said, &nudges.join(" "));
        for (kind, nudge, gs, claim) in more.into_iter().take(2) {
            if kind == "mail_route" {
                return Some(Verdict { nudge: Some("unported: mail".into()), ..Default::default() });
            }
            push(&mut nudges, &mut groups, nudge, &gs);
            if claim && claims.is_empty() {
                notes.push("Bob said something was done that the app couldn't see happen; he was asked to check.".into());
            }
        }
    }
    // 3. The claims' nudge.
    if !claims.is_empty() {
        let what: Vec<&str> = claims.iter().map(|c| match *c {
            "picture" => "a picture",
            "clip" => "a clip",
            "sound" => "a sound",
            "file" => "a saved file",
            _ => "an app step",
        }).collect();
        let gs: Vec<String> = if claims.iter().any(|c| ["picture", "clip", "sound"].contains(c)) { vec!["pictures".into()] } else if claims.contains(&"app") { vec!["apps".into()] } else { vec!["documents".into()] };
        push(&mut nudges, &mut groups, format!("You said you made or did {}, but nothing did that this turn (the app checked). Never claim it. If it should be done, call the right tool now; if you can't, say plainly that it wasn't done and why.", what.join(" and ")), &gs);
    }
    if !missing.is_empty() {
        push(&mut nudges, &mut groups, format!("You said a file is saved at {}, but there is no file there (the app checked). Save it for real with write_file, or say it wasn't saved.", missing.join(", ")), &["documents".into()]);
    }
    if !correction.is_empty() {
        notes.insert(0, correction.clone());
    }
    let dedup = |notes: &[String]| {
        let mut u: Vec<String> = Vec::new();
        for n in notes {
            if !u.contains(n) {
                u.push(n.clone());
            }
        }
        u.truncate(3);
        u.join(" ")
    };
    // 4. Never an empty bubble.
    if said.is_empty() {
        let done: Vec<&Action> = actions.iter().filter(|a| a.ok_run() && is_doing(&a.name) && !a.info).collect();
        if v.outputs > 0 {
            return if notes.is_empty() { None } else { Some(Verdict { note: Some(dedup(&notes)), ..Default::default() }) };
        }
        if !done.is_empty() {
            let mut what: Vec<String> = Vec::new();
            for a in &done {
                let p = past_step(a);
                if !what.contains(&p) {
                    what.push(p);
                }
            }
            let mut parts = vec![format!("Done: {}.", what.join("; "))];
            parts.extend(notes.iter().cloned());
            return Some(Verdict { note: Some(parts.join(" ")), ..Default::default() });
        }
        if !v.nudged && nudges.is_empty() {
            let gs: Vec<String> = match v.expect.map(|e| e.kind.as_str()) {
                Some("diagram") => vec!["diagrams".into()],
                Some("picture" | "show" | "video" | "music" | "sound") => vec!["pictures".into()],
                Some("file") => vec!["documents".into()],
                Some("app") => vec!["apps".into()],
                _ => vec![],
            };
            push(&mut nudges, &mut groups, "Your last reply was empty. Do what was asked: call the right tool now, or answer in words.".into(), &gs);
        }
        if v.nudged && notes.is_empty() {
            notes.push("Bob didn't answer that one. Send it again, or put it another way.".into());
        }
    }
    let strike = !correction.is_empty();
    if !nudges.is_empty() && !v.nudged {
        return Some(Verdict { nudge: Some(nudges.join(" ")), groups, note: (!correction.is_empty()).then(|| correction.clone()), strike });
    }
    if notes.is_empty() {
        None
    } else {
        Some(Verdict { note: Some(dedup(&notes)), strike, ..Default::default() })
    }
}

// ---- the repeat and progress guards (brain.js, loop-guard.js, loop-help.js) ---------------------------------------

/// brain-words.js callKey: name|JSON of the arguments.
pub fn call_key(name: &str, args: &Value) -> String {
    let a = match args {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::String(s.clone())),
        Value::Null => json!({}),
        v => v.clone(),
    };
    format!("{name}|{}", serde_json::to_string(&norm_args(&a)).unwrap_or_default())
}

/// Bob PR 489 (Milestone 8, brain-words.js normArgs): the repeat guard keys on the whole call, with keys in order and
/// spaces folded, so three different scripts run with one program are three keys, while three identical calls (any
/// key order or spacing) are one key and stop on the third.
pub fn norm_args(a: &Value) -> Value {
    match a {
        Value::Array(x) => Value::Array(x.iter().map(norm_args).collect()),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            Value::Object(keys.into_iter().map(|k| (k.clone(), norm_args(&o[k]))).collect())
        }
        Value::String(s) => Value::String(s.split_whitespace().collect::<Vec<_>>().join(" ")),
        v => v.clone(),
    }
}

/// loop-help.js nearKey: "moon size" and "size of the moon?" are the same search.
pub fn near_key(name: &str, args: &Value) -> Option<String> {
    if !["web_search", "search_files", "find_in_documents"].contains(&name) {
        return None;
    }
    let a = match args {
        Value::String(s) => serde_json::from_str(s).unwrap_or(json!({})),
        v => v.clone(),
    };
    let q = a.get("query").filter(|v| !v.is_null()).or_else(|| a.get("text").filter(|v| !v.is_null())).or_else(|| a.get("words").filter(|v| !v.is_null()));
    let q = q.map(|v| jsx::string(Some(v))).unwrap_or_default().to_lowercase();
    let q = replace(r"[^a-z0-9 ]+", "g", &replace(r"['’]s\b", "g", &q, ""), " ");
    const STOP: &[&str] = &["the", "a", "an", "of", "in", "on", "for", "to", "and", "or", "is", "are", "what", "whats", "how", "who", "when", "where", "which", "does", "do", "about", "me", "please", "find", "search", "tell"];
    let mut w: Vec<&str> = Vec::new();
    for x in q.split_whitespace() {
        if !STOP.contains(&x) && !w.contains(&x) {
            w.push(x);
        }
    }
    if w.is_empty() {
        return None;
    }
    w.sort();
    let mut rest = a.as_object().cloned().unwrap_or_default();
    for k in ["query", "text", "words"] {
        rest.remove(k);
    }
    Some(format!("{name}~{}|{}", w.join(" "), serde_json::to_string(&Value::Object(rest)).unwrap_or_default()))
}

/// loop-guard.js isRefusal.
pub fn is_refusal(text: &str) -> bool {
    test(r#"is never run by Bob|That command is refused|The script .* is refused|"Don't send anything out" is on|isn't run while "Don't send anything out"|keys or passwords|is read-only|read-only project|Recycle Bin only|never types into password fields|Hands are stopped|Hands are off|Hand is off|own settings|is off-limits|outside the folders|I'm not allowed to (?:look|read|write|edit)"#, "i", text)
}

/// loop-guard.js Progress.
#[derive(Debug, Default, Clone)]
pub struct Progress {
    seen: HashSet<String>,
    by_key: HashMap<String, HashSet<String>>,
    pub trail: Vec<String>,
    pub stale: usize,
    pub errors: usize,
    pub refused: usize,
}

/// loop-guard.js resultHash: the words, case and spacing aside (the first 8,000 characters).
fn result_hash(text: &str) -> String {
    let t = jsx::slice(&trim(&replace(r"\s+", "g", text, " ")).to_lowercase(), 8000);
    t
}

impl Progress {
    pub fn refusal(&mut self, text: &str) -> usize {
        self.refused = if is_refusal(text) { self.refused + 1 } else { 0 };
        self.refused
    }
    /// "new", "same" or "old".
    pub fn record(&mut self, key: &str, text: &str) -> &'static str {
        let h = result_hash(text);
        self.trail.push(format!("{key}#{}", short_hash(&h)));
        let mine = self.by_key.entry(key.to_string()).or_default();
        let was = if mine.contains(&h) {
            "same"
        } else if self.seen.contains(&h) {
            "old"
        } else {
            "new"
        };
        mine.insert(h.clone());
        self.seen.insert(h);
        was
    }
    /// The call's result is no longer in view: running it again isn't a repeat.
    pub fn forget(&mut self, key: &str) {
        self.by_key.remove(key);
    }
    pub fn skipped(&mut self, key: &str) {
        self.trail.push(format!("{key}#skip"));
    }
    /// The end of a round: "errors", "refused", "cycle", "stale" or "".
    pub fn round(&mut self, ran: usize, fresh: usize, failed: usize) -> &'static str {
        self.stale = if fresh > 0 { 0 } else { self.stale + 1 };
        if ran > 0 {
            self.errors = if failed == ran { self.errors + 1 } else { 0 };
        }
        if self.errors >= 6 {
            return "errors";
        }
        if self.refused >= 3 {
            return "refused";
        }
        if find_cycle(&self.trail) > 0 {
            return "cycle";
        }
        if self.stale >= 5 {
            return "stale";
        }
        ""
    }
}

/// A short stand-in for sha1(...).slice(0, 16): only equality matters in the trail.
fn short_hash(h: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut s = std::collections::hash_map::DefaultHasher::new();
    h.hash(&mut s);
    format!("{:016x}", s.finish())
}

/// loop-guard.js findCycle.
pub fn find_cycle(trail: &[String]) -> usize {
    for p in [2, 3, 4] {
        if trail.len() < 2 * p {
            continue;
        }
        let a = &trail[trail.len() - 2 * p..trail.len() - p];
        let b = &trail[trail.len() - p..];
        let uniq: HashSet<&String> = b.iter().collect();
        if uniq.len() < 2 {
            continue;
        }
        if a == b {
            return p;
        }
    }
    0
}

/// loop-guard.js WRAP_NOTES.
pub fn wrap_note(why: &str, who: &str) -> String {
    match why {
        "stale" => format!("The last 5 rounds of tools found nothing new. No more tool calls: tell {who} what you found and what you couldn't."),
        "cycle" => format!("You are going back and forth between the same calls with the same results. No more tool calls: tell {who} what you have and where it's stuck."),
        "errors" => format!("Every tool call failed 6 rounds in a row. No more tool calls: tell {who} plainly what failed and why."),
        "calls" => format!("This turn has used the most tool calls one turn may. No more tool calls: tell {who} what's done and what isn't."),
        "refused" => format!("The last 3 calls were refused (off-limits). No more tool calls: answer {who} from what's in the chat, a pasted file included, and say what you couldn't reach."),
        _ => String::new(),
    }
}

/// loop-guard.js LOUD_LINES.
pub fn loud_line(why: &str) -> &'static str {
    match why {
        "stale" => "(I stopped using tools: 5 rounds in a row found nothing new. Here's what I have.)",
        "cycle" => "(I stopped using tools: I was going back and forth between the same steps. Here's what I have.)",
        "errors" => "(I stopped using tools: every call failed 6 rounds in a row. Here's what went wrong.)",
        "refused" => "(I stopped looking: 3 places in a row were off-limits to me. Here's what I have.)",
        "calls" => "(I stopped using tools: this turn used the most tool calls one turn may. Here's what I have.)",
        _ => "",
    }
}

/// loop-guard.js droppedNote.
pub fn dropped_note(calls: &[Value], max: usize) -> String {
    let mut names: Vec<String> = Vec::new();
    for c in calls {
        let n = c.pointer("/function/name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("a tool").to_string();
        if !names.contains(&n) {
            names.push(n);
        }
    }
    format!("(Not run: {} more call{} in that reply, past the {max} one reply may run: {}. Call again any you still need.)", calls.len(), if calls.len() == 1 { "" } else { "s" }, names.join(", "))
}

/// The turn's plain record for the ending (brain.js trailOf).
#[derive(Debug, Default, Clone)]
pub struct TrailSay {
    pub done: Vec<String>,
    pub failed: Vec<String>,
    pub looked: usize,
}

/// loop-guard.js outOfStepsLine.
pub fn out_of_steps_line(t: &TrailSay, lead: &str) -> String {
    let clip = |s: &str, n: usize| {
        let t = trim(&replace(r"\s+", "g", s, " ")).to_string();
        if len(&t) > n {
            format!("{}…", jsx::slice(&t, n - 1))
        } else {
            t
        }
    };
    let uniq = |v: &[String], keep: usize| {
        let mut u: Vec<String> = Vec::new();
        for x in v.iter().map(|x| clip(x, 80)).filter(|x| !x.is_empty()) {
            if !u.contains(&x) {
                u.push(x);
            }
        }
        let n = u.len();
        u[n.saturating_sub(keep)..].to_vec()
    };
    let (d, f) = (uniq(&t.done, 4), uniq(&t.failed, 3));
    let mut parts = Vec::new();
    if !d.is_empty() {
        parts.push(format!("Done: {}.", d.join("; ")));
    }
    if !f.is_empty() {
        parts.push(format!("Didn't work: {}.", f.join("; ")));
    }
    if d.is_empty() && f.is_empty() {
        parts.push(if t.looked > 0 { format!("I looked {} but changed nothing yet.", if t.looked == 1 { "once".to_string() } else { format!("{} times", t.looked) }) } else { "Nothing was changed yet.".into() });
    }
    format!("({lead} {} Ask me to carry on, or say it another way.)", parts.join(" "))
}

// ---- what goes into a call (loop-help.js fixCalls, checkArgs) ------------------------------------------------------

fn type_of(p: &Value) -> String {
    match p.get("type") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).find(|t| *t != "null").unwrap_or("").to_string(),
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => {
            if p.get("enum").is_some() {
                "string".into()
            } else {
                String::new()
            }
        }
    }
}

fn squash_key(k: &str) -> String {
    k.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

const ALIASES: &[(&str, &[&str])] = &[
    ("path", &["file", "filename", "file_name", "filepath", "file_path", "folder", "dir", "directory", "location"]),
    ("query", &["q", "search", "search_query", "searchterm", "search_term", "term", "terms", "keywords", "question", "text"]),
    ("url", &["link", "href", "website", "site", "page", "address", "uri"]),
    ("prompt", &["description", "text", "image_prompt", "input"]),
    ("content", &["text", "body", "contents", "data", "item", "todo", "task", "line"]),
    ("time", &["at", "when", "datetime", "date_time", "due", "due_at", "remind_at", "date"]),
    ("fact", &["memory", "text", "note"]),
    ("text", &["note", "content", "message", "body", "reminder", "title", "what", "task"]),
    ("find", &["old", "old_text", "search", "from"]),
    ("replace", &["new", "new_text", "with", "to", "replacement"]),
    ("group", &["name", "tools", "category"]),
    ("command", &["cmd", "shell", "run"]),
];
const ENUM_WORDS: &[(&str, &[&str])] = &[
    ("add", &["set", "create", "new", "make", "append", "put", "schedule", "insert"]),
    ("cancel", &["remove", "delete", "clear", "unset", "stop"]),
    ("done", &["complete", "completed", "finish", "finished", "tick", "tickoff", "checkoff", "markdone", "remove", "delete", "cross", "crossoff"]),
    ("list", &["show", "get", "view", "all", "see", "check"]),
    ("read", &["show", "get", "view", "list", "see", "open", "check"]),
    ("write", &["save", "update", "replace", "rewrite", "overwrite"]),
];

/// loop-help.js coerce: (value, fixed, bad).
fn coerce(v: &Value, p: &Value) -> (Value, bool, Option<String>) {
    let t = type_of(p);
    if t == "string" && !v.is_string() {
        if v.is_number() || v.is_boolean() {
            return (json!(jsx::string(Some(v))), true, None);
        }
        if let Some(a) = v.as_array().filter(|a| a.iter().all(Value::is_string)) {
            return (json!(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")), true, None);
        }
    }
    if (t == "number" || t == "integer") && v.as_str().is_some_and(|s| test(r"^\s*-?\d+(?:\.\d+)?\s*$", "", s)) {
        let n: f64 = trim(v.as_str().unwrap()).parse().unwrap_or(0.0);
        return (super::request::js_number(if t == "integer" { n.round() } else { n }), true, None);
    }
    if t == "integer" && v.as_f64().is_some_and(|n| n.fract() != 0.0) {
        return (super::request::js_number(v.as_f64().unwrap().round()), true, None);
    }
    if t == "boolean" && v.as_str().is_some_and(|s| test(r"^(true|yes|on|1|false|no|off|0)$", "i", trim(s))) {
        return (json!(test(r"^(true|yes|on|1)$", "i", trim(v.as_str().unwrap()))), true, None);
    }
    if t == "array" && !v.is_array() {
        if let Some(s) = v.as_str() {
            let j = if trim(s).starts_with('[') { serde_json::from_str::<Value>(s).ok().filter(Value::is_array) } else { None };
            return (j.unwrap_or_else(|| json!(split_re(r"\s*[,\n]\s*", "", s).into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>())), true, None);
        }
        return (json!([v]), true, None);
    }
    if let Some(en) = p.get("enum").and_then(Value::as_array).filter(|e| !e.is_empty()) {
        if !en.iter().any(|e| jsx::string(Some(e)).contains("{{")) && !en.contains(v) {
            if let Some(s) = v.as_str() {
                let w = trim(s).to_lowercase();
                let ws = squash_key(&w);
                let hit: Vec<&Value> = en.iter().filter(|e| jsx::string(Some(e)).to_lowercase() == w).collect();
                let near: Vec<&Value> = if !hit.is_empty() { hit } else { en.iter().filter(|e| { let e = jsx::string(Some(e)).to_lowercase(); e.starts_with(&w) || w.starts_with(&e) }).collect() };
                if near.len() == 1 {
                    return (near[0].clone(), true, None);
                }
                if let Some(word) = en.iter().find(|e| ENUM_WORDS.iter().find(|x| x.0 == jsx::string(Some(e))).is_some_and(|x| x.1.iter().any(|y| *y == w || *y == ws))) {
                    return (word.clone(), true, None);
                }
                return (v.clone(), false, Some(format!("must be one of {}", en.iter().map(|e| serde_json::to_string(e).unwrap()).collect::<Vec<_>>().join(", "))));
            }
        }
    }
    (v.clone(), false, None)
}

fn describe_prop(p: &Value) -> String {
    let t = type_of(p);
    let t = if t.is_empty() { "a value".to_string() } else { t };
    let d = p.get("description").and_then(Value::as_str).unwrap_or("");
    let what = jsx::slice(split_re(r"(?<=\.)\s", "", d).first().map(String::as_str).unwrap_or(""), 90);
    if what.is_empty() {
        t
    } else {
        format!("{t}: {what}")
    }
}

/// loop-help.js checkArgs on arguments already read as JSON: (args, what was fixed, problems).
pub fn check_args(params: &Value, input: &Value) -> (Value, Vec<String>, Vec<String>) {
    let props = params.get("properties").and_then(Value::as_object).cloned().unwrap_or_default();
    let required: Vec<String> = params.get("required").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|k| props.contains_key(*k)).map(str::to_string).collect()).unwrap_or_default();
    let mut fixed: Vec<String> = Vec::new();
    let mut problems = Vec::new();
    let mut args = input.as_object().cloned().unwrap_or_default();
    for wrap in ["arguments", "parameters", "args", "input"] {
        if !props.contains_key(wrap) && args.len() == 1 && args.get(wrap).is_some_and(Value::is_object) {
            args = args[wrap].as_object().cloned().unwrap();
            fixed.push(format!("unwrapped {wrap}"));
        }
    }
    let known: Vec<String> = props.keys().cloned().collect();
    if !known.is_empty() {
        let keys: Vec<String> = args.keys().cloned().collect();
        for k in keys {
            if props.contains_key(&k) {
                continue;
            }
            let alias_of = |n: &String| ALIASES.iter().find(|a| a.0 == n).is_some_and(|a| a.1.contains(&k.to_lowercase().as_str()));
            let same = known.iter().find(|n| squash_key(n) == squash_key(&k) && !args.contains_key(*n)).cloned();
            let alias = same.or_else(|| known.iter().find(|n| alias_of(n) && !args.contains_key(*n) && required.contains(n)).cloned()).or_else(|| known.iter().find(|n| alias_of(n) && !args.contains_key(*n)).cloned());
            if let Some(a) = alias {
                let v = args.remove(&k).unwrap();
                fixed.push(format!("{k} → {a}"));
                args.insert(a, v);
            }
        }
    }
    let keys: Vec<String> = args.keys().cloned().collect();
    for k in keys {
        let Some(p) = props.get(&k) else { continue };
        let (v, f, bad) = coerce(&args[&k], p);
        if f {
            args.insert(k.clone(), v);
            fixed.push(format!("{k} as {}", type_of(p)));
        }
        if let Some(b) = bad {
            problems.push(format!("{k} {b}"));
        }
    }
    for k in &required {
        let v = args.get(k);
        if v.is_none() || v == Some(&Value::Null) || v.and_then(Value::as_str).is_some_and(|s| trim(s).is_empty()) {
            problems.push(format!("{k} is missing ({})", describe_prop(&props[k])));
        }
    }
    (Value::Object(args), fixed, problems)
}

/// loop-help.js exampleCall.
pub fn example_call(name: &str, params: &Value) -> String {
    let props = params.get("properties").and_then(Value::as_object).cloned().unwrap_or_default();
    let req: Vec<String> = match params.get("required").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        Some(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        None => props.keys().take(2).cloned().collect(),
    };
    let mut ex = serde_json::Map::new();
    for k in req {
        let p = props.get(&k).cloned().unwrap_or(json!({}));
        let t = type_of(&p);
        let v = match p.get("enum").and_then(Value::as_array).filter(|e| !e.is_empty()) {
            Some(e) => e[0].clone(),
            None => match t.as_str() {
                "number" | "integer" => json!(1),
                "boolean" => json!(true),
                "array" => json!(["..."]),
                "object" => json!({}),
                _ => json!("..."),
            },
        };
        ex.insert(k, v);
    }
    format!("{name}({})", serde_json::to_string(&Value::Object(ex)).unwrap())
}

/// loop-help.js bounceText.
pub fn bounce_text(name: &str, problems: &[String], args: &Value, example: &str) -> String {
    let sent = jsx::slice(&serde_json::to_string(args).unwrap_or_default(), 200);
    format!("(Not run: {name} {}. You sent {sent}. Call {name} again with that fixed{}.)", problems.join("; "), if example.is_empty() { String::new() } else { format!(", like {example}") })
}

/// loop-help.js fixCalls for calls whose names are Bob's tools (`schema` gives a tool's parameters, None when Bob has
/// no such tool; a misspelt or other-named tool is refused by the caller). Sets "bounce" on a call that can't run as it
/// is and mends its arguments in place.
pub fn fix_calls(calls: &mut [Value], schema: &dyn Fn(&str) -> Option<Value>, names: &[String], bounced: &mut HashMap<String, usize>) -> Result<(), String> {
    for call in calls.iter_mut() {
        // Item 210: a call cut off at the length limit never runs; one line goes back.
        if call.as_object_mut().and_then(|o| o.remove("cut")).is_some() {
            call["bounce"] = json!(cut_call(call.pointer("/function/name").and_then(Value::as_str).unwrap_or("")));
        }
        if call.get("bounce").is_some() {
            continue;
        }
        let name = call.pointer("/function/name").and_then(Value::as_str).unwrap_or("").to_string();
        let mut trimmed = trim(&name).to_string();
        if trimmed != name {
            call["function"]["name"] = json!(trimmed);
        }
        // TOOL_ALIASES: another agent's name for one of these tools runs that tool, its inputs put in its shape.
        if schema(&trimmed).is_none() {
            if let Some((to, args)) = alias_call(&trimmed, call.pointer("/function/arguments").unwrap_or(&Value::Null)) {
                if schema(to).is_some() {
                    call["function"]["name"] = json!(to);
                    call["function"]["arguments"] = args;
                    call["fixed"] = json!([format!("{trimmed} → {to}")]);
                    trimmed = to.to_string();
                }
            }
        }
        if schema(&trimmed).is_none() {
            let near = near_name(&trimmed, names);
            // A call that's only spelled wrong ("Read_File", "readfile") just runs; anything else gets the near name back.
            match near {
                Some(n) if squash_key(n) == squash_key(&trimmed) && schema(n).is_some() => {
                    call["fixed"] = json!([format!("{trimmed} → {n}")]);
                    call["function"]["name"] = json!(n);
                    trimmed = n.to_string();
                }
                // One of the app's own tools that can't be used now: naming it again as a suggestion would send the model round.
                Some(n) if squash_key(n) == squash_key(&trimmed) => {
                    let why = if n == "lookup" { "there is nothing in the library to look up yet".to_string() } else { format!("{n} isn't available here") };
                    call["bounce"] = json!(format!("(Not run: {why}. Use one of the tools you were given.)"));
                    continue;
                }
                _ => {
                    let shown = if trimmed.is_empty() { "(no name)" } else { trimmed.as_str() };
                    call["bounce"] = json!(format!("(Not run: there's no tool called {shown}.{} Use one of the tools you were given.)", near.map(|n| format!(" Did you mean {n}?")).unwrap_or_default()));
                    continue;
                }
            }
        }
        let Some(params) = schema(&trimmed) else { return Err(format!("a call to {trimmed}, which isn't one of Bob's tools here")) };
        let Some(params) = params.get("parameters").cloned().filter(|p| !p.is_null()) else { continue };
        let raw = call.pointer("/function/arguments").cloned().unwrap_or(json!({}));
        let (args, fixed, problems) = check_args(&params, &raw);
        if !problems.is_empty() {
            let n = bounced.get(&trimmed).copied().unwrap_or(0) + 1;
            bounced.insert(trimmed.clone(), n);
            let example = if n >= 2 { example_call(&trimmed, &params) } else { String::new() };
            call["bounce"] = json!(bounce_text(&trimmed, &problems, &args, &example));
        } else if !fixed.is_empty() {
            let mut all: Vec<Value> = call.get("fixed").and_then(Value::as_array).cloned().unwrap_or_default();
            all.extend(fixed.into_iter().map(Value::from));
            call["fixed"] = Value::Array(all);
        }
        call["function"]["arguments"] = args;
    }
    Ok(())
}

/// hang-guard.js REPEAT_REPLY_NOTE: under a reply stopped for writing the same words over and over (stream.rs
/// repeating), in Lightsmith's words.
pub const REPEAT_REPLY_NOTE: &str = "This answer kept repeating the same words, so it was stopped there. Ask again, or try a larger model.";
/// llamacpp.js chatOnce: the note with which thinking that went round in circles is asked again, thinking off.
pub const THINK_LOOP_NOTE: &str = "Your thinking was going round in circles. Answer now, using what you have worked out so far.";
/// hang-guard.js CUT_REPLY_NOTE: under a reply that stopped at the length limit (never sent to the brain).
pub const CUT_REPLY_NOTE: &str = "This answer hit the length limit and stopped there. Say \"go on\" for the rest.";

/// hang-guard.js CUT_CALL.
pub fn cut_call(name: &str) -> String {
    format!("(Not run: your reply hit the length limit and this {} call was cut off part way. Send it again, shorter; split big text into smaller pieces.)", if name.is_empty() { "tool" } else { name })
}

/// loop-help.js repairJson: broken JSON the way small brains write it (code fences, a stray comma, single quotes, keys
/// with no quotes, Python's True/False/None, a real line break inside a string, text around it, a missing closing
/// brace). An object, or None.
pub fn repair_json(raw: &str) -> Option<Value> {
    let try_parse = |t: &str| serde_json::from_str::<Value>(t).ok().filter(Value::is_object);
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return Some(json!({}));
    }
    if let Some(o) = try_parse(&s) {
        return Some(o);
    }
    s = replace(r"^```(?:json|javascript|js)?\s*", "i", &s, "");
    s = trim(&replace(r"```\s*$", "", &s, "")).to_string();
    let (a, b) = (s.find('{'), s.rfind('}'));
    match (a, b) {
        (Some(a), Some(b)) if b > a => s = s[a..=b].to_string(),
        (Some(a), _) => s = format!("{}}}", &s[a..]),
        _ => {}
    }
    if let Some(o) = try_parse(&s) {
        return Some(o);
    }
    let mut out = String::new();
    let (mut in_str, mut quote, mut esc) = (false, '"', false);
    for ch in s.chars() {
        if in_str {
            if esc {
                out.push(ch);
                esc = false;
                continue;
            }
            match ch {
                '\\' => {
                    out.push(ch);
                    esc = true;
                }
                c if c == quote => {
                    in_str = false;
                    out.push('"');
                }
                '\n' => out.push_str("\\n"),
                '\r' => {}
                '\t' => out.push_str("\\t"),
                '"' if quote == '\'' => out.push_str("\\\""),
                c => out.push(c),
            }
        } else if ch == '"' || ch == '\'' {
            in_str = true;
            quote = ch;
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    if in_str {
        out.push('"');
    }
    let mut s = replace_js(r"([{,]\s*)([A-Za-z_][\w-]*)\s*:", "g", &out, "$1\"$2\":");
    s = replace(r":\s*True\b", "g", &s, ": true");
    s = replace(r":\s*False\b", "g", &s, ": false");
    s = replace(r":\s*None\b", "g", &s, ": null");
    s = replace_js(r",\s*([}\]])", "g", &s, "$1");
    let opens = s.chars().filter(|c| *c == '{' || *c == '[').count();
    let closes = s.chars().filter(|c| *c == '}' || *c == ']').count();
    if opens > closes {
        s.push_str(&"}".repeat(opens - closes));
    }
    try_parse(&s)
}

fn lev(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// loop-help.js nearName: the closest real tool name for one that doesn't exist ("readfile", "search_web").
pub fn near_name<'a>(name: &str, names: &'a [String]) -> Option<&'a str> {
    let n = squash_key(name);
    if n.is_empty() {
        return None;
    }
    if let Some(x) = names.iter().find(|x| squash_key(x) == n) {
        return Some(x);
    }
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() > 2).collect();
    let nc: Vec<char> = n.chars().collect();
    let (mut best, mut score) = (None, 0.0f64);
    for x in names {
        let xs: Vec<char> = squash_key(x).chars().collect();
        let mut s = 1.0 - lev(&nc, &xs) as f64 / nc.len().max(xs.len()) as f64;
        let xl = x.to_lowercase();
        let xw: Vec<&str> = xl.split('_').collect();
        let shared = words.iter().filter(|w| xw.iter().any(|y| y == *w || y.starts_with(**w) || w.starts_with(*y))).count();
        if !words.is_empty() {
            s = s.max(shared as f64 / words.len().max(xw.len()) as f64);
        }
        if s > score {
            score = s;
            best = Some(x.as_str());
        }
    }
    if score >= 0.6 {
        best
    } else {
        None
    }
}

/// loop-help.js TOOL_ALIASES: names other agents use for these tools (Qwen's coding agent: read_file, write_file,
/// replace, list_directory, web_fetch, grep_search), with the inputs put in this tool's shape.
pub fn alias_call(name: &str, raw: &Value) -> Option<(&'static str, Value)> {
    let a = match raw {
        Value::String(t) => repair_json(t).unwrap_or_else(|| json!({})),
        Value::Object(_) => raw.clone(),
        _ => json!({}),
    };
    let get = |keys: &[&str]| keys.iter().find_map(|k| a.get(*k).filter(|v| !v.is_null()).cloned());
    Some(match name.to_lowercase().as_str() {
        "run_program" | "run_shell_command" | "execute_command" => {
            if a.get("cmd").is_some() {
                ("run_command", a)
            } else {
                let line = get(&["command", "program"]).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let parts: Vec<String> = all(r#""[^"]*"|'[^']*'|\S+"#, "g", &line).into_iter().filter_map(|m| m[0].clone().map(|x| x.1)).map(|x| replace_js(r#"^(["'])([\s\S]*)\1$"#, "", &x, "$2")).collect();
                let mut o = a.clone();
                o["cmd"] = json!(parts.first().cloned().unwrap_or_default());
                if o.get("args").is_none() {
                    o["args"] = json!(parts.iter().skip(1).collect::<Vec<_>>());
                }
                ("run_command", o)
            }
        }
        "read_dir" | "list_directory" => ("list_folder", a),
        "move_files" | "move_file" => {
            let paths = match get(&["paths", "source", "sources", "from"]) {
                Some(Value::Array(v)) => v,
                Some(v) => vec![v],
                None => Vec::new(),
            };
            ("file_hands", json!({ "action": "move", "paths": paths, "to": get(&["to", "destination", "dest"]).unwrap_or(Value::Null) }))
        }
        "read_text_file" => ("read_file", a),
        "write_to_file" => ("write_file", a),
        "replace" => ("edit_file", json!({ "path": get(&["path", "file_path"]), "find": get(&["find", "old_string"]), "replace": get(&["replace", "new_string"]) })),
        "web_fetch" => ("fetch_page", a),
        "grep_search" => ("search_files", a),
        "open_application" => ("open_app", a),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_that_says_it_doesnt_know_is_told_from_one_that_answers() {
        for t in [
            "I don't know who that is.", "I’m not familiar with the Osk inn.", "I am not aware of a prize by that name.", "I couldn't find anything on it.", "I don't have any information about the Zintel 400.",
            "There is no widely available information about Mount Orrendal.", "The Pellworth Prize does not appear to be a known award.", "I need more specific information to answer this.", "Could you clarify which town you mean?", "It may be fictional.",
        ] {
            assert!(says_unknown(t), "{t}");
        }
        for t in ["The Osk inn has 58 rooms.", "Paris is the capital of France.", "Rain knows no hurry.", "I can't open that file.", "Nobody knows who built it, but it dates from 1200.", "I know a good one: boil it for six minutes.", "Let me know if you want more detail."] {
            assert!(!says_unknown(t), "{t}");
        }
    }

    #[test]
    fn broken_call_json_is_mended_where_that_is_sure() {
        assert_eq!(repair_json(r#"{"path": "a.txt"}"#), Some(json!({ "path": "a.txt" })));
        assert_eq!(repair_json("```json\n{path: 'a.txt', big: True,}\n```"), Some(json!({ "path": "a.txt", "big": true })));
        assert_eq!(repair_json("{\"text\": \"line one\nline two\""), Some(json!({ "text": "line one\nline two" })));
        assert_eq!(repair_json("   "), Some(json!({})));
        assert_eq!(repair_json("no json here"), None);
    }

    #[test]
    fn a_wrong_tool_name_runs_the_right_tool_or_goes_back() {
        let names: Vec<String> = ["read_file", "list_folder", "web_search", "edit_file", "fetch_page"].iter().map(|s| s.to_string()).collect();
        assert_eq!(near_name("Read_File", &names), Some("read_file"));
        assert_eq!(near_name("search_web", &names), Some("web_search"));
        assert_eq!(near_name("bake_cake", &names), None);
        let schema = |n: &str| names.iter().any(|x| x == n).then(|| json!({ "name": n, "parameters": { "type": "object", "properties": { "path": { "type": "string" }, "find": { "type": "string" }, "replace": { "type": "string" } } } }));
        let mut calls = vec![
            json!({ "id": "a", "function": { "name": "readfile", "arguments": { "path": "x" } } }),
            json!({ "id": "b", "function": { "name": "replace", "arguments": { "file_path": "x", "old_string": "1", "new_string": "2" } } }),
            json!({ "id": "c", "function": { "name": "bake_cake", "arguments": {} } }),
            json!({ "id": "d", "function": { "name": "edit_file", "arguments": { "path": "x" } }, "cut": true }),
        ];
        fix_calls(&mut calls, &schema, &names, &mut HashMap::new()).unwrap();
        assert_eq!(calls[0]["function"]["name"], "read_file");
        assert!(calls[0].get("bounce").is_none());
        assert_eq!(calls[1]["function"]["name"], "edit_file");
        assert_eq!(calls[1]["function"]["arguments"], json!({ "path": "x", "find": "1", "replace": "2" }));
        assert_eq!(calls[2]["bounce"], "(Not run: there's no tool called bake_cake. Use one of the tools you were given.)");
        assert!(calls[3]["bounce"].as_str().unwrap().contains("hit the length limit"));
        assert!(calls[3].get("cut").is_none());
        // A real tool that can't be used now isn't suggested in its own place.
        let known: Vec<String> = names.iter().cloned().chain(["lookup".to_string(), "run_code".to_string()]).collect();
        let mut calls: Vec<Value> = ["lookup", "run_code"].iter().map(|n| json!({ "id": n, "function": { "name": n, "arguments": {} } })).collect();
        fix_calls(&mut calls, &schema, &known, &mut HashMap::new()).unwrap();
        assert_eq!(calls[0]["bounce"], "(Not run: there is nothing in the library to look up yet. Use one of the tools you were given.)");
        assert_eq!(calls[1]["bounce"], "(Not run: run_code isn't available here. Use one of the tools you were given.)");
    }

    #[test]
    fn loop_key_is_the_whole_call() {
        // Bob PR 489's run-loop-key-test: different scripts differ; the same call in another order or spacing doesn't.
        let a = call_key("run_command", &json!({ "command": "node", "args": ["a.js"] }));
        let b = call_key("run_command", &json!({ "command": "node", "args": ["b.js"] }));
        let c = call_key("run_command", &json!({ "args": [" a.js "], "command": "node" }));
        assert_ne!(a, b);
        assert_eq!(a, c);
        assert_eq!(call_key("x", &json!("{\"b\": 1, \"a\": \"p  q\"}")), "x|{\"a\":\"p q\",\"b\":1}");
    }

    #[test]
    fn claims_and_nudges() {
        assert!(claims_pc_action("I've opened Notepad for you."));
        assert!(!claims_pc_action("I can open Notepad if you like."));
        assert!(claims_observation("I was just checking the system memory and the CPU load looks fine."));
        assert!(says_cant("I can't do that."));
        assert!(says_cant(""));
        assert!(promises_action("Let me check your notice board."));
        assert!(!promises_action("Want me to check your board?"));
        assert_eq!(error_hint("read_file", "Error: I'm not allowed to read /etc/x."), " (Hint: That place is off limits to you; don't try other ways into it. Say so and ask where to put it instead.)");
    }

    #[test]
    fn steps_asked() {
        assert_eq!(asked_steps("Read notes.txt and add the to-dos to my board"), vec!["Read notes.txt".to_string(), "add the to-dos to my board".to_string()]);
        assert!(asked_steps("What is on my notice board?").is_empty());
    }

    #[test]
    fn progress_rounds() {
        let mut p = Progress::default();
        p.record("a", "x");
        assert_eq!(p.round(1, 1, 0), "");
        for i in 0..5 {
            assert_eq!(p.record(&format!("k{i}"), "x"), "old");
            let r = p.round(1, 0, 0);
            assert_eq!(r, if i == 4 { "stale" } else { "" });
        }
    }
}
