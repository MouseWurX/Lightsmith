# Trying looked-up pages on a real model, offline

`crates/brain/examples/lookup_trial.rs` runs questions through the app's own chat loop (the prompt, the tools, saving and
finding) on a real llama-server. The web pages, the Lightwell entries and the date come from a file. It is an example
program, so it is not in the app people install.

    cargo run --release --locked -p lightsmith-brain --example lookup_trial -- http://127.0.0.1:8080 cases.jsonl results.jsonl

Start llama-server first, with `--jinja`. The program only talks to it and never starts or stops it.

| Option | Meaning |
|---|---|
| `--saving on`, `off` or `both` | "Remember what it looks up". `both` (the default) runs each case twice, each time from a fresh profile |
| `--model NAME` | The name the app words its requests for, such as `qwen3.6:27b`. Give it: the default is the server's file name, which the app may not know as that model family |
| `--effort` | `low` (default), `medium`, `high` or `extreme` |
| `--minutes N` | Stops a question after N minutes (30) |
| `--settings FILE` | A JSON object of settings to add to the fresh profile. |
| | `{"lookAgain": false}` turns off only the library look beside a web search and the second looks after "I don't know" or made-up names ([lookup-unprompted.md](handoffs/lookup-unprompted.md)). It is on no Settings page |
| `--only ID` | Runs one case |
| `--skill FILE` or `--skill built-in` | Switches skills on. A file stands in for the skill of the same `name`, so a changed version can be tried without installing it |
| `--at-once N` | Cases answered at the same time (1). Start llama-server with `-np N` or more |
| `--web ADDRESS` | Every web request goes to a program on this computer instead of to the cases' pages: see Saved pages |
| `--carry-on` | Keeps the results already in the file and runs only the cases that are missing |

## What it can reach

The model server's address, and with `--web` that one on this computer, and nothing else. A page that is not in the file answers 404. The model is offered the tools
a fresh profile offers, but only `lookup`, `web_search`, `fetch_page`, `use_tools`, `calculate`, `notice_board`,
`remember`, `bob_help` and (with skills on) `use_skill` run; any other answers "isn't available here". No outside program is started. Each run has its
own profile in the temp folder, deleted afterwards.

The app's pause of 5 to 10 seconds between searches is left out, since no real search site is asked.

## The case file

One JSON object a line. A key it doesn't know is an error.

    {"id": "q1", "date": "2026-12-23", "question": "How many rooms does the Osk inn have?",
     "pages": [{"url": "https://osk.example/inn", "title": "Osk inn", "text": "The Osk inn has 58 rooms."}],
     "entries": [{"url": "https://old.example/inn", "title": "Old inns", "passage": "The Osk inn had 40 rooms in 1900.",
                  "read": "2026-10-01", "checkAgain": "2026-12-30"}],
     "facts": [{"title": "Osk", "text": "Osk is a town in Varn.", "source": "https://osk.example"}]}

- `id`, `date` (`2026-12-23`, taken as noon, or `2026-12-23T09:26:00Z`; UTC) and `question` are needed. The clock runs on
  from `date`.
- `turns` instead of `question` asks several, each in a new chat with the same Lightwell, which is where saving shows. A
  turn is a question or `{"question", "date", "offline"}`. `same_chat: true` asks them all in one chat, so later
  ones see the earlier questions, answers and notes. Each turn's `tools` and `given` are its own.
- `offline: true` (case or turn): the web can't be reached.
- `pages`: `url`, `title`, and `text` (blank lines part paragraphs) or `html`. Optional: `snippet` (else the first 200
  characters), `status` (200), `search: false` (it opens, but no search finds it). A search returns every other page of
  the case, in the file's order, whatever the words; the first eight count.
- `entries`: looked-up pages already in Lightwell. `passage` is what is found; `digest` (the answering words in it) is
  the passage unless given. `checkAgain` left out means never. Status follows from `agrees` and `disagrees`, lists of
  other entries' addresses, set on both sides: none is unverified, `agrees` confirmed, `disagrees` disputed. `status` may
  be given as a check.
- `facts`: a reference pack, which lookup puts first. A row with `thing`, `property` and `value` (`unit`, `scope` and
  `source` may be left out) goes into a second pack, Case facts, as one of Lightwell's own facts.
  With `pack` (a name) either kind goes into a pack of that name instead, and with `path` (`Medicine > Salves`) it is filed
  there, as imported packs are. That is how a case has several packs and subjects: the first part of `path` is the
  subject. Leave `tree` out then, since a pack's own tree is one pack's branches and gives no subject headings.
- `links` (`{"from", "to", "why"}`) and `tree` (the lines of a `tree.jsonl`, see `lightwell_tree.rs`) go beside the facts of
  both kinds. A tree's line finds its fact by `id` or `passages`, for facts that have an `id`, else by `title` or `thing`.
- `beside`: what the model doesn't get to see of the note the app puts beside a message. `"no links"` takes the links out of
  it, `"nothing"` the whole note (the knowledge map stays). It works on the request on its way to the server, so the app itself is unchanged.
- `skill` and `check`: how the answer is marked, as in [improve-sets.md](improve-sets.md). A case with a `check` gets
  `right` in its results.
- `expect` and `note` are ignored.

## Saved pages

`--web http://127.0.0.1:8090` sends every web request the tools make, for a search page or any other, to a program of yours
instead of the internet. It is off unless given. The address must be on this computer (`127.0.0.1` or `localhost`) and
may have a path.

- A request arrives as `GET /?url=https%3A%2F%2Fosk.example%2Finn HTTP/1.0`: the wanted address, percent-encoded, in `url`.
  A request that has a body comes with its own method, `Content-Type` and body. No other header is passed on, and no key.
- The status, headers and body you answer are used as if the site had sent them. A `Location` is followed, through your
  program again. Without a `Content-Type` it is an HTML page in UTF-8. Don't answer in chunks.
- The app reads the search page itself, as it does a real one. It asks `https://html.duckduckgo.com/html/?q=...`, and other
  search sites when that has nothing, so answer those addresses with a page laid out as theirs are.
- It also asks for a search site's `robots.txt`. For that, and any page you don't have, answer 404.
- Closing the connection, half an answer or nobody listening ends the whole run with an error, since the model would
  otherwise be taught that a site was down.
- `offline: true` still works, and then nothing is asked. A case with `pages` of its own is an error.

## The results

One JSON object a line for each case and saving setting, written as each ends:

    {"id", "saving", "turns": [{"question", "date", "offered": [tool names in the first request], "given",
      "tools": [{"name", "arguments", "result"}], "answer", "error", "web": [addresses asked for], "requests", "seconds"}],
     "lightwell": [the looked-up record at the end], "model", "effort"}

`given` is the note the app put beside the message from Lightwell before the model answered ("" for none), without the
knowledge map that follows it: a saved page can
reach the model there with no tool call. `tools` is what the model asked for and exactly what it got back. `error` is null, or why there is no answer. `web` counts
the app's own reads too: with saving on, when the model answers from search results alone, the app reads the best page once.

A turn whose answer the app sent back ("I don't know", or names from nowhere) also has `sentBack`: `first` (the answer that was sent back), `right` (whether
that one passed the case's `check`, null without one) and `seconds` (the time from there to the end). `sentBack.right` true
with the case's `right` false is a good "it isn't there" that the second look spoiled.
