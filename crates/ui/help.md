<!--
Lightsmith's Help, read by the Help page (F1) and by Find anything (Ctrl+K). Ported from Bob's help-content.js
(MouseWurX/Bob, GPL-3.0) and rewritten to the UI spec's wording: second person, present tense, standard terms, no
jokes, no emoji. Only what Lightsmith does today is described; a Bob topic comes over when its feature does.

Format, kept small on purpose:
  # Group                      a group in the topic list, in this order
  ## Title {#id}               a topic; the id is what F1 and links use. A page's own topic has the page's id.
  words: extra search words    optional, one line, right after the title
  Plain text                   a paragraph (lines join until a blank line)
  - item                       a list item; "- **Term**: text" shows the term in bold
  See also: #id, #id           links to other topics, shown as buttons at the end
The settings reference at the end of Help is made from crates/ui/settings-catalog.json, so it is never written here.
-->

# Start here

## Start here {#start}
words: contents overview begin first new introduction what can
Lightsmith is an assistant that runs AI models on this computer. It chats, plans, researches, writes and fixes code, reads images and uses tools on your files, with nothing sent out unless you allow it.

The navigation rail on the left opens each page. The pages at the top are where you work; Help, Plugins and Settings sit at the bottom, above the connection status.

- **Chat**: ask a question or describe a task. See Chat.
- **Lab**: create, cut, merge and test models.
- **Plugins**: add optional features, such as games, from the catalog.
- **Settings**: every setting, grouped by what it does, with a search field.
- **Find anything**: press Ctrl+K (Cmd+K on a Mac) to open any page, setting, chat or Help topic by name.
See also: #setup, #chat, #find, #keys

# Getting started

## First-run setup {#setup}
words: install welcome wizard first time data folder hardware default model capabilities run setup again
The first time Lightsmith opens, setup takes the whole window: 8 steps, about 3 minutes. Back is on the left, the next action on the right, and optional steps have Skip.

- **Your name**: used in greetings. Optional.
- **Data folder**: where chats, memory and models are stored. Avoid folders synced to cloud storage: models are large and change often.
- **Hardware check**: your GPU and memory decide which models run well.
- **Default model**: recommended for your hardware. You can add others later.
- **Capabilities**: voice, speech recognition and image understanding, each a separate download. Optional.
- **Privacy**: choose what may leave this computer, such as web search.
- **Review and download**: shows the total size before anything downloads. Downloads continue while you use the app.

Everything chosen here can be changed later in Settings. To run setup again, open Settings, Advanced, and press Run setup again.
See also: #privacy, #settings

## Connection status {#connection}
words: brain connected starting not connected port engine lamplight server offline status
Lightsmith's window talks to the brain: the program that keeps your chats, runs tools and starts the inference engine (Lamplight). The status at the bottom of the rail shows how that connection is.

- **Brain connected**: everything works.
- **Brain starting**: Lightsmith found no brain running, so it started one. It stops that brain again when you close the window.
- **Brain not connected**: the brain stopped or could not start. The line under the status says why, when it is known.

Lightsmith looks for the brain on port 7777. To use another port, start Lightsmith with --port and the number.
See also: #trouble

## Find anything {#find}
words: ctrl+k cmd+k search command palette jump go to open quick
Press Ctrl+K (Cmd+K on a Mac), or Find anything at the top of the rail, and type part of a name. The list shows pages first, then Lab tools, settings, chats and Help topics.

- **Up and Down**: move through the results.
- **Enter**: open the highlighted result. A click works too.
- **Esc**: close the box without opening anything.

Every word you type must appear in the name or its description, in any order and any case. Settings also match their old names from Bob, so "Hands" finds Tools and permissions. Plugin pages appear as soon as the plugin is installed.

Nothing typed here is sent anywhere.
See also: #keys

## Keyboard shortcuts {#keys}
words: keys hotkeys keyboard shortcut f1 ctrl cmd enter escape
On a Mac, use Cmd where a shortcut says Ctrl.

- **Ctrl+K**: Find anything.
- **F1**: opens Help at the topic for the page you are on.
- **Enter**: sends your message. Shift+Enter starts a new line.
- **Esc**: closes Find anything, a dialog or a menu.
- **Tab**: moves to the next control.
See also: #find

# Chat

## Chat {#chat}
words: conversation message ask new chat list history search chats pinned
Type a question or describe a task and press Enter. The reply is written as it arrives; Stop ends it early.

- **Chats**: the edge beside the main menu. Rest the pointer on it, or click it, and your chats slide out: pinned first, then the most recent. Search chats filters them by title. The list goes back when the pointer leaves, when you pick a chat, or on Esc.
- **New chat**: starts an empty conversation. The previous one stays in the list.
- **Incognito**: starts a chat that is never saved. See Incognito chats.
- **Effort**: how much work the assistant does before it answers.
- **Answers**: who answers in this chat. See Specialist for a chat.
- **Attach images**: add images to your message.
- **Dictate**: speak instead of typing.

Find anything (Ctrl+K) also opens a chat by its title.
See also: #effort, #chat-specialist, #reasoning, #approvals, #walk-through, #messages, #attach

## Incognito chats {#incognito}
words: incognito private guest chat nothing saved no memory friend visitor secret
Open Chats and press Incognito beside New chat. To hide the button, turn off Incognito chats in Settings, Chat. In an incognito chat:

- Nothing is written to disk. It isn't in the chat list, Topics or search, and it is gone when you open another chat or close Lightsmith.
- The assistant doesn't read or write memory, and can't save notes or procedures from it.
- The log says that an incognito chat was started, never what was said.

Files, images and sounds you ask for are still saved in their usual place. Anyone at this computer can still open your other chats; the passcode lock is for that.
See also: #chat, #privacy

## Long chats: Sum up and carry on {#sum-up}
words: long chat full memory context percent meter sum up carry on summarize summary compact shorten forget
Memory, at the top of a chat, shows how much of the model's memory the chat filled on the last reply. From 70%, older tool results are cut to make room, and **Sum up and carry on** appears above the message box.

Press it to replace the older part of the chat with a short summary for the model. The last 6 messages stay word for word and you continue in the same chat. Nothing is deleted: the older messages stay in the chat's older file. In an incognito chat the summary is held in memory only.
See also: #chat, #incognito

## Effort {#effort}
words: low medium high max minimus medius magnus maximus workflow review planning slower faster
Effort sets how much work the assistant does on your next messages. Higher Effort runs more steps, such as planning and review, and thinks longer on them. It starts at Low each time Lightsmith opens.

- **Low**: answers directly with the default model. Nothing extra loads.
- **Medium**: a larger model works on the request. No second check.
- **High**: a larger model drafts the answer, then the review model checks it. Code is fixed and checked again until the review is satisfied. Slower.
- **Max**: like High, and for code the review model also checks the research and the plan. Slowest.

With Effort on one model turned on (Settings, Agent), the levels change how the default model works instead of which models run: Low answers without planning, Medium plans first, High also reviews and improves the work until the review is satisfied, and Max checks the plan and reviews the whole.

High and Max are still being tuned. They work; Medium is recommended for now. In Gaming mode Effort stays on Low, to keep the GPU free.
See also: #chat

## Specialist for a chat {#chat-specialist}
words: answers automatic specialist coding spreadsheets research images review hat who answers
Answers, beside Effort, sets who answers in this chat.

- **Automatic**: the assistant answers, and hands a job to a specialist when one fits.
- **Coding, Spreadsheets, Research, Images & video or Review**: every message in this chat goes straight to that specialist, with its tools and instructions.

Each chat keeps its own choice, and you can change it at any time. It applies from the next message.
See also: #chat, #effort

## Reasoning and steps {#reasoning}
words: show reasoning thinking steps drafts trace panel how it got there
While a reply is written, a panel above it shows what the assistant is doing: its reasoning, the tools it calls and the drafts it makes. When the reply is done, the panel folds into one line, such as "Worked for 12s · 3 steps". Press it to open it again.

Turn the panel off with Show reasoning in Settings, Chat.
See also: #chat

## Approval cards {#approvals}
words: allow deny approve permission card ask confirm tools files command autonomy allow all ticked today
Before the assistant does something outside its own folder, or uses a tool that asks first, it shows a card with exactly what it wants to do: the files, the command or the change. It waits for your answer.

- **Allow**: this once.
- **Allow the rest of this job**: the same kind of action is allowed until this job ends. The next job asks again.
- **Allow here today**: that exact command, in that folder, runs without asking until midnight. Only on command cards, and only when Allow for today is on (Settings, Tools and permissions; off by default).
- **Deny**: the assistant does not do it and continues without it. You can give a reason.

When a job needs several approvals, they arrive on one card, so you see the whole job first. Each step has its own tick box: Allow all, Allow ticked, or Deny all. Anything not on the card still asks on its own. Tools from packs made by someone else always ask.

If you don't answer a card within 3 minutes, that is not a no. The step is left, the job carries on with the rest, and the task then waits in Activity: Continue asks you again.

When the assistant has to choose something on its own, the choice is listed under the answer as Decided without asking, with the other options and how to change it.

A card from a job in another chat shows above the conversation, with Open that chat.
See also: #privacy

## Walk-through card {#walk-through}
words: walkthrough step by step sign in api key token password bios admin steps guide
Some steps only you can do, such as signing in, getting a key from a website or changing a BIOS setting. Ask the assistant to walk you through it, and a card shows the steps one at a time.

- **Open**: opens the page for that step.
- **Run** or **Copy**: for a step with a command. Run needs Run programs and scripts turned on (Settings, Tools and permissions) and never runs as administrator.
- **A box**: for a value the assistant needs. A key, token or password is saved locked on this computer; the assistant only learns that it was saved.
- **Done**: goes to the next step. A step that can't be undone asks for a second press.
- **Stop**: ends the card. The assistant hears which steps were done and carries on with what it can.

The card waits up to an hour.
See also: #approvals, #privacy

## Message actions {#messages}
words: try again retry edit delete copy versions undo changes save as a test lesson redo menu
Point at a message to show its menu.

- **Copy**: the whole message.
- **Read aloud**: reads a reply with the assistant's voice.
- **Try again**: on the latest reply. The reply is replaced with a new answer to your last message.
- **Edit**: on your message, change it and send it again. On an earlier message, the reply and everything after it are replaced. On a reply, changes the words only; nothing is sent.
- **Delete**: your message goes with the reply to it; a reply goes alone. You are asked once first.
- **Undo changes**: puts back the files, notes and memory that your message's turn changed.
- **Save as a test**: on a reply, keeps the exchange as a test the Lab can run again.
- **Save as a lesson**: on a good reply, adds your question, every step and the answer to the Lab's lesson set for chats, ready to teach a model. It stays on this computer. A question can be a test or a lesson, not both.

Nothing replaced is lost: earlier versions stay under the message. Try again, Edit and Delete need Message actions on (Settings, Chat; on by default) and wait until the reply being written is finished.
See also: #chat

## Images, dictation and reading aloud {#attach}
words: attach image picture png jpeg webp drop paste dictate microphone voice speak read aloud speaker
- **Attach images**: PNG, JPEG or WebP, up to 4 per message and 15 MB each. You can also drop them on the window.
- **Dictate**: press, speak, then press Stop and send. The brain transcribes what you said and sends it.
- **Read aloud**: turn it on to have each finished reply in this chat read aloud; press it again to turn it off. To hear one reply, use Read aloud in its menu. Read aloud in Settings, Voice, turns it on for every chat.

Dictation and reading aloud need the voice models from setup (Settings, Voice).
See also: #chat

# Pages

## Activity {#activity}
words: tasks queue jobs running now downloads pause resume stop retry reorder clear progress
Activity lists every task, what the model is doing now, and downloads.

- **Tasks**: every message you send in Chat becomes a task, and tasks run one at a time from the top. Open, Completed, Stopped or failed and All filter the list. Move up and Move down change what runs next; Pause holds a task, Resume continues it, Stop ends it, Try again starts a failed one over and Continue picks up an interrupted one. Remove takes a task off the list. Open Chat appears when a task waits for your approval.
- **Downloads**: models and engines you download, with progress, speed and time left. The top one downloads first. Pause keeps what has downloaded; Cancel deletes the partly downloaded file. How many download at once is in Settings, Models.

The badge at the top shows the model's state: Ready, Loading model or Working.
See also: #chat, #models

## Shared GPUs and tasks {#mesh-sharing}
words: mesh gpu graphics card share lend borrow split large model pool vram tasks jobs send accept another device computer link wifi band calibrate latency
Your Mesh devices can work together in two ways: one runs a model across several GPUs, or a device hands a whole task to another one. Both are off until you turn them on in Settings, Mesh, and both need Mesh access on every device.

- **Share a GPU**: turn on GPU sharing on the device that has the spare GPU. It says no while a game runs or its own model is loaded, unless GPU sharing may unload models is on. Starting a game takes the GPU back.
- **Run a larger model**: turn on Split large models on the device you chat on. The next model that does not fit there is split across the GPUs your other devices share. If none is free, it loads on this computer as usual.
- **Hand over tasks**: turn on Send tasks here and Accept tasks on the other device. A task this computer can't do, or one that would wait, goes to a free device. Its reply, approval cards and files come back to your chat.
- **What a task can reach there**: only the tools for that kind of task. It can't open files, run programs, set reminders or read the memory on the other device.
- **What is sent**: for a shared GPU, parts of the model and the numbers it works on. For a task, the task and the last few messages of the chat. Everything goes straight between your own devices.
- **Which device gets a task**: the rules under Device selection rules, then the order of your device list.

A split model sends every word over the network and back, so the link sets its speed. Mesh status in Settings, Mesh shows how far away each device is. Check links names a faster cable when there is one, and Calibrate finds the fastest Wi-Fi band on Windows.

- **A device shows Not reachable**: check that Lightsmith is open there and that Mesh access is on in both places.
- **A split model is slow**: press Check links in Mesh status. A network cable helps the most.
- **A task stays here**: no device that accepts that kind of task is free. Press Check again in Mesh status to see what each one accepts.
See also: #activity, #models, #settings, #privacy, #glossary

## Files {#files}
words: made files references shelf pictures characters scenes styles images documents audio preview show in folder
Files has two tabs.

- **Made files**: files created in chat, such as images, documents, audio and 3D models, with a preview. Open opens a file in its usual app; Show in folder shows where it is; Copy path copies its location.
- **References**: pictures of characters, scenes, styles and objects to use when generating images and video. Add pictures with Add pictures or by dropping them on the page: PNG, JPEG or WebP. Pictures are turned upright, resized to at most 2048 px, and camera details are removed.

Mention a reference's name in chat to generate images or video from it. Each reference has notes for the details to keep, such as clothing or colours.
See also: #chat

## Instant file search {#file-search}
words: find files by name everything locate index search fuzzy typo where is a file lost
Instant file search lets you and the assistant find files and folders by name in milliseconds, even with typos or letters left out. It is on by default; you can switch it off in Settings, Tools.

- **What it covers**: your home folder, or the folders you pick in Folders to index, plus every readable folder. Hidden folders, program caches and temporary files are left out, and you can add more in Folders to leave out.
- **Where you search**: press Ctrl+K and type part of a name; matching files show under pages and settings. Files, This computer, lists every match with Open, Show in folder and Copy path. Programs and scripts are never started from a search; use Show in folder.
- **What the assistant sees**: only files in its readable folders, never files that hold keys or passwords.
- **How it stays current**: the first index takes from seconds to a few minutes, depending on the number of files. After that, only folders that changed are read again, every two minutes, and the index is kept on disk so a restart doesn't start over.
- **Privacy**: the index stays on this computer. Switching the setting off deletes it.

It finds names, not text inside files.
See also: #tools, #privacy

## Models {#models}
words: download catalog fit gguf default model roles role sets hugging face token add a model file this computer memory
Models has three tabs.

- **On this computer**: the models you have, with Make default. Model files found in model folders that are in no list yet are shown too; add a GGUF file to use it for chat.
- **Catalog**: models to download, by category, each marked Fits, Partly in RAM or Too large for this computer. Downloads can be paused, resumed and cancelled. Check for new models reads the latest catalog.
- **Roles**: which model handles each kind of work, such as chat, coding or deep reasoning. Only models on this computer are listed.

Some models need a Hugging Face token. Add it in Settings, Models. Add a model file brings in a GGUF file you already have; Lightsmith checks it before it is used.
See also: #setup, #refusals, #glossary

## Answer without refusing {#refusals}
words: refuse refusal refusals decline no uncensored abliterated heretic control vector steering direction strength calibrate keep redo switch
Answer without refusing holds back a model's habit of declining while it runs. The switch is on the Models page, under On this computer, and applies to your default model. It is off until you turn it on.

- **First time**: Lightsmith asks before it starts. It tests the model with mild questions, finds the direction its refusals point in, and keeps the lowest strength that stops them. The estimate is 10 to 20 minutes, not yet measured, and chat waits until it's done.
- **Keep or redo**: compare the answers before and after, then choose Keep it on, Redo or Leave it off. After that it is a plain on and off switch for that model.
- **The model's file**: never changed, and nothing is downloaded. If the file changes, the model needs setting up again.
- **Already answers**: some models decline almost nothing as they are. Lightsmith says so and holds nothing back.

You are responsible for how you use the answers. It works for models on this computer's own engine, not for rented, borrowed or cloud models.
See also: #models, #glossary

## Gaming session {#gaming}
words: game games gaming session gpu graphics card free vram start close automatic resume jobs park
When a game starts, Lightsmith switches to the Gaming session: it frees the graphics card and sets the running job aside. When the game closes, it goes back to Normal and carries on with your jobs.

- **Turn it off**: Settings, Performance, Switch to Gaming when a game starts.
- **What it needs**: an NVIDIA card. On Linux, most games are not detected.
- **If you chose Gaming yourself**: closing a game doesn't change it back.
See also: #effort, #settings

## Rented GPUs {#rented}
words: rent hire cloud gpu runpod vast lambda openrouter together api key limit spending machine left running
Rented GPUs runs a large job on a model or a graphics card you rent, by the answer or by the minute. It costs money, and the chat goes to that service. It is off until you set it up in Settings, Models, Rented GPUs.

- **Set up**: turn on a service, add its key, set your limits and add a rental. Every limit starts at 0, which means nothing can be hired.
- **In chat**: press Rented GPU under the message box. The first message shows a card with the cost; nothing is hired until you press Hire it. After that it asks again once about $1 more is spent, or after you turn the switch off.
- **Machines**: a rented machine is stopped shortly after its last job, at your limits, on Stop and when you close the app. Lambda machines keep billing until the app removes them, so keep the app open while one runs.
- **Left running**: if a machine could not be stopped, it is listed in Settings, Rented GPUs, with a Stop button. Amounts shown are estimates; the service's bill is the record.
See also: #models, #privacy

## Chat heads {#heads}
words: claude anthropic openai gpt gemini google api key cloud chat head limit spending github token company
Chat heads are Claude, OpenAI and Gemini on your own key. Each one that is on has its own chat above your chats. They cost money, and what the chat reads goes to that company. They are off until you add a key in Settings, Models, Chat heads.

- **Key**: paste it, or choose a text file that holds it. The file is read again each time the app starts. Keys stay in the locked store on this computer.
- **Monthly limit**: each company has its own, $20 until you change it. A request that could pass it is not sent. Amounts are counted from list prices; the company's bill is the record.
- **Ask another head**: ask in any chat, such as "ask Claude to check this". The question and the answer are also kept in that head's chat.
- **GitHub**: a token here lets the assistant call GitHub's API for you.
See also: #rented, #privacy

## Lab {#lab}
words: models forge cut merge heal train evaluate test datasets console playground
The Lab is where models are made, cut, merged and tested. Each Lab tool, such as Forge, is listed on the left of the page; Find anything opens a tool by its name.

- **Teach with parents**: one model answers a set of jobs, the answers are checked, and stronger models rank the ones that passed. The result is a preference set the Forge can train on. Parents you pay for need the switch in Settings and a limit for the run.
- **Fit a big model**: for a model made of experts that is too big for your graphics card. It shows where the experts go, tests rerouting off and on, and makes an adapter that helps the experts that stand in. The adapter and reading from the drive are switched on for each model at the bottom of the page.
- **Rented jobs**: rents one RunPod GPU for one job: smaller files of a big model, experts cut out of one, or a chat with a model your computer can't hold. Press Check first; nothing is rented until you press Rent and run. The GPU is deleted at the end, at your limit and on Stop. If you close the app, the job goes on and Lightsmith picks it up when you open it again. In a chat, Good answer saves a lesson and Bad answer saves a test.
- **Before and after maps**: for a model made of experts that had some taken out. Pick the original, the cut model and the healed one. You get pictures of which experts are gone and how far the others moved, on one colour scale, in light and dark, ready for a model card. Use the BF16 files: rounding in small packed files looks like change. A made map can be deleted without touching the models.
- **Experts from several models** (Forge): 2 to 8 models of the same kind and size become one model that picks between them. It needs fine-tuning before use.

Lab work runs on your GPU and can take hours. A tool shows its own progress, and jobs continue when you switch pages.
See also: #find

## Tools {#tools}
words: hands blender 3d permissions folders allowed commands scripts file jobs custom tools mcp server schedules autonomy logbook sandbox
Tools lists what the assistant can use on this computer: allowed folders, saved commands, custom tools and MCP servers.

- **Allowed folders**: the folders the assistant may read and change.
- **Commands and scripts**: saved commands you can run yourself. Their output appears in Chat.
- **File jobs**: changes the assistant made to your files, each with Undo.
- **Custom tools**: tools the assistant made, and tool packs. They run in an isolated environment; Check sandbox confirms it still holds.
- **MCP servers**: a new server is added switched off. Press Check, then switch it on.
- **3D in Blender**: Install Blender add-on lets the assistant build models in a Blender window on this computer. It accepts requests from this computer only. Choose Smooth blend for one continuous surface, or Mesh for separate parts.
- **Schedules**: jobs set to run at set times. Run schedules while Lightsmith is closed adds a scheduled task for your account only, with no administrator rights.
- **Calendars and web services**: add them in Settings, Tools and permissions. Private links and keys are kept locked on this computer.
- **Check a password**: in Settings, Tools and permissions. It finds out whether a password has turned up in a known breach. Only the first 5 characters of its hash are sent; the password never leaves the window.

Every action is also written to the logbook.
See also: #approvals, #routines

## Routines {#routines}
words: automation workflow steps trigger n8n import approve canvas blueprint run schedule
A routine is a job you build from steps. Once you approve it, it runs by itself; the model is used only in Ask the model steps.

- **Build**: drag pins to wire steps together, right-click to add a step, use the wheel to zoom. Delete removes the selection.
- **Approve**: a routine runs only after you approve it. Any later change to its steps needs your approval again. A comment never needs approval.
- **Run, Test and Stop**: Test runs once with sample input, and steps that change things only say what they would do. Each run is kept with its result.
- **Versions**: roll back to an earlier version.
- **Import**: brings in a saved routine or an n8n workflow, switched off. Steps Lightsmith can't do are marked Needs replacing.
See also: #tools, #approvals

## Plugins {#plugins}
words: extensions add-ons catalog install update remove games optional features
Plugins add optional features to Lightsmith. Each plugin appears in the navigation rail only after you install it, and leaves when you remove it.

- **Catalog**: read only when you open this page or press Check again. Lightsmith makes no network call for plugins otherwise.
- **Install**: adds the plugin and its pages. Each entry says what access it needs.
- **Update**: shown when the catalog has a newer version.
- **Remove**: takes the plugin and its pages out. You are asked once first.

A plugin marked Not for this computer needs something this computer does not have.
See also: #start

## Files and models between devices {#mesh-files}
words: mesh send copy file folder model transfer laptop another device receive accept offer partial resume brain copying files and brains bob-net
Send a file, a folder or a model straight from one of your Mesh devices to another, with nothing in between.

Turn on Mesh access and Send files and models in Settings, Mesh, on both devices. Then open Files between devices there, choose the device, and choose a file, a folder or a model.

- **Accepting**: a card appears on the other device with the name, the size and the room left on its drive. Nothing is copied until someone presses Accept. An offer waits 10 minutes.
- **Where it goes**: files and folders go in From other devices, in the home folder. A model joins the other models, with its card and picture reader. Nothing is overwritten: a second copy gets a name of its own.
- **Stopping and resuming**: Stop keeps the part already copied, and Resume continues from there, also after a lost connection or a restart. The sending device keeps an offer for 3 days.
- **Checking**: every copy is compared with the original before it gets its final name. One that differs is thrown away.
- **Speed**: on Wi-Fi a copy stays under the Mesh speed limit, 400 Mbit/s unless you change it. A network cable has no limit. Copies wait while either device is in Gaming mode.

At least 10 GB always stays free on the drive. A folder can hold up to 2000 files; zip a larger one first. Links and empty files in a folder are left out.

- **The other device says it isn't taking files**: turn on Send files and models there too.
- **It can't be reached**: check that Lightsmith is open there, and that Mesh access is on in both places.
- **Can a model skip the download on a second computer?** Yes. Choose it under Model and press Send model.
See also: #models, #settings, #privacy, #glossary

## Settings {#settings}
words: preferences options configuration sections search reset defaults advanced
Settings are grouped into sections by what they do. Each setting has one sentence that says what it does.

- **Search settings**: finds a setting in any section, by its name, its description or its old name from Bob.
- **Advanced**: expert settings in each section sit in a folded group at the end.
- **Reset to defaults**: puts the section shown back to its defaults.

A change is saved at once, then read back, so what you see is what is in effect. A setting that would send data off this computer shows a privacy card first.

The settings reference in Help lists every setting with its default.
See also: #privacy, #find

## Telegram, Discord and email {#connect}
words: telegram discord bot token pairing code phone chat email account app password imap smtp moderation requests channel
Reach Lightsmith from a chat app through a bot of your own, or let it read your email. All of it is in Settings, Connectors, and off until you switch it on.

- **Telegram**: open Telegram setup, paste the token from @BotFather, then send your bot the pairing code. Only the paired account gets an answer.
- **Discord**: open Discord setup and requests, paste your bot's token and add the channels it may answer in. A message that starts with the wake phrase is a request, and waits for your Accept unless you turn on Accept requests automatically.
- **What others can use**: someone else's request uses only the job types you allow. It never gets your files, memory or settings.
- **Moderation**: the bot can act on floods, word lists and links. A kick or a ban always waits for you.
- **Email**: open Set up email and enter your address and an app password, which you make in your provider's security settings. Test reading and sending there.

**The bot stays on Reconnecting**: check this computer's internet connection. **The token was refused**: make a new one and paste it.
See also: #settings, #privacy, #tools

## Privacy {#privacy}
words: data leaves computer offline local web search cloud send network telemetry privacy card
Lightsmith runs models on this computer. Nothing leaves it unless a setting you turned on needs to, and each such setting shows a privacy card that says exactly what is sent, before it takes effect.

- **Web search**: only search queries and page addresses leave this computer.
- **Plugin catalog**: read only when you open Plugins or press Check again.
- **App updates**: checked only when Check for app updates is on (Settings, General; off by default). Installing always needs your click.
See also: #settings, #approvals

# Troubleshooting

## When something goes wrong {#trouble}
words: problem error fix broken not working crash failed help support
- **Brain not connected**: the line under the status names the cause. Close Lightsmith and open it again; it starts the brain if none is running.
- **The assistant can't look things up**: turn on Web search in Settings, Tools and permissions.
- **A setting says Not saved**: the brain kept the previous value. The line under it says why, when it is known; change the value and try again.
- **A page says a feature is not available yet**: that part of Bob has not moved to Lightsmith yet.
- **A plugin can't be installed**: Lightsmith's home folder must be known. Set LIGHTSMITH_HOME to the data folder.
See also: #connection

## Glossary {#glossary}
words: terms definitions meaning what is
- **Model**: the AI that writes the replies, stored as a file on this computer.
- **Default model**: the model used for chat unless a task needs another.
- **Context**: how much of the conversation the model reads at once, in tokens.
- **Incognito chat**: a chat that is never saved and doesn't use memory. See Incognito chats.
- **Sum up and carry on**: replaces the older part of a long chat with a summary. See Long chats.
- **Extended context**: a context longer than the model was trained for, such as 2M or 4M on Qwen 4. It needs much more memory and answers can be less accurate. Unproven in our lab, as we have yet to test.
- **KV cache**: the model's working memory for the context, kept in GPU or system memory.
- **Split model**: a model that runs across the GPUs of several Mesh devices because it does not fit on one.
- **Inference engine**: the program that runs a model. Lightsmith uses Lamplight, built on llama.cpp.
- **Brain**: the program behind the window that keeps chats, runs tools and starts the inference engine.
- **Tools**: actions the assistant can take, such as reading a file or running a command.
- **Pairing code**: a one-time code you send your bot so it knows which account is yours.
- **App password**: a separate password your email provider makes for one app.
- **MCP server**: a program that gives the assistant more tools, using the Model Context Protocol.
- **Control vector**: a small file that shifts how a model answers while it runs, without changing the model. Answer without refusing uses one.
- **Effort**: how much work the assistant does on a message. See Effort.
- **Rental**: a model or graphics card you pay an outside service to use. See Rented GPUs.
- **Plugin**: an optional feature from the catalog.
- **Mesh**: your own devices running Lightsmith, linked directly over Tailscale or your home network.
- **Picture reader**: the extra file (mmproj) that lets a model read images.
See also: #effort, #connection
