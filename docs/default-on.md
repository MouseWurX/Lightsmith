# Default-on audit (8 Dec 2026)

The owner's rule (8 Dec 2026): a feature is on by default once it works, and the tests run with it on. Only two kinds
stay off: a change still waiting on a real speed or quality result, and anything that spends money or sends data out.
This lists every switch on main that was off by default, with the call for each. AGENTS.md states the rule.

## The switch behind most of the others

The window ran Bob's Node brain alone. The Rust brain (everything built since Dec 6: the chat memory fix, Qwen 4's
reasoning effort per step, MTP, Lab tools in chat, skills, Quality dials, the lesson filter, the knowledge library,
serverless) sat behind `LIGHTSMITH_CORE=1` plus `BOB_CORE_RUST`, both off. So in the real app none of it ran, whatever
its own switch said.

| Switch | Call |
|---|---|
| The Rust brain (`crates/app/src/host.rs`, bob-core `--window`) | **On, and the only brain** (Dec 21, owner's call: Rust brain only). Every route group, chat included, answers in Rust; Node is not started or shipped (docs/handoffs/rust-only.md). |
| Phone access (`remote.enabled`, `crates/brain/src/phone.rs`, `crates/core/src/door.rs`) | **Off until you turn it on.** It opens a door to this computer from other devices, so it waits for your passcode and your switch. |

## Lightsmith's own switches

| Switch | Where | Call |
|---|---|---|
| Lab tools in chat (`labChat`) | crates/brain/src/agent/lab_tools.rs | Turn on with the chat cut-over; it does nothing until chat runs on the Rust brain. Spends nothing (Forge plans are written with caps at 0). |
| Memory ladder (`engineTuning.memoryLadder`) | crates/brain/src/engine/memory_ladder.rs | Turn on with the chat cut-over; it guards the Rust engine launcher, which only runs then. |
| Guess dial (`engineTuning.guessDial`) | crates/brain/src/engine/extras.rs | Stays off: waiting on a speed result (flat on the 27B so far). |
| Answer without refusing (per model, `<data>/refusal/state.json`) | crates/brain/src/refusal.rs | Stays off until you switch it on for a model, as Bob's does (owner, 22 Dec 2026: parity). The first time asks, then takes the graphics card for the set-up. |
| Switch to Gaming when a game starts (`gameSwitch`) | crates/brain/src/agent/game_switch.rs | On. |
| Two-model equation reading (no switch) | crates/brain/src/equation_reader_run.rs | On whenever both reader models (GLM-OCR and PaddleOCR-VL 1.6) are downloaded; without them a PDF reads as before. |
| Skills (`skills`) | crates/brain/src/skills.rs | Stays off: waiting on a quality result (the Lab quiz). |
| Look up knowledge (`knowledgeLookup`) | crates/brain/src/knowledge.rs | On (8 Dec 2026): 100 of 100 with lookup against 6 of 100 without. Since 24 Dec every message is looked up by the app itself. Nothing happens without a pack. |
| Cloud brains (`cloudBrains`) | crates/brain/src/cloud_brains.rs | Stays off: sends chats to a company's servers and costs money. |
| Cloud helpers (`cloudHelpers.<service>.enabled`) | crates/brain/src/agent/cloud_helpers.rs | Stays off: each use sends the job to a company's servers and costs money. Each use also shows a card, even with Skip approvals on. |
| Chat heads (`chatHeads.claude`, `.openai`, `.gemini`) | crates/brain/src/chat_heads.rs | Stays off: each reply costs money and sends the chat to that company. Adding a key turns one on, after its privacy card; a monthly limit of $20 holds until you change it. |
| Rented GPUs (jobs by the answer or by the minute) | crates/brain/src/rental_run.rs | Stays off: spends money and sends the chat out. Each service has its own switch, every limit starts at 0, and a card asks before each hire, with Skip approvals too. |
| Allow the Lab to rent GPUs (`labForgeStart`) | crates/brain/src/lab_rent.rs, forge_run.rs | Stays off: spends money. A rented job also sends the Hugging Face key, and the lesson set a cut counts with, to the rented GPU. Each job has its own limit. |
| RunPod serverless | crates/brain/src/serverless.rs | Stays off: spends money. Its page now opens (group on), and the service switch still guards spending. |
| Pay parent models in Teach with parents (`labCouncil`) | crates/brain/src/lab_council.rs | Stays off: spends money and sends the job set's questions to the parent's service. A run also has its own limit. Free parents (your own models) need no switch. |
| Brain cube (`LIGHTSMITH_CUBE`) | crates/quick/src/cube.rs | Stays off: costs about 9% of a core while writing, unmeasured on home computers. |
| Routines added from a plugin start paused | Node's routine import (Bob's) | Turns on with the Rust brain cut-over; Node is Bob's and is not changed here. Routines that send email or post outside stay paused. |
| TACCO callouts, voice commands, recording, anti-idle wiggle, auto run | crates/pages/plugins/src/views/copilot.rs | Callouts: turn on (plugin PR). Voice (microphone), recording (writes files) and the two that press game keys for you stay off. |
| TACCO Dashboard screen | crates/pages/plugins/src/views/copilot/dash.rs | Stays off: picking a device sends the game readings off this computer (to your own device only), and it is unproven in our lab, as we have yet to test it on a Legion Go. |
| Quick view and Terminal Bob | crates/quick/, crates/term/ | Separate programs you start yourself; nothing to switch. |

## Settings (Bob's, 223 off by default)

### Turn on: works, costs nothing, sends nothing (41)

Plain features that are off only because Bob shipped them off. They turn on for new and existing installs where you never set them (next PR, see the end).

Render math (`mathView`), Edit previous replies (`editOwn`), Branch from message (`tryFromHere`), Pin messages (`pinMessages`), Saved prompts (`promptMenu`), Import and export (`chatFiles`), Clickable file links (`jobHelps.fileLinks`), Resume downloads at startup (`downloads.resumeOnStart`), Workshop: lessons (`labLessons`), Recheck after engine updates (`labRecheck`), Speed history (`speedLog`), Read attachments first (`readFirst`), Resume tasks after restart (`resumeJobs`), Share task status with chat (`quickSeesJob`), Steer tasks (`jobHelps.steer`), Stop after current step (`jobHelps.softStop`), Task summary (`jobHelps.receipt`), Remember denials (`jobHelps.rememberNo`), Cache lookups for 1 hour (`jobHelps.lookupCache`), Confidence note (`jobHelps.howSure`), Memory (`quickNotes`), Per-project memories (`memoryWhere`), Memory expiry (`memoryExpiry`), Memory sources (`memorySources`), Lab tools in chat (`labChat`), Repeating reminders (`moreTools.repeatReminders`), Query data files (`moreTools.dataQuery`), Charts (`moreTools.charts`), Compare files (`moreTools.compareFiles`), Forget a memory (`moreTools.forgetMemory`), Native Excel files (`moreTools.realXlsx`), Image from file (`moreTools.pictureFromFile`), Verify empty results (`moreTools.honestNothing`), Read local help first (`moreTools.ownHelpFiles`), Documents (`docTools`), Document citations (`docPlaces`), Live document index (`docFresh`), Document preview panel (`docView`), Automatic backups (`backup.auto`), Settings history (`settingsUndo`), Safe start (`safeStart`)

### Stays off: sends data out or spends money (80)

Each one reaches the internet, another device or a paid service. Web search is on this list because every search sends your words to a search site.

Check for app updates (`updates.autoCheck`), Show what's new after updates (`updateTour`), Web search (`webSearch`), Search provider: Marginalia (`searchBackup.use.marginalia`), Search provider: Brave (`searchBackup.use.brave`), Search provider: Mojeek (`searchBackup.use.mojeek`), Search provider: Tavily (`searchBackup.use.tavily`), Search provider: Firecrawl (`searchBackup.use.firecrawl`), Show sources (`jobHelps.sources`), Private browsing (`privateWeb.on`), Manual CAPTCHA completion (`privateWeb.humanCheck`), Cloud voice (`talkCloud`), Gated Hugging Face models (`hfGated`), Workshop: start paid runs (`labForgeStart`), Read email (`moreTools.email`), Organize email (`moreTools.emailTidy`), Read calendar (`moreTools.calendar`), Watch web pages (`moreTools.pageWatch`), Call web APIs (`moreTools.webApi`), Reminders on your phone (`moreTools.phoneReminders`), Coding agents (`codingAgents.on`), Agent hand-offs (`codingAgents.handOff`), Claude Code status (`codingAgents.claudeStatus`), Claude MCP server (`claudeDoor.on`), OpenAI-compatible API (`appsDoor.enabled`), API on linked devices (`appsDoor.network`), Mesh access (`remote.enabled`), Phone status widget (`phoneGlance`), Receive chats (`carryIn`), Send files and models (`netFiles`), Device icons (`netOverlay`), Review on linked devices (`netReview`), Voice per device (`netVoices`), Remote inference: serve (`share.lend`), Remote inference: use (`share.borrow.on`), Send tasks (`share.borrow.jobs`), Accept tasks (`share.takeJobs`), Review by a larger model (`share.borrow.checks`), Review for linked devices (`share.lendChecks`), Approvals on all devices (`share.cardsEverywhere`), Introduce Mesh devices (`share.passAlong`), GPU sharing (`share.lendCard`), GPU sharing may unload models (`share.lendFreesOwn`), Split large models (`share.spread`), Low-latency link (`share.scut`), Live link monitor (`share.linkDebug`), Sunday digest (`weeklyDigest`), Weekly usage stats (`weeklyReport`), Crash reports (`crashCatcher`), Passcode reset by email (`lock.reset.email`), Passcode reset by Discord (`lock.reset.discord`), Use Ollama (`useOllama`), ComfyUI workflows (`workshop.enabled`), Image to 3D model (`model3d`), Engine release notes (`engineNotes`), Cloud brains (`cloudBrains`), Chat heads (`chatHeads.claude`, `chatHeads.openai`, `chatHeads.gemini`), Qwen status icon (`chatHeads.qwen`), OpenCode status icon (`chatHeads.opencode`), Discord status icon (`chatHeads.discord`), Telegram status icon (`chatHeads.telegram`), Discord (`discord.enabled`), Case-sensitive wake phrase (`discord.caseSensitive`), Accept Discord requests automatically (`discord.autoAccept`), Prevent sleep for Discord (`discord.keepAwake`), Show full channel (`discord.showChannel`), Post media to Discord (`discord.share`), Discord direct messages (`discord.dmEnabled`), Media in direct messages (`discord.dmPictures`), Approvals in direct messages (`discord.dmApprove`), Discord moderation (`discord.mod.enabled`), Moderation: invites (`discord.mod.invites`), Moderation: raid protection (`discord.mod.raid`), Moderation: welcome message (`discord.mod.welcome`), Moderation: model review (`discord.mod.askBrain`), Telegram (`telegram.enabled`), Images on Telegram (`telegram.pictures`), Approvals on Telegram (`telegram.approve`)

### Stays off: waiting on a real speed or quality result (29)

Speed and memory tricks, and features whose help to answers has not been measured in our lab yet. Lossy ones stay behind Fast mode (Turbo).

Fast mode (`turbo`), Fast mode: expert substitution (`turboStandins`), Fast mode: never wait on disk (`turboDriveStandins`), Fast mode: relaxed draft acceptance (`turboKeepGuesses`), Fast mode: full-precision prefix (`turboSink`), Prompt-lookup decoding (`copyGuess`), Preload the next model (`preloadNext`), Warm up while typing (`readyWhileTyping`), Lock model memory (`lockBrainMemory`), Hot experts on the GPU (`hotExperts`), Fit agent context to VRAM (`smallStepFit`), Quick replies on CPU (`quickOnCpu`), Extended context (`brainCtxStretch`), Resize context without reloading (`contextNoReload`), Effort on one model (`soloEffort`), Load reviewer alongside (`mootBeside`), Verification (`factsFirst`), Fast follow-ups (`quickFollowUps`), Fit images to VRAM (`pictureFit`), Battery saver (`laptopMode`), Prioritize games (`gamesFirst`), Memory reserved for the system (`apuHoldbackGB`), Sampling parameters (`qwenPresets.on`), Send all tools (`allTools`), Look up knowledge (`knowledgeLookup`), Skills (`skills`), Learn from tool errors (`toolLearning`), Memory (`smartNotes`), Relevant memories only (`memoryRecall`)


On since 22 Dec 2026: Incognito chats (`guestChat`). It keeps everything on the computer and only adds a button; a saved off stays off.

On since 22 Dec 2026, once ported: Password generator (`moreTools.passwords`), Spelling and grammar
(`moreTools.spellCheck`), Meeting notes (`moreTools.meetingNotes`) and Text in images (`moreTools.pictureText`)
(agent/self_help.rs `ON_HERE`). A saved off stays off. Call web APIs stays off: it sends data out.

On since 20 Dec 2026: Learn procedures (`howtos`), once its saving and recall were tightened (agent/howtos.rs).

### Stays off: tool access and approvals (your call, see below) (28)

What the assistant may touch on your computer. Turning these on by default changes what the assistant can do to your files, so it is your call, not a clear case.

Run schedules when closed adds a task to Windows Task Scheduler, so it waits for your switch. Telegram, Discord and Read email are in the list of things that send data out.

Tools and permissions (`hands.enabled`), File access (`hands.files.on`), Sort and rename files (`hands.sort.on`), Command access (`hands.run.on`), Schedules (`hands.schedules.on`), Run schedules when closed (`scheduleTask`), App control (`hands.apps.on`), Office documents (`hands.office.on`), Security and privacy tools (`hands.security.on`), Create tools (`hands.maker.on`), Browser control (`hands.browser.on`), MCP apps (`hands.mcp.on`), Routines (`hands.routines.on`), Tool packs (`hands.packs.on`), Allow for today (`hands.today`), Skip approvals (`hands.free`), Offline sandbox for commands (`hands.strictOffline`), Reviewer quarantine (`quarantine.on`), Workshop: run commands (`labConsole`), Code sandbox (`sandboxCode`), Python in the sandbox (`moreTools.python`), Work on repositories (`selfWork.enabled`), Offline mode (`noInternet.on`), Show uncensored models (`naughtyList`), Run tests after code edits (`jobHelps.runTests`), Create folders (`moreTools.makeFolders`), Make files read-only (`moreTools.readOnlyFiles`), Print files (`moreTools.printFiles`)

### Stays off: personal preference, not a feature (34)

How you like the app to behave. There is no right default, so Bob's stays.

Launch at startup (`autostart`), Tray badge (`trayDot`), Global shortcut (`globalAsk.on`), Quiet hours (`quietHours.on`), Avatar as app icon (`lookIcon`), Keyboard shortcuts (`shortcuts`), Readable font (`readableFont`), Forget session (`amnesiaOffer`), Forget session timeout (`amnesiaAutoOff`), Auto-hide old messages (`fadeChat.on`), Single model (`oneBrain`), Quantization picker (`quantPicker`), Context size per model (`brainCtxOn`), Workshop: all controls (`labPro`), Workshop extras (`labExtras`), Wake word (`bob-wake`), Read aloud (`bob-speak`), Read documents aloud (`readDocs`), Conversation mode (`talkWithBob`), Interrupt by voice (`talkOver`), Passcode lock (`lock.enabled`), Encrypt chats and memory (`lock.encrypt`), Lock after idle (`lock.idleMinutes`), User profiles (`profilesOn`), Load a model for cleanup (`housekeeping.wakeBrain`), Trace log (`traceLog.on`), Trace details (`traceLog.details`), Check-ins (`checkins.enabled`), Focus timer (`focusTimer`), Receipt tracker (`receipts`), Today card (`todayCard`), 3D parts (`parts3d`), Benchmark a new GPU (`newCardTest`), Task time limit (`jobHelps.timeLimit`)

### Stays off: asks before working (2)

Rule one says no confirmation gates when autonomy is on, so these stay off.

Plan approval (`planFirst`), Clarify ambiguous tasks (`jobHelps.askFirst`)

### Being removed: Bob flavour (plain wording PR) (3)

Removed with the plain wording change.

Comments on the avatar (`lookComments`), Plain status messages (`statusJokes`), Presets (`chatPresets`)

## Done since

- Edit his own messages (`editOwn`) and Quick brain sees the job (`quickSeesJob`) read as on when unset (Rust brain,
  slice 4, docs/handoffs/quick-brain.md).

## Next steps

1. Settings marked "Turn on": the window writes them on at start where settings.json has no value of its own, so a
   choice you already made is kept. A test runs the app with them on.
2. The Rust brain for everything, once the real check passes.
3. Tool access: if you want the assistant able to read and write your files out of the box, say so and the
   "tool access" group turns on (deleting files and running programs would still ask).
