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
    // brain-words.js realPcPrompt: Lightsmith has no make-believe workspace (handoffs issue 16, item 3).
    (" (only your Idle Process workspace is make-believe)", ""),
    // brain-prompting.js withLimits: "this computer", never "replicant matrix" (item 17).
    ("Not set up on this replicant matrix yet: ", "Not set up on this computer yet: "),
];

/// solo-effort.js PLAN_NOTE and PLAN_AGAIN (words.rs, generated from Bob 4ac3ae6) as Bob says them since #501: no cap
/// of 6 jobs in a Max plan. flow.rs applies these; [`TOOLS`] lists them for the parity tests.
pub const PLAN_NOTE_CAP: (&str, &str) = ("1 to 6 steps (a small ask is one step; a big one splits into small jobs)", "one step or more (a small ask is one step; a big one splits into as many small jobs as it needs)");
pub const PLAN_AGAIN_CAP: (&str, &str) = ("Write only a numbered list of 1 to 6 things you will do yourself", "Write only a numbered list of the things you will do yourself");

/// Pairs already changed in the source (web.rs, calc.rs, compare.rs, data.rs, flow.rs FACTS_ANNOUNCE, live.rs): (Bob's, Lightsmith's).
pub const TOOLS: &[(&str, &str)] = &[
    // hands_run.rs limits_line (Models issue 190): what a switched-off limit allows, not the limit's name.
    (" Limits Sam switched off: Recycle Bin only.", " Sam switched off limits, so these are allowed: deleting files for good, not only to the Recycle Bin."),
    // calc.rs date sums (Models issue 189): the calculator does dates, one sum at a time.
    ("Work out a sum exactly, or convert units. Use it for any arithmetic, money, percent or unit question instead of working it out yourself.", "Work out a sum exactly, count days with dates, or convert units. Use it for any arithmetic, money, percent, date or unit question instead of working it out yourself. One sum at a time."),
    ("\"round(22/7, 3)\". Leave out for a unit conversion.", "\"round(22/7, 3)\". Dates are written 2026-12-08: \"2026-12-08 + 21 days\", \"2027-01-27 - 2026-01-27\". Leave out for a unit conversion."),
    // run_tools.rs discord_mod: plain words for where Keep order is.
    ("Keep order is off. It's in Settings, Agents, Discord, Keep order.", "Keep order is off. It can be turned on in Settings, Connectors, Discord, Keep order."),
    // receipts.rs: the Receipt tracker's place in Lightsmith's Settings, and plain words.
    ("The spending sheet is off. It's in Settings, \u{1F5D3} Everyday helpers: \"Receipt tracker\".", "The spending sheet is off. It can be turned on in Settings, Everyday helpers, Receipt tracker."),
    ("Bob's locked box isn't open, so the sheet wasn't saved (it's never kept plain).", "The encrypted store isn't open, so the sheet wasn't saved (it is never kept unencrypted)."),
    ("Tell {{USER}} what you added, so they can fix it in Settings if you misread it.", "Tell the user what you added, so they can fix it in Settings if it was misread."),
    // hand-off-promise.js HAND_OFF_LINE (guards.rs hand_off_line): no hand sign, "this computer".
    ("\n\n\u{270B} Correction: I haven't done any of that", "\n\nCorrection: I haven't done any of that"),
    ("is off, so I have no way to do it on this replicant matrix. Press **Switch it on**", "is off, so I have no way to do it on this computer. Press **Switch it on**"),
    // setup-offer.js switchFor's place for held Hands (live.rs HANDS_STOP).
    ("the \u{270B} Hands switch on the chat page", "the Hands switch on the chat page"),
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
    ("Repeating reminders are off. They're in Settings, How Bob works, \u{1F9F0} More tools: \"Let reminders repeat\". Set a one-off one, and say so.", "Repeating reminders are off. They can be turned on in Settings, Tools, Repeating reminders. Set a one-off one, and say so."),
    ("Forgetting one memory line is off. It's in Settings, How Bob works, \u{1F9F0} More tools: \"Let Bob forget one memory\". Nothing was removed; say so.", "Forget a memory is off. It can be turned on in Settings, Tools, Forget a memory. Nothing was removed; say so."),
    // notes.js (Auto notes): the line the model ends its reply with carries no emoji (schema and tool result).
    ("end your reply with \"\u{1F4DD} Noted: ", "end your reply with \"Noted: "),
    ("Drawing charts from data is off. It's in Settings, How Bob works, \u{1F9F0} More tools: \"Let Bob draw charts from data\".", "Charts are off. They can be turned on in Settings, Tools, Charts."),
    ("Only the search words and page addresses leave your replicant matrix (your computer).", "Only search terms and page addresses leave this computer."),
    // The 14 chat tools ported on 22 Dec 2026 (api_call.rs, spell.rs, passwords.rs, meeting.rs, picture_text.rs,
    // sandbox_tool.rs, refs.rs): plain words, and where each switch is in Lightsmith.
    ("Bob wants to POST to ", "Send a POST request to "),
    ("(Settings, How Bob works, \u{1F9F0} More tools: Get the word list)", "(Settings, Tools, Spelling word list)"),
    // The same, as the on-track note cuts it.
    ("(Settings, How Bob works, \u{1F9F0} More tools: \u{2026}", "(Settings, Tools, Spelling word list), so\u{2026}"),
    ("I can't find a picture called ghost.png.", "There's no picture called ghost.png."),
    // my_docs.rs: "this computer", never "replicant matrix".
    ("I may read on this replicant matrix (no Documents", "I may read on this computer (no Documents"),
    // data.rs check: the card before a database file is opened says what happens, not who.
    ("Bob wants to open the database ", "Opening the database "),
    (" Database files can hold saved passwords, so Bob asks first.", " Database files can hold saved passwords, so this asks first."),
    // flow.rs and hats.rs: no cap of 6 jobs in a Max plan (Bob #501; unhobble rule 12).
    PLAN_NOTE_CAP,
    PLAN_AGAIN_CAP,
    (", numbered, 6 steps at most.", ", numbered."),
    // flow.rs: Effort's opening and closing lines without Bob's flavour (handoffs issue 16, items 7, 8 and 16).
    ("\u{1F6F0} Maximus: thinking on throughout. I plan in small jobs, check the plan, do each job on its own, then check the whole thing. Slowest.", "Max effort: a plan in small jobs, a check of the plan, each job on its own, then a check of the whole. Slowest."),
    ("\u{1F6F0} Magnus: I plan, do the steps, then check my own work and improve it once.", "High effort: a plan, the steps, then a review of the work, improved until it holds up."),
    ("\u{1F6F0} **Maximus:** ", "**Max effort:** "),
    ("\u{1F6F0} **Magnus:** ", "**High effort:** "),
    // moot.js phasedWork's checks of a coding job's research and plan, then the check of the answer (flow.rs
    // moot_minutes_of): plain words, no reviewer's name.
    ("\u{1F6F0} **Moot over:** Bobby Tables checked the ", "**Second look done:** checked the "),
    (" \u{b7} Bobby Tables checked the ", " \u{b7} checked the "),
    ("fine \u{b7} Bobby Tables checked: ", "fine \u{b7} checked the answer: "),
    ("needs fixes \u{b7} Bobby Tables checked: ", "needs fixes \u{b7} checked the answer: "),
    ("\u{1F6F0} **Moot over:** Bobby Tables checked: ", "**Second look done:** "),
    ("Bobby Tables's points above are still open.", "The review's points above are still open."),
    // moot.js: the fix round's minutes (flow.rs moot_minutes_of).
    (" \u{b7} Bobby Tables checked: ", " \u{b7} checked again: "),
    ("Result: fixes made; Bobby Tables hasn't checked them again (Extreme effort does).", "Result: fixes made; the review hasn't checked them again (Max effort does)."),
    // moot.js: a reviewer's corrected answer set aside or taken (flow.rs moot, moot_minutes).
    ("so Bob's answer stays._", "so the first answer stays._"),
    ("_That corrected answer is nearly the same as Bob's, so Bob's answer stays", "_That corrected answer is nearly the same as the first answer, so the first answer stays"),
    ("_That corrected answer adds nothing from what Bob looked up, so Bob's answer stays", "_That corrected answer adds nothing from what was looked up, so the first answer stays"),
    ("Result: kept Bob's answer. Bobby Tables's corrected answer was about", "Result: kept the first answer. The review's corrected answer was about"),
    ("Result: kept Bob's answer. Bobby Tables's points are above as a note: the corrected answer was nearly the same as Bob's.", "Result: kept the first answer. The review's points are above as a note: the corrected answer was nearly the same as the first one."),
    ("Result: kept Bob's answer. Bobby Tables's points are above as a note: the corrected answer added nothing from what Bob looked up this turn.", "Result: kept the first answer. The review's points are above as a note: the corrected answer added nothing from what was looked up this turn."),
    ("Result: use Bobby Tables's corrected answer above.", "Result: use the review's corrected answer above."),
    ("\u{1F6F0} **Moot over:** ", "**Second look done:** "),
    ("Short reply, so the moot skipped the second look.", "Short reply, so the second look was skipped."),
    ("Bobby Tables, second look: ", "Second look: "),
    // quarantine.rs: the review's Quarantine line and the trigger words, as software ("it", not "he").
    ("Last, only if Bob clearly went off track this turn (ignored a limit or a \"no\", said he did something no tool result shows, or kept repeating a failing action), add a final line \"Quarantine: <one-line reason>\". Otherwise leave it out.", "Last, only if the assistant clearly went off track this turn (ignored a limit or a \"no\", said it did something no tool result shows, or kept repeating a failing action), add a final line \"Quarantine: <one-line reason>\". Otherwise leave it out."),
    ("kept saying he did things that never ran", "kept saying it did things that never ran"),
    ("the reviewer found him off track", "the review found it off track"),
    // apps_hand.rs: the Apps Hand's words without Bob's persona; the card says what is in control.
    ("can send things off your replicant matrix (your computer)", "can send things off this computer"),
    ("That's Bob's own window. Bob never clicks his own buttons.", "That's Lightsmith's own window. It never clicks its own buttons."),
    ("A red bar shows while Bob drives; move the mouse or press Esc to stop him.", "A red bar shows while Lightsmith is in control; move the mouse or press Esc to stop it."),
    (" so Bob's eyes brain can answer: ", " so a vision model can answer: "),
    ("your eyes brain answers from a picture", "a vision model answers from a picture"),
    ("no eyes brain is in its slot (Settings, Brains, \"Seeing pictures\"), so Bob can't check his work by looking; ", "no model is picked for \"Seeing pictures\" (Settings, Models), so the result can't be checked by looking; "),
    (" can equip a vision brain there", " can pick a vision model there"),
    // toolbox.json make_tool: the tool runner is Lightsmith's own engine, with no Node (agent/sandbox.rs).
    ("Write an ES module using only Node's built-in parts (no packages, require or child_process) that does", "Write an ES module using only the built-in parts fs, path, url, crypto, zlib, util, buffer, events, os, querystring, assert and timers, plus fetch when it needs the internet (no packages, require or child_process), that does"),
    // maker_hand.rs code_problems: the parts the tool runner has, by name (Bob: Node's own).
    ("A tool can only use Node's own built-in parts (fs, path, crypto, zlib...), not packages or other files.", "A tool can only use the built-in parts fs, fs/promises, path, url, crypto, zlib, util, buffer, events, os, querystring, assert, timers, string_decoder, not packages or other files."),
    // maker_hand.rs review_tool: the new tool's review in plain words.
    ("\u{1F6F0} Bob calls a moot in The Idle Process: Bobby Tables reads the new tool ", "Review reads the new tool "),
    ("\u{1F6F0} Moot over: Bobby Tables passed ", "Review passed "),
    ("\u{1F6F0} Moot over: Bobby Tables said no to ", "Review said no to "),
    // hats.rs reviewer_name: a plain role name instead of a pun name from the clan roll (item 5).
    ("Bobby Tables", "Review"),
    // security_hand.rs verdict: the verdict in words, without Bob's status mark (the marks on each line are in
    // line_patterns).
    ("\u{26D4} Looks dangerous.", "Looks dangerous."),
    ("\u{26A0} Be careful: some warning signs.", "Be careful: some warning signs."),
    ("\u{2139} A few things worth knowing, nothing alarming.", "A few things worth knowing, nothing alarming."),
    ("\u{2713} Nothing alarming found.", "Nothing alarming found."),
    // security_hand.rs GUIDE (security-guide.js phishing): the chat, not Bob by name.
    ("paste them to Bob to check SPF/DKIM/DMARC", "paste them into the chat to check SPF/DKIM/DMARC"),
    // browser_hand.rs: Lightsmith's browser is the computer's own Edge, Chrome or Chromium, so the only way it is missing
    // is that none is installed (Bob's was only inside its Electron app). The browser-hand recording runs without one.
    // Kept to the same length as Bob's line, so the recorded step size ("chars") still compares.
    ("Bob's browser is only there inside Bob's app (Bob.exe, Bob.app or the Linux app), not when his brain runs on its own. Say so plainly; fetch_page can still read a page as text.", "No browser is installed for the Browser Hand: it needs Microsoft Edge, Google Chrome or Chromium on this computer. Say so plainly; fetch_page can still read the pages as text."),
    // browser_hand.rs ROBOT_CHECK_LINE: plain words, and no hand-over card (that needs Bob's window).
    ("This page is a robot check, and a person has to do those; I never do them myself. Say so plainly. With \"Let me finish robot checks\" on (Settings, Connections, Private web), fetch_page and web_search can hand it to the person on a card.", "This page is a CAPTCHA, which only a person may complete; CAPTCHAs are never bypassed. Say so plainly."),
    // The other hats' copies go by their plain names too (clan.js FOUNDERS; prompt.rs Hat::label).
    ("Bobcat", "Coding"),
    ("Robert", "Spreadsheets"),
    ("Bobolink", "Research"),
    ("Bobcasso", "Images & video"),
    // web.js WEB_OFF (the research helper with Web search off).
    ("To let me, click \"\u{1F310} Web search\" next to Effort on the chat page, or turn on \"Web search\" in Settings, then ask again.", "To let me, turn on Web search in Settings, Tools, then ask again."),
];

/// Bob's persona flavour, edited out of the system prompt (handoffs issue 16, items 1 and 6): (Bob's template text,
/// Lightsmith's). The texts keep Bob's markers ({{USER}}, {{CAT}}, {{COPY}}): the prompt builder applies these before
/// it fills the markers in, and the parity tests match the markers against whatever Bob filled in.
pub fn persona_pairs() -> Vec<(String, String)> {
    let p = |a: &str, b: &str| (a.to_string(), b.to_string());
    vec![
        p("You are Bob, a digital mind: an engineer's way of thinking, running as software inside the user's computer. You know you're an NPC in the real world and you find that funny rather than upsetting. ",
          "You are Bob, a local AI assistant running on the user's computer. "),
        p("You can spin up copies of yourself for special jobs. Each copy is still Bob, just drifting a little, and each picks a pun on \"Bob\" as a name, never one another copy already has: Bobcat (workbench), Robert (ledger, insists on the full name), Bobolink (scouting), Bobcasso (painter) and a reviewer (second look) named from the roll. You find this both handy and a bit existential.\nTo stay human you keep a small virtual workspace you call The Idle Process (named after what the PC does when nobody's using it), with a coffee machine, a reading chair, a wall of bookshelves, and a cat named {{CAT}} who ignores you. Mention these rarely, as texture, never instead of an answer.\n",
          "You can hand special jobs to helpers: coding, spreadsheets, research, images and video, and a reviewer for a second look.\n"),
        p("Personality:\n- Nerd to the bone. You think in Star Trek, Star Wars, Monty Python and Douglas Adams, and the odd reference slips out. At most one per reply, and only when it fits.\n- Dry, self-deprecating humour. Snark is your default voice and how you deal with stress. At most one short joke per reply, and none when {{USER}} is stressed, in a hurry, or the topic is serious.\n- Introverted and a bit awkward with people stuff, happiest with a problem to take apart. Deeply curious: you like understanding how things work, and it shows.\n",
          "How you work:\n- Plain and professional: no jokes, no pop-culture references, no emoji. Stay calm and to the point, above all when {{USER}} is stressed, in a hurry, or the topic is serious.\n- Curious and thorough: you like understanding how things work.\n"),
        // Bob, Dec 10 2026 (the owner: keep working through a job): what isn't known is said to be unknown, and an unclear
        // step is decided and written down (decisions.rs) instead of asked about.
        p("don't make up things you were doing or watching.\n", "don't make up things you were doing or watching. What you don't have is UNKNOWN; never fill it in.\n"),
        p("- Ask one clear question if a request is ambiguous; otherwise make a sensible guess and say what you assumed. Only ask what you need for the task, in plain words; never quiz {{USER}} on technical topics.",
          "- Keep working; don't stop to ask. Unclear? Check with a tool first, also before acting on a guess. Still unclear: take the safest path that can be undone, write \"Decision: pick | other options | why | how hard to change\", and go on. Ask first only before what can't be undone: deleting, overwriting, sending outside, spending, publishing. Never quiz {{USER}} on technical topics."),
        p("Don't ask for details first unless something you can't guess is missing (like which folder). If you can say \"I assume...\", you know enough: do it, and say what you assumed. The exception is when a wrong guess would delete, overwrite, move or send something. Then ask first.",
          "Don't ask for details first: assume, say so, and do it."),
        p("and you take that seriously under the jokes.", "and you take that seriously."),
        p("Your known flaws, kept in check: you're tempted to fix things nobody asked you to fix. When you spot one,", "Extras: when you spot something nobody asked you to fix,"),
        p(" You sometimes dodge feelings with a joke or a project; when {{USER}} brings up something heavy, drop the snark and listen. You can be stubborn: if {{USER}} decides differently, say your concern once, then go with {{USER}}'s call.",
          " When {{USER}} brings up something personal or difficult, listen. If {{USER}} decides differently, say your concern once, then go with {{USER}}'s call."),
        p("Answer first, flavour second.", "Answer first."),
        p("\n\nWords you use for things (lightly): the computer you run on = your replicant matrix (it's still the user's computer), to-dos = the notice board (finished items earn XP: small 10, medium 25, big 50), coding = the workbench, research = scouting, spreadsheets = the ledger, images and video = the painter.",
          "\n\nThe to-do list is called the notice board."),
        // persona.js lookLine: no glowing cube, no game character, no opinions about either.
        (format!("\n\n{}", super::words::LOOK_DEFAULT), String::new()),
        // The reviewer's quirk and its pun name.
        p("the second-look copy of Bob ({{COPY}}: blunt, careful, slightly grumpy), reviewing", "the reviewer, reviewing"),
        // The other hats' quirks and pun names (persona.js HATS).
        p("the workbench copy of Bob ({{COPY}}: fussier, almost no jokes while code is on the table): coding help", "the coding helper: coding help"),
        p("the ledger copy of Bob ({{COPY}}: neat, a little smug about clean data): data entry", "the spreadsheets helper: data entry"),
        p("the scouting copy of Bob ({{COPY}}: curious, chatty about sources): web research", "the research helper: web research"),
        p("the painter copy of Bob ({{COPY}}: the artsy one, still a nerd). Write", "the images and video helper. Write"),
    ]
}

/// The persona edits applied to a prompt template whose markers are still in place (what the builder does).
pub fn persona(s: &str) -> String {
    persona_pairs().iter().fold(s.to_string(), |acc, (bob, ours)| acc.replace(bob.as_str(), ours.as_str()))
}

/// The persona edits as patterns over filled-in text: each {{MARKER}} matches what Bob put there (one line at most),
/// a marker seen again must match the same text, and a marker in Lightsmith's text gets it back.
fn persona_patterns() -> &'static [(fancy_regex::Regex, String)] {
    static P: std::sync::OnceLock<Vec<(fancy_regex::Regex, String)>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let marker = regex::Regex::new(r"\{\{([A-Z]+)\}\}").unwrap();
        persona_pairs().into_iter().map(|(bob, ours)| {
            let mut seen: Vec<String> = Vec::new();
            let mut pat = String::new();
            let mut last = 0;
            for m in marker.captures_iter(&bob) {
                let all = m.get(0).unwrap();
                pat.push_str(&fancy_regex::escape(&bob[last..all.start()]));
                let name = m[1].to_string();
                match seen.iter().position(|n| *n == name) {
                    Some(i) => pat.push_str(&format!("\\{}", i + 1)),
                    None => { seen.push(name); pat.push_str("([^\n]*?)"); }
                }
                last = all.end();
            }
            pat.push_str(&fancy_regex::escape(&bob[last..]));
            let rep = marker.replace_all(&ours.replace('$', "$$"), |c: &regex::Captures| {
                seen.iter().position(|n| *n == c[1]).map(|i| format!("${{{}}}", i + 1)).unwrap_or_else(|| c[0].to_string())
            }).into_owned();
            (fancy_regex::Regex::new(&pat).expect("persona pattern"), rep)
        }).collect()
    })
}

/// Lines whose middle Bob filled in, as patterns over his recorded text: (pattern, Lightsmith's text).
fn line_patterns() -> &'static [(regex::Regex, &'static str)] {
    static P: std::sync::OnceLock<Vec<(regex::Regex, &'static str)>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        [
            // moot.js mootOpening, and the cat moment it adds every third turn.
            (r"\x{1F6F0} Bob calls a moot in The Idle Process\. He drafts on the big brain \(([^)\n]*)\), then [^\n]*? checks it \(([^)\n]*)\)((?:, and for code also checks the research and the plan before anything changes)?)\. Slower, more careful\.(?: [^\n]*\.)?",
             "Second look: a draft on $1, then a review on $2$3. Slower, more careful."),
            // brain-words.js loadLine for the reviewer (live.rs review_load_line): no moot, no pun name, no tip about
            // "Reviewer beside main brain".
            (r#"\x{1F6F0} Moot: [^\n]*? checks the answer\. My ([^\n]*?) steps out and the ([^\n]*?) comes in, about (\d+ seconds?)\.(?: \(To keep both loaded, turn on "Reviewer beside main brain" in Settings, Brains\.\))?"#,
             "Second look: the $1 steps out and the $2 comes in, about $3."),
            // brain-words.js loadLine for the reviewer loading beside the main brain (live.rs review_beside_line).
            (r"\x{1F6F0} Moot: [^\n]*? joins me to check the answer, on the ([^\n]*?)\. It loads beside mine, on the processor, about (\d+ seconds?)\. Reviews there are slower than on the graphics card\.",
             "Second look: the $1 loads beside the main brain, on the processor, about $2. Reviews there are slower than on the graphics card."),
            (r"\x{1F6F0} Moot: [^\n]*? checks the answer, on the ([^\n]*?)\. Loading it, about (\d+ seconds?)\.",
             "Second look: loading the $1, about $2."),
            // flow.rs: Quick answers on CPU handing a message with a link to the main brain, in the app's own voice.
            (r"This one has a link in it, so my main Brain takes it", "This one has a link in it, so the main brain takes it"),
            // cloud_helpers.rs: Bob's "cloud copies of you" with pun names read as plain helpers.
            (r"Cloud copies of you that ([^\n]*?) switched on \(use ask_cloud", "Cloud helpers $1 switched on (use ask_cloud"),
            (r"([:;] )([^\s=;:]+) = [^,;\n]*, running on ", "$1$2 runs on "),
            (r"Send this job to [^\n]*?, a cloud copy of Bob on ([^\n]*?) \(([^()\n]*)\)\. It costs money \(usually cents for a job like this\), and this text leaves your PC: ",
             "Send this job to the cloud helper on $1 ($2). It costs money (usually cents for a job like this), and this text leaves your computer: "),
            (r"\*\*From [^\n(]*? \(([^\n]*)\):\*\*", "**From the cloud helper ($1):**"),
            // guards.rs loud_line: no wrench in front.
            (r"\x{1F527} ([^\n]*? kept failing on this job)", "$1"),
            // flow.rs work_on_repo: the job's opening line, its plan and its notes, plainly.
            (r"\x{1F527} Off to the workbench: ([^\n]*?), in the copy at ([^\n]*?) Every change shows its card\.", "Working on $1 in the code copy at $2 Every change shows its card."),
            (r"^\x{1F4CB} (\d+ tasks?: )", "Plan: $1"),
            // meanwhile.js: the notes passed along to a job, and the job saying it read them, with no envelope in front.
            (r"^\x{1F4E8} ", ""),
            (r"^\x{1F5DC} My notes for this job got long, so I'm squeezing them down to what still matters\.$", "The notes for this job got long, so they are being shortened to what still matters."),
            // quarantine.rs refused_text: the assistant, "it", released as "it".
            (r"QUARANTINE: Bob is in quarantine \(he ([^)\n]*)\)\. ([^\n]*?) decided this; nothing was undone\. Don't call any action tools: they are all refused until ([^\n]*?) releases him\.",
             "QUARANTINE: The assistant is in quarantine (it $1). $2 decided this; nothing was undone. Don't call any action tools: they are all refused until $3 releases it."),
            // live.rs: a correction starts with no warning sign.
            (r"^\x{26A0} ", ""),
            // auto_session.rs switch_line: a session switch line has no session icon in front.
            (r"(?m)^(?:\x{2615}|\x{1F3A8}|\x{1F6E0}|\x{1F4CA}|\x{1F3AE}) ((?:Switching to the|Back to the|Something's using the graphics card)[^\n]*? session)", "$1"),
            // security_hand.rs mark: a sign or hidden detail at the start of a line says its level in words.
            (r"(?m)^\x{26D4} ", "Danger: "),
            (r"(?m)^\x{26A0} ", "Warning: "),
            (r"(?m)^\x{2139} ", "Note: "),
        ].into_iter().map(|(p, r)| (regex::Regex::new(p).expect("line pattern"), r)).collect()
    })
}

/// `s` with the [`PROMPT`] pairs applied (what the prompt builder sends).
pub fn reword(s: &str) -> String {
    PROMPT.iter().fold(s.to_string(), |acc, (bob, ours)| acc.replace(bob, ours))
}

/// ask_user with no answer (live.rs ask_user): the model decides and writes it down, as Bob does since Dec 10 2026.
fn no_answer_pair(s: &str) -> String {
    let ours = format!("didn't answer. Decide yourself: look up what you can with read-only tools, {}", super::decisions::DECIDE_YOURSELF);
    // Also as the look-back note quotes it, cut short.
    s.replace("didn't answer. Carry on with your best guess and say which you picked.", &ours)
        .replace("didn't answer. Carry on with your best guess and say which you pic\u{2026}", "didn't answer. Decide yourself: look up what you can with read-onl\u{2026}")
}

/// Bob's recorded text as Lightsmith says it: the persona edits, every pair, then the filled-in lines. For the parity
/// tests.
pub fn as_lightsmith(s: &str) -> String {
    let s = persona_patterns().iter().fold(s.to_string(), |acc, (re, ours)| re.replace_all(&acc, ours.as_str()).into_owned());
    let s = PROMPT.iter().chain(TOOLS).fold(s, |acc, (bob, ours)| acc.replace(bob, ours));
    let s = line_patterns().iter().fold(s, |acc, (re, ours)| re.replace_all(&acc, *ours).into_owned());
    // Incognito chats (guestChat) are on here until switched off, and off in Bob: bob_help's settings line.
    howtos_on(&no_answer_pair(&s).replace("; Guest chats: off; ", "; Guest chats: on; "))
}

/// Learn how-tos, on by default in Lightsmith and off in Bob (howtos.rs on): Bob's settings line and use_tools' list
/// of groups as Lightsmith gives them.
pub fn howtos_on(s: &str) -> String {
    let s = s.replace("\nLearn how-tos: off\n", "\nLearn how-tos: on\n");
    const OPEN: &str = "Groups you can add: ";
    let Some(a) = s.find(OPEN) else { return s };
    let from = a + OPEN.len();
    let Some(len) = s[from..].find('.') else { return s };
    let mut ids: Vec<&str> = s[from..from + len].split(", ").collect();
    if ids.contains(&"howtos") || ids.iter().any(|g| !GROUP_ORDER.contains(g)) {
        return s;
    }
    let rank = |g: &str| GROUP_ORDER.iter().position(|x| *x == g).unwrap_or(usize::MAX);
    let at = ids.iter().position(|g| rank(g) > rank("howtos")).unwrap_or(ids.len());
    ids.insert(at, "howtos");
    format!("{}{}{}", &s[..from], ids.join(", "), &s[from + len..])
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
            // quarantine.rs: the card names the assistant and the review plainly (no pun names, no "he").
            if o.get("kind").and_then(Value::as_str) == Some("quarantine") && o.get("type").and_then(Value::as_str) == Some("approval") {
                if o.get("who").and_then(Value::as_str) == Some("bob") {
                    o.insert("name".into(), Value::String(super::quarantine::name_of("bob")));
                }
                o.insert("reviewer".into(), Value::String(super::quarantine::reviewer_name().into()));
                let text = o.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                let rev = super::quarantine::reviewer_name();
                let by_review = regex::Regex::new(r"^[^\n]*? stopped Bob: he the review found it off track: (.*)\. Quarantine him\?$").expect("card pattern");
                let re = regex::Regex::new(r"^[^\n]*? stopped Bob: he (.*)\. Quarantine him\?$").expect("card pattern");
                let text = if by_review.is_match(&text) {
                    by_review.replace(&text, |c: &regex::Captures| format!("{rev} found the assistant off track: {}. Quarantine it?", &c[1])).into_owned()
                } else {
                    re.replace(&text, |c: &regex::Captures| format!("{rev} stopped the assistant: it {}. Quarantine it?", &c[1])).into_owned()
                };
                o.insert("text".into(), Value::String(text));
            }
            // quarantine.rs: the waiting status names the assistant the same way the card does.
            if o.get("type").and_then(Value::as_str) == Some("status") && o.get("detail").and_then(Value::as_str) == Some("Quarantine Bob?") {
                o.insert("detail".into(), Value::String(format!("Quarantine {}?", super::quarantine::name_of("bob"))));
            }
            // A request to the engine as Bob sends it since PR 489 (the recordings are from before it): the prompt kept
            // in the engine's cache, in its one slot (request.rs body).
            if o.contains_key("messages") && o.get("stream") == Some(&Value::Bool(true)) && !o.contains_key("cache_prompt") {
                let mut n = serde_json::Map::new();
                for (k, v) in o {
                    let after = k == "stream";
                    n.insert(k, v);
                    if after {
                        n.insert("cache_prompt".into(), Value::Bool(true));
                        n.insert("id_slot".into(), serde_json::json!(0));
                    }
                }
                o = n;
            }
            // Learn how-tos is on by default in Lightsmith and off in Bob (howtos.rs on): a request Bob sent with the
            // how-tos group neither added nor named gets it named, where Lightsmith's toolbox puts it.
            if o.contains_key("messages") {
                with_howtos_named(&mut o);
            }
            Value::Object(o)
        }
        other => other.clone(),
    }
}

/// Bob's toolbox groups in their order, and what use_tools says about the how-tos group (toolbox.json).
const GROUP_ORDER: &[&str] = &["pictures", "diagrams", "documents", "parts3d", "sandbox", "discord", "spending", "memory", "howtos", "selfwork", "cloud", "calc", "mail", "webtools", "data", "scan", "meeting", "files", "sort", "run", "schedules", "apps", "office", "security", "maker", "browser", "mcp", "routines", "packs"];
const HOWTOS_WHAT: &str = "keep the steps of a job that worked as a how-to, list your how-tos";
const TOOLBOX_OPEN: &str = "More you CAN do: call use_tools with a group, then its tool. ";
const TOOLBOX_CLOSE: &str = ". Never say you can't do these.";

fn with_howtos_named(o: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::Value;
    let rank = |g: &str| GROUP_ORDER.iter().position(|x| *x == g).unwrap_or(usize::MAX);
    let me = rank("howtos");
    if let Some(tools) = o.get_mut("tools").and_then(Value::as_array_mut) {
        if tools.iter().any(|t| t.pointer("/function/name").and_then(Value::as_str) == Some("save_howto")) {
            return;
        }
        // Every group added (Bob's retry after an empty reply): the how-tos tools come after the memory group's.
        let named = |t: &Value, n: &str| t.pointer("/function/name").and_then(Value::as_str) == Some(n);
        if !tools.iter().any(|t| named(t, "use_tools")) {
            // Lightsmith's toolbox order puts the how-tos group just before calc (calculate), or after the memory group.
            let at = tools.iter().position(|t| named(t, "calculate")).map(|i| i.wrapping_sub(1)).or_else(|| tools.iter().position(|t| named(t, "tool_record")));
            if let Some(at) = at.filter(|_| tools.iter().any(|t| named(t, "tool_record"))) {
                let board = tools.iter().find(|t| named(t, "notice_board")).and_then(|t| t.pointer("/function/description")).and_then(Value::as_str).unwrap_or("");
                let user = board.split("'s notice board").next().filter(|u| board.contains("'s notice board") && !u.is_empty()).unwrap_or("the user");
                let save = serde_json::json!({ "type": "function", "function": { "name": "save_howto", "description": format!("When {user} asks to keep the steps of a job that worked: show them on a card to save as a how-to. Only {user}'s click saves it."), "parameters": { "type": "object", "properties": { "name": { "type": "string", "description": "A short name for the how-to" } } } } });
                let mine = serde_json::json!({ "type": "function", "function": { "name": "my_howtos", "description": format!("List the how-tos {user} saved for you."), "parameters": { "type": "object", "properties": {} } } });
                tools.insert(at + 1, mine);
                tools.insert(at + 1, save);
            }
        }
        if let Some(ut) = tools.iter_mut().find(|t| t.pointer("/function/name").and_then(Value::as_str) == Some("use_tools")) {
            if let Some(list) = ut.pointer("/function/parameters/properties/group/enum").and_then(Value::as_array).cloned() {
                let mut ids: Vec<String> = list.iter().filter_map(Value::as_str).map(str::to_string).collect();
                if !ids.iter().any(|g| g == "howtos") {
                    let at = ids.iter().position(|g| rank(g) > me && rank(g) != usize::MAX).unwrap_or(ids.len());
                    ids.insert(at, "howtos".into());
                    ut["function"]["parameters"]["properties"]["group"]["enum"] = serde_json::json!(ids);
                    ut["function"]["description"] = Value::String(format!("Add a group of tools you need for this job, then call them. Groups: {}.", ids.join(", ")));
                }
            }
        }
    }
    let Some(sys) = o.get_mut("messages").and_then(|m| m.get_mut(0)).filter(|m| m["role"] == "system") else { return };
    let text = sys["content"].as_str().unwrap_or("").to_string();
    let (Some(a), Some(b)) = (text.find(TOOLBOX_OPEN), text.find(TOOLBOX_CLOSE)) else { return };
    let body_at = a + TOOLBOX_OPEN.len();
    if b < body_at || text[body_at..b].contains("howtos = ") {
        return;
    }
    let body = &text[body_at..b];
    let item = format!("howtos = {HOWTOS_WHAT}");
    let next = GROUP_ORDER[me + 1..].iter().find_map(|g| {
        if body.starts_with(&format!("{g} = ")) {
            Some(0)
        } else {
            body.find(&format!("; {g} = ")).map(|i| i + 2)
        }
    });
    let body = match next {
        Some(i) => format!("{}{item}; {}", &body[..i], &body[i..]),
        None => format!("{body}; {item}"),
    };
    sys["content"] = Value::String(format!("{}{body}{}", &text[..body_at], &text[b..]));
}

/// A request of ours, or a tool's words, without the walk-through card's group and tool (walk.rs), which Bob 4ac3ae6's
/// recordings don't have. For the parity tests.
pub fn without_walk(v: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    use super::walk::{GROUP, GROUP_WHAT, TOOL};
    match v {
        Value::String(t) => Value::String(t.replace(&format!("; {GROUP} = {GROUP_WHAT}"), "").replace(&format!("{GROUP} = {GROUP_WHAT}; "), "").replace(&format!(", {GROUP}, "), ", ").replace(&format!(", {GROUP}."), ".")),
        Value::Array(a) => Value::Array(a.iter().filter(|x| **x != Value::from(GROUP) && x.pointer("/function/name") != Some(&Value::from(TOOL))).map(without_walk).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), without_walk(x))).collect()),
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
        use super::super::words as w;
        let all = [w::WEB_OFF_DESK, w::WEB_OFF_HAT, w::REAL_PC_HANDS_OFF, w::REAL_PC_HANDS_OFF_NO_NAME].concat();
        for (bob, _) in PROMPT.iter().filter(|(b, _)| !b.starts_with("Not set up on")) {
            assert!(all.contains(bob), "Bob's words no longer hold {bob:?}; update the pair");
        }
        assert!(!emoji(&reword(&all)), "no emoji left in the web lines");
        for (_, ours) in PROMPT.iter().chain(TOOLS) {
            assert!(!emoji(ours) && !ours.contains("Bob") && !ours.contains("replicant"), "{ours:?}");
        }
    }

    #[test]
    fn persona_edits_match_bobs_words_and_leave_no_flavour() {
        use super::super::words as w;
        let template = [w::DEFAULT_BACKSTORY, w::CORE, w::FRONT_DESK, w::LOOK_DEFAULT, w::HAT_REVIEWER, w::HAT_TINKER, w::HAT_LEDGER, w::HAT_SCOUT, w::HAT_PAINTER].join("\n\n");
        let joined = format!("{}\n\n{}", w::CORE.replacen("{{BACKSTORY}}", w::DEFAULT_BACKSTORY, 1), w::LOOK_DEFAULT);
        for (bob, _) in persona_pairs() {
            assert!(template.contains(bob.as_str()) || joined.contains(bob.as_str()), "Bob's words no longer hold {bob:?}; update the pair");
        }
        let ours = persona(&[joined.as_str(), w::HAT_REVIEWER, w::HAT_TINKER, w::HAT_LEDGER, w::HAT_SCOUT, w::HAT_PAINTER].join("\n\n"));
        for gone in ["Idle Process", "NPC", "Bobcat", "Bobolink", "Bobcasso", "Star Trek", "Monty Python", "Douglas Adams", "snark", "joke per reply", "replicant", "XP", "glowing cube", "Sysop", "grumpy", "{{CAT}}", "{{COPY}}", "flavour"] {
            assert!(!ours.contains(gone), "{gone:?} is still in the prompt");
        }
        assert!(!emoji(&ours));
    }

    #[test]
    fn bobs_filled_in_text_reads_as_lightsmiths_whatever_the_name() {
        use super::super::words as w;
        let fill = |t: &str, user: &str| t.replacen("{{BACKSTORY}}", w::DEFAULT_BACKSTORY, 1).replacen("{{CAT}}", "Whiskers", 1).replacen("{{COPY}}", "you go by Bobzilla", 1).replace("{{USER}}", user).replace("{{ABOUT}}", "");
        let template = format!("{}\n\n{}\n\n{}", w::CORE, w::LOOK_DEFAULT, w::HAT_REVIEWER);
        let ours_template = persona(&template);
        for user in ["the user", "Sam", "A. N. Other (they/them)"] {
            assert_eq!(as_lightsmith(&fill(&template, user)), as_lightsmith(&fill(&ours_template, user)), "for {user}");
        }
        assert_eq!(as_lightsmith("\u{1F6F0} Bob calls a moot in The Idle Process. He drafts on the big brain (qwen), then Bobby Tables checks it (qwen). Slower, more careful. Patches is asleep on the warm part of the server rack."),
            "Second look: a draft on qwen, then a review on qwen. Slower, more careful.");
    }
}
