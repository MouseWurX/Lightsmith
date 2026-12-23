# Handoff: security jobs for training lessons

Asked by the owner on 22 Dec 2026: local models do CVE and security work overnight, as training material. Training
itself belongs to the Models project. Branch `claude/project-thread-kyrt3m`.

## What it is

- 25 public CVEs in pure-Python packages. The model gets the release before the fix, repairs it, and is graded on a
  clean copy by tests it never saw. Each job is tried twice: with the public advisory, and with only the kind of weakness.
- A job is kept only if the old release fails the security tests, the real fix passes them, and the other tests pass on both.
- A lesson is a run that finished by itself, checked its last edit, and passed. It is written to
  `out/lessons/security-repairs/` (`lessons.jsonl`, `toolsets.json`, `write.json`).
- The 12 repositories SWE-bench uses are left out, so benchmark tasks stay out of the lessons.
- No Docker needed: the model's code runs only inside the WebAssembly box.

## Where it stands (23 Dec 2026)

- Tested on Linux in the cloud: all 25 jobs proved, and the runner end to end with a stand-in model. Reading and
  writing outside the job folder and opening a connection were tried from inside and all failed.
- Not run on Windows, and not with a real model yet. The desktop run waits for the owner's typed go.
- How many usable lessons a night gives is unproven in our lab, as we have yet to test.

## Next step

1. On the desktop: `python -I run.py --check --only mako-2h4p restrictedpython-gmj9`, then queue the run.
2. Read some lessons by hand before handing the set to Models.

## What failed

- waitress-4f7p was rejected: the real fix did not pass its tests in the box.
- Packages whose tests need threads, sockets or a picture library can't be graded in the box.

## Code map locations

[ops/security-jobs/MAP.md](../../ops/security-jobs/MAP.md). The lesson format is read by `crates/brain/src/lab_filter.rs`.
