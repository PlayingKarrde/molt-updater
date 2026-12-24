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

1. **R3, the Phase 3 gate review (Opus)**, on main. It must include a live
   run of `molt update` on throwaway portable apps on Windows, macOS and Linux. The
   CLI problems found on a real 23-app config are fixed (D8-F23, D8-F24). Still open:
   - Not done in O5: retrying an installer elevated (`open_installer_elevated` isn't in
     the `Platform` trait), watching `config.json` for outside edits, `releases_behind`.
2. **O4, the macOS platform**, is done, measured on macOS 27.0.1 (Apple silicon). The
   untrusted-certificate error code (R2 F13) is confirmed there too. Two real vendor images
   (Rectangle 2.0.7, IINA 1.5.2) were unpacked, their signatures still valid, and
   unmounted. The licence and `.pkg`-only cases were checked on images the tests build, not
   on a vendor's. To try more images, put them in a folder and run
   `MOLT_VENDOR_DIR=<folder> cargo test -p molt-platform --lib live_vendor -- --ignored`.
3. **Phase 4, the GUI** (O7 first), after R3.

## Testing the CLI on your own apps

There is no `molt import` command (import is part of the GUI, S17). To try the CLI on a
real git-updater setup, build a scratch importer with `molt_import::source_from_file`,
`map`, `apply`, then `Store::save_config` and `save_state`, writing into a folder of its
own. Point `molt` at that folder with `MOLT_CONFIG_DIR` and `MOLT_DATA_DIR`. Keep that
folder out of the repo: it holds personal paths. Set `GITHUB_TOKEN` (for example
`export GITHUB_TOKEN=$(gh auth token)`), or GitHub allows only 60 requests an hour and a
check of 23 apps uses about 24. Use `--dry-run` until R3 has passed.

## Open caveats

- `system-proxy` is untested on Windows and macOS; PAC isn't supported.
- macOS, same as git-updater: a portable app must be a `.dmg` or `.zip`, so a command-line
  tool that ships only `.tar.gz` for macOS (ripgrep) fails with "no macOS portable asset".
- macOS, same as git-updater: a disk image is refused for holding a `.pkg` only when it
  holds nothing else. A `.pkg` beside a readme is copied out as if it were a portable app.
- `hdiutil` is deprecated in macOS 27 in favour of `diskutil image`. It still works.
- The live keyring test (`molt-store`, ignored `live:`) has never run.
