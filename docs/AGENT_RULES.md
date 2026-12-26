# Rules for agent briefs

Every work-package brief points the agent at this file (it expands PLAN §8.2). Replace `<scratch>` with a private scratch folder per package and `<git-updater clone>` with a read-only clone of the spec.

From Phase 4 on, these rules apply in full to code that installs, replaces or deletes things.
Window work follows the lighter process in PLAN §7; rules 7 to 9 and 12 still apply to it.

## Rules
1. **The spec is git-updater @ `e91c02d232be844b01e99edc4f7f6cd07c21c01e` plus the golden fixtures in `fixtures/`.** Port the behaviour, not the code structure. If the JavaScript and the fixtures disagree, stop and report. A clone of the JS is at `<git-updater clone>`. It is read-only: never modify it.
2. **The only allowed departures are in `docs/decisions/D8-parity-deviations.md`.** Override a deviating fixture case inside the Rust test, with a comment citing the D8 ID. Never edit a fixture file.
3. **Anything suspicious that D8 doesn't list is reproduced exactly** and listed in your report.
4. **Revert the fix and expect red.** For a sample of your tests (at least one per function), break the behaviour, show that the specific test fails, then restore it. Report which ones you did.
5. **Pin every input.** Never read the platform, arch or OS release from the host. An assertion that passes on empty output is a bug. Every fixture case must be executed: count the cases you ran against `fixtures/index.json` and assert the count in the test.
6. **Stay inside your module or crate.** Changing another crate's public API, or an O1 contract outside your module, means stopping to report. Adding a dependency to your own crate is fine; put new third-party versions in `[workspace.dependencies]` in the root `Cargo.toml`, and mention that in the report.
7. **Before reporting**, run these from the worktree root, and they must pass: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`. If you add a dependency, run `cargo update -p <crate>` or `cargo generate-lockfile` once so `--locked` passes. Remove the module's `#![allow(unused_variables)]` and every `todo!()` you own.
8. **Commit, push and open a PR.**
   - Make focused commits on your branch. End every commit message with this line, exactly: `Co-Authored-By: Claude <your model> 5.5 <noreply@anthropic.com>` (Sonnet or Opus, whichever you are)
   - `git push -u origin <branch>`, then `gh pr create -R PlayingKarrde/molt-updater --base main`.
   - End the PR body with this line, exactly: `🤖 Generated with [Claude Code](https://claude.com/claude-code)`
   - **Do not merge.** Do not touch other branches or worktrees.
9. **Privacy.** Use no personal paths, usernames or emails in code, tests or docs. Use the neutral paths the fixtures use.
10. **Report** (your final message), with these items:
    - the PR URL and the head SHA
    - what was done, and what was **not** done
    - every deviation from the JS, with its D8 ID
    - suspicious behaviour you reproduced but that D8 doesn't list
    - the revert-and-expect-red checks you ran
    - the fixture case counts you executed against the index
    - any new dependencies

## Additions (Phase 2 onward)
11. **Build on what is merged.** `docs/STATUS.md` says what main contains and which phase is next. Call existing crates; never re-implement them. Read `docs/decisions/` (D8 lists every allowed departure, D9 the portable swap, D10 the engine) and the `docs/PLAN.md` sections your brief names before you start.
12. **IO is real.** Tests never touch the user's real folders, keyring, registry or config. Use temp dirs and the `MOLT_*` env overrides or explicit paths. Serialise tests that change process-global state, or avoid that state.
13. **Network and OS-specific tests.** Live-network tests exist only as `#[ignore = "live: <why>"]`; run them once and report. OS-specific code sits behind `cfg(target_os)`, compiles everywhere, and CI (Windows, macOS, Ubuntu, Fedora) is the judge. If the agent runs on one OS only: say what CI must prove.
14. **Parallel agents** work in other crates. Stay in your files. Expect `Cargo.toml`/`Cargo.lock` conflicts; the coordinator resolves them.
15. **The O1 contracts** (`Platform`, `ReleaseSource`, `SecretStore`, `FsOps`, `Clock`, and molt-engine's `Command`, `Query`, `Reply`, `Ack`, `Event`, `EngineHandle`, `EventStream`, `channel()`, `event_channel()`, `protocol`) are the API. If one is wrong for what you need, you may change it only if you are O5 and you list every change in the report; everyone else stops and reports.
16. **Scratch files** go only in `<scratch>/<your-package>/`.
17. **The user's real git-updater config** (`~/.config/git-updater/`) may be read only by copying it to your scratch folder first. Never write to it, never commit or quote its contents, and report only counts and outcomes.
