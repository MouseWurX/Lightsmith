# Running a list of coding jobs on its own

`crates/brain/examples/coding_jobs.rs` does a list of coding jobs one after another with nobody watching, through the
app's own chat loop on a real llama-server. Each job has a new empty folder, the file tools and run_command. A job has no
time limit. Its folder and its whole chat are kept. It is an example program, so it is not in the app people install.

    cargo build --release --locked -p lightsmith-brain --example coding_jobs
    target/release/examples/coding_jobs --check OUT --tools C:\tools\python --try "python --version"
    target/release/examples/coding_jobs http://127.0.0.1:8080 jobs.jsonl OUT --model qwen4:35b --tools C:\tools\python

Start llama-server first, with `--jinja`. The program only talks to it and never starts or stops it.

| Option | Meaning |
|---|---|
| `--check OUT` | Only tries the sandbox, with no model |
| `--try COMMAND` | With `--check`: runs this in the sandbox too, split at spaces. Again for more |
| `--tools DIR` | A folder of programs the commands may read and start. It and its `bin` go first on PATH. Again for more |
| `--env KEY=VALUE` | More for the commands' environment, such as `GOROOT`. Again for more |
| `--model NAME` | The name the app words its requests for. Give it: the default is the server's file name, which the app may not know as that model family |
| `--effort` | `low`, `medium`, `high` (default) or `extreme` (Max in the app) |
| `--command-minutes` | The most one command may take: 1, 5, 15, 30 (default), 60 or 120. It ends a program that hangs, not the job |
| `--memory-gb N` | The most memory one command and all it starts may hold together (4). Windows only |
| `--settings FILE` | A JSON object of settings for each job's fresh profile. What keeps a job in its box can't be changed |
| `--only ID` | One job |

## The jobs

One JSON object a line. `id` names the folder (letters, digits, `-`, `_`), `job` is what to do, `note` is ignored.

    {"id": "snake", "job": "Write a snake game in Python with tests, and run the tests."}

The app adds one line to the job: where its folder is.

## What it leaves

    OUT/results.jsonl        one line a job, written as it ends: answer, error, commands, requests, tokens, seconds
    OUT/<id>/work/           the job's folder
    OUT/<id>/chat.jsonl      the whole chat, written as it goes: every message the model got, every reply with its
                             reasoning and tool calls, each tool result whole
    OUT/<id>/tmp/, profile/  the commands' temp folder and home, and the app's own files for the job

Run the same line again to carry on: jobs with a line in `results.jsonl` are left alone. A job that was cut off starts
again in a new folder, and its old one stays as `<id>.stopped-1`. When the model server stops answering, the run ends and
that job isn't counted. A job that ends with an error while the server is well is counted; take its line out to run it again.

## The sandbox

Each command runs in a sandbox that sees the job's folder, its temp folder, what the system itself has installed and the
`--tools` folders (read only). It has no internet, and can't reach programs on this computer either. The file tools are
kept to the job's folder by Lightsmith. Other tools answer that they aren't available.

Before the first job, a program is run inside that tries to read and write a file outside, list your home folder, and reach
this computer, the internet and a web address. If it gets anywhere, or can't be run, no job starts. A command whose
sandbox can't be started doesn't run.

- **Windows:** an AppContainer (`data/win-offline.cs`, built by the C# compiler that comes with Windows; no administrator
  needed). Each run has its own, so it has none of the folders another was given. The job's folder is opened to it when the
  job starts and closed when it ends. Giving it a `--tools` folder changes that folder's permissions, and they are put back
  at the end (after a run that was cut off: when the next one starts on the same OUT). Programs under Program Files can be read
  without that; programs in your own user folder need `--tools`.
- **Linux:** bubblewrap (`bwrap`), which must be installed. `--memory-gb` does nothing there.
- **Mac:** not available, so no job starts.

A program with a window can still show it on the screen.
