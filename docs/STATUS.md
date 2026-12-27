# Status and handoff

Where the work stands, so it can be picked up on any machine. Update this file at the end
of each phase. The plan is `docs/PLAN.md`; agent briefs follow `docs/AGENT_RULES.md`.

## Done

| Phase | What | Where |
|---|---|---|
| 0 | O0 repo, O1 contracts, O2 GUI toolkit (Slint, D1), U1 UX spec, F1 fixtures, U2 design system | main |
| 1 | Pure core: molt-core, molt-catalog, molt-platform parsing and detection | main (#12) |
| 2 | IO layers: molt-store, molt-import, molt-github, archives and installers, the D9 swap, Windows and Linux platforms | main (#21, `12f11c0`) |
| 3 | O5 engine, S11 CLI, S12 benchmarks, wired together | main (#25, `153ba1b`) |

## Next

1. **R3, the Phase 3 gate review: PASS WITH FIXES**, one check left. The bugs it found are
   fixed, each with a test in `crates/molt-engine/tests/review_r3.rs` (the exit code: in
   `apps/molt-cli/tests/cli.rs`):
   - parallel portable updates overwrote each other's `state.json` records (HIGH);
   - a second job could start its swap while startup recovery was still undoing journals
     (HIGH);
   - an update queued while its category's folder changed went into the old folder;
   - a running Molt never saw what another Molt installed, and installed it again;
   - an app updated outside Molt kept showing the version Molt last installed;
   - the installer watcher gave up at once for apps whose listed version has extra parts;
   - two installers with the same file name replaced each other;
   - `molt update` exited 0 when a rate limit stopped it (git-updater: 1);
   - a rate-limit pause before a download showed the row as downloading; a release file's
     name wasn't checked before it was used as a file name (D8-F26).

   Live on macOS: install, update with user files kept, a run killed while downloading and
   run again, and a check, on two throwaway apps (a `.dmg` and a `.zip`). **Left: the same
   live run on Windows and Linux.** Also open:
   - Not done in O5: retrying an installer elevated (`open_installer_elevated` isn't in
     the `Platform` trait), watching `config.json` for outside edits, `releases_behind`.
   - Reproduced from git-updater: when the process list can't be read, an app counts as
     not running, so its folder can be swapped under it.
2. **O4, the macOS platform**, is done, measured on macOS 27.0.1 (Apple silicon). The
   untrusted-certificate error code (R2 F13) is confirmed there too. Two real vendor images
   (Rectangle 2.0.7, IINA 1.5.2) were unpacked, their signatures still valid, and
   unmounted. The licence and `.pkg`-only cases were checked on images the tests build, not
   on a vendor's. To try more images, put them in a folder and run
   `MOLT_VENDOR_DIR=<folder> cargo test -p molt-platform --lib live_vendor -- --ignored`.
3. **Phase 4, the GUI: a first rough window works** (branch `window`), run on macOS only so
   far. It has the grouped list, search, filters, categories, details with release notes,
   check, update, install, cancel, skip, pause, the download chooser, add app, import from
   git-updater, settings, and a quit that lets installs finish. Seth tries it and it
   is adjusted from there (PLAN §7).
   - Settings has General, Folders & categories, GitHub access, Updates, Import and Advanced. Changing the
     portable apps folder can move the installed apps, with undo (tests:
     `crates/molt-engine/tests/settings.rs`).
   - Categories can be created, renamed, given another folder, reordered and removed, from the
     sidebar or Settings. Apps move between them by dragging to the sidebar, by right-click, with
     Ctrl/Cmd+Shift+M or from the details; portable apps' files move too, with undo (tests:
     `crates/molt-engine/tests/categories.rs`).
   - Apps are put in order by dragging within their category, with Alt+↑/↓ or by right-click.
     Dropping on another category's rows does nothing, so a near miss never moves files.
   - Clicking a heading sorts by it (App, Owner, Released, Status), within each category; a third
     click gives the user's own order back. The order stands still while jobs run.
   - The window comes back as it was left: size, place, sort, collapsed categories and whether the
     details show (`src/view.rs`, `window-state.json`).
   - Activity lists what Molt did, newest first, with search, filters, copying and clearing (with
     undo); an app's details show its last five entries. A check of several apps is one entry, and
     a check that finds one app up to date isn't logged (tests: `crates/molt-engine/tests/activity.rs`).
     Of the design (`docs/ux/screens/activity.md`), these aren't logged yet: changed settings, the
     token, rate limits, how an installer window ended, and hand edits of the config. "This batch"
     isn't a filter: a message's View opens the newest entry instead.
   - Not built yet: editing an app's repository or folder,
     dragging categories to reorder them, scrolling the list while dragging, stopping a second
     copy from starting, self-update.
   - Slint's royalty-free licence needs its badge shown: it is in the About dialog.

## Running the window

- `cargo run --release -p molt-updater` runs the real thing, with Molt's own config.
- `cargo run -p molt-updater --example demo` runs it on made-up apps: nothing is downloaded,
  installed or saved, and every state and button can be tried.

## Testing the CLI on your own apps

There is no `molt import` command (import is part of the GUI, S17). To try the CLI on a
real git-updater setup, build a scratch importer with `molt_import::source_from_file`,
`map`, `apply`, then `Store::save_config` and `save_state`, writing into a folder of its
own. Point `molt` at that folder with `MOLT_CONFIG_DIR` and `MOLT_DATA_DIR`. Keep that
folder out of the repo: it holds personal paths. Set `GITHUB_TOKEN` (for example
`export GITHUB_TOKEN=$(gh auth token)`), or GitHub allows only 60 requests an hour and a
check of 23 apps uses about 24. Use `--dry-run` until the live run has passed on that OS.

## Open caveats

- `system-proxy` is untested on Windows and macOS; PAC isn't supported.
- macOS, same as git-updater: a portable app must be a `.dmg` or `.zip`, so a command-line
  tool that ships only `.tar.gz` for macOS (ripgrep) fails with "no macOS portable asset".
- macOS, same as git-updater: a disk image is refused for holding a `.pkg` only when it
  holds nothing else. A `.pkg` beside a readme is copied out as if it were a portable app.
- `hdiutil` is deprecated in macOS 27 in favour of `diskutil image`. It still works.
- The live keyring test (`molt-store`, ignored `live:`) has never run.
