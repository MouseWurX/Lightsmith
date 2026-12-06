# Releasing Lightsmith

The whole release process, written down so any person or agent can run it without help from memory or chat.
If a step here is wrong or missing, fix this file in the same pull request as the release.

**A release needs the owner's go.** Everything up to step 6 can be done without asking; step 7 (tag and publish)
waits for an explicit yes from the owner for that version.

## Where things stand

| Piece | State |
|---|---|
| Tests and builds on Windows, Mac and Linux (`build.yml`) | Working |
| Preview kits as a GitHub pre-release with `SHA256SUMS.txt` (`kit.yml`, "preview" ticked) | Working |
| One version number for the whole workspace | To build: crates each say `0.1.0`; move to `[workspace.package]` |
| Pinned Rust toolchain (`rust-toolchain.toml`) | To build |
| Release workflow (`release.yml`): tag in, signed release out | To build, following this file |
| Signed checksums (GitHub artifact attestations) | To build, in `release.yml` |
| Windows and Mac code signing | Not yet: SignPath Foundation asked us to reapply with more public visibility |

Until `release.yml` exists, only preview kits ship. Do not hand-upload release files.

## Versions

- One version for everything, `MAJOR.MINOR.PATCH`, set once in the top `Cargo.toml` (`[workspace.package] version`)
  and read by every crate (`version.workspace = true`) and by the Mac `Info.plist`.
- Before 1.0: `0.MINOR.PATCH`. PATCH for fixes, MINOR for new features. From 1.0: MAJOR only when users must do
  something (for example, a new install).
- The tag is `v` plus the version (`v0.2.0`), on the release commit on `main`. A tag is never moved, deleted or reused;
  a bad release is followed by a new version.
- Test builds are `preview-<short commit>` pre-releases, never "Latest".

## Release notes

Each release has `docs/releases/vX.Y.Z.md`. `CHANGELOG.md` at the top holds the newest ten, newest first. Format
(the same plain style Bob used):

    # Lightsmith X.Y.Z

    One line: what this version is about.

    ## New
    - **Name of the thing.** What it does for you, where to find it, and on which systems.

    ## New, off until you switch them on
    - **Name.** What it does and where the switch is.

    ## Fixed
    - **What now works.** What went wrong before, in plain words. Thank you to NAME (github-login), who found it (#N).

    ## Docs

    **Where it works:** Windows, Mac and Linux (say where it doesn't).

Rules: second person, plain words, no emoji. Untested claims say "unproven in our lab, as we have yet to test".
Credit every outside contributor by name in the note and add them to the README's thank-you list.

## Steps

1. **Branch.** `release/vX.Y.Z` from the newest `main`.
2. **Bump the version** in the top `Cargo.toml`, run `cargo build --locked` so `Cargo.lock` updates, commit both.
3. **Write the notes** (`docs/releases/vX.Y.Z.md`) and update `CHANGELOG.md`. List every merged pull request since
   the last tag: `git log --oneline vLAST..HEAD`.
4. **Open the pull request** and mark it ready. `build.yml` must pass on all three systems. A failed check stops the
   release; fix it on the branch, never skip or disable a test.
5. **Build a preview kit** from the branch: Actions, Kit, Run workflow, with "preview" ticked. This publishes
   `preview-<commit>` with `SHA256SUMS.txt`.
6. **Hardware test** the preview kit, in the order below. Record each result in the pull request (device class,
   system, model, tokens a second, pass or fail). Any fail stops the release.
7. **Owner's go.** Ask once, linking the pull request and the hardware results. On yes: merge, then tag the merge
   commit `git tag -a vX.Y.Z -m "Lightsmith X.Y.Z"` (`-s` instead of `-a` if you have a signing key) and push the tag. `release.yml` does the rest.
8. **Check the published release** (see "Checking a download" below) on one Windows machine: download, verify the
   checksum and attestation, open it, send one chat message.
9. **Announce**: link the release notes. Close issues fixed by it, thanking reporters.

## Hardware test sequence

Cheapest and most likely to fail first. Stop at the first fail.

| # | Machine | What to check |
|---|---|---|
| 1 | CI (Windows, Mac, Linux) | Tests, build, kit starts with the stand-in brain |
| 2 | Windows laptop with a small card (6 GB) | Install, first-run setup, a model that spills to RAM loads and answers |
| 3 | Windows desktop with a 16 GB card | Large model on the card, tokens a second no worse than the last release |
| 4 | Handheld with shared memory (16 GB) | Memory at rest and during a chat, no worse than the last release |
| 5 | Mac (Apple Silicon) | Opens (right-click, Open while unsigned), chat answers |
| 6 | Linux | Opens, chat answers |

Record the numbers; a slower release says so in its notes or does not ship.

## Reproducible builds

Anyone building the tagged commit should get the same programs. What makes that true:

- `--locked` on every cargo command, so `Cargo.lock` decides every dependency.
- `rust-toolchain.toml` pins the exact Rust version (to add).
- Every GitHub Action is pinned to a full commit SHA.
- `release.yml` builds with `SOURCE_DATE_EPOCH` set to the tag's commit time and
  `RUSTFLAGS="--remap-path-prefix=$PWD=."` so file times and build folders don't leak into the programs.
- `release.yml` builds the Linux kit twice and fails if the two `sha256` sums differ.
- Bundled downloads (such as Node) are checked against their publisher's checksums before they go in a kit
  (`kit.yml` already does this).

## Checksums and signing

Every release carries `SHA256SUMS.txt` listing every file. `release.yml` signs it, and every file, with
[GitHub artifact attestations](https://docs.github.com/actions/security-for-github-actions/using-artifact-attestations)
(`actions/attest-build-provenance`, keyless Sigstore signing). That proves the file was built by this repository's
workflow from the tagged commit, with no signing key for anyone to lose.

### Checking a download (for users, also in each release's notes)

    sha256sum -c SHA256SUMS.txt --ignore-missing          # Linux
    shasum -a 256 -c SHA256SUMS.txt --ignore-missing      # Mac
    Get-FileHash .\lightsmith-kit-windows-x64.zip         # Windows: compare with the line in SHA256SUMS.txt
    gh attestation verify lightsmith-kit-windows-x64.zip -R MouseWurX/lightsmith

### Code signing (when available)

Windows: SignPath Foundation (free for open source) once they accept a reapplication, or Microsoft Artifact Signing;
both slot into `release.yml` behind a repository variable, off until set up. Mac: Apple Developer ID and notarization,
the same way. Until then each release's notes say how to open an unsigned program.

## If a release is bad

Don't delete it. Edit its notes to say what's wrong, mark it pre-release so it is no longer "Latest", and ship a
fixed PATCH version through the same steps.
