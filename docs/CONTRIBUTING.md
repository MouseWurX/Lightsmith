# Contributing to Lightsmith

Thank you for helping. You don't need to write code, and you don't need to ask first.

## Five-minute ways to help (no code)

- **Try it on your hardware.** Odd, old or unusual machines are the most useful: handhelds, small graphics cards,
  AMD or Intel cards, ARM laptops, Linux distributions we haven't seen. Open a
  [hardware report](https://github.com/MouseWurX/lightsmith/issues/new?template=hardware-report.yml) with what worked and what didn't.
- **Phones.** Tell us how the phone apps behave on your device (Android or iPhone), with the same report.
- **Translations.** Open an issue saying which language you'd like to help with; we'll point you to the text.
- **Words.** If a screen, setting or help page confused you, open an issue quoting it. Plain wording is a feature.
- **Bugs.** An issue with what you did, what you expected and what happened is a real contribution.

Everyone who helps is thanked by name in the README and in the release notes for the version that carries their
work (tell us if you'd rather not be named).

## Your first code change

1. Install Rust (stable) from [rustup.rs](https://rustup.rs).
2. Fork, clone, then build and test:

       cargo build --release --locked --workspace
       cargo test --release --locked --workspace

3. Make one change on a branch and open a **draft** pull request early. Drafts run no builds, so push as often as
   you like. Mark it **ready for review** when both commands above pass; that runs the Windows, Mac and Linux builds.
4. Say in the description what changed and how you tested it. A screenshot helps for anything you can see.

Looking for somewhere to start? Issues marked
[good first issue](https://github.com/MouseWurX/lightsmith/labels/good%20first%20issue) are small and self-contained.
Small fixes are welcome without an issue first. For something big, open an issue to talk it over.

## Working with AI agents

Using Claude, Gemini, Codex or another agent is fine, and so is saying so. Agents read [AGENTS.md](../AGENTS.md)
(the same rules every contributor follows). You are responsible for what you submit: read it and test it.

## The rules that matter most

The full list is in [AGENTS.md](../AGENTS.md). In short: a feature is on by default once it works (off only while it waits on a real speed or quality
result, or when it spends money or sends data out);
claims without a test say "unproven in our lab, as we have yet to test"; it works on Windows, Mac and Linux or says
where it doesn't; no emoji.

## Licence

By contributing you agree your work is shared under the project's licence (GPL-3.0, see [LICENSE](../LICENSE)).
