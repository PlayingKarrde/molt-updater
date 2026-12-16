# Status and handoff

Where the work stands, so it can be picked up on any machine. Update this file at the end
of each phase. The plan is `docs/PLAN.md`; agent briefs follow `docs/AGENT_RULES.md`.

## Done

| Phase | What | Where |
|---|---|---|
| 0 | O0 repo, O1 contracts, O2 GUI toolkit (Slint, D1), U1 UX spec, F1 fixtures, U2 design system | main |
| 1 | Pure core: molt-core, molt-catalog, molt-platform parsing and detection | main (#12) |
| 2 | IO layers: molt-store, molt-import, molt-github, archives and installers, the D9 swap, Windows and Linux platforms | main (#21, `12f11c0`) |
| 3 | O5 engine, S11 CLI, S12 benchmarks, wired together | **PR #25, open** (integrates #22, #23, #24) |

## Next

1. **Merge PR #25**, then close #22, #23 and #24 as superseded by it.
2. **R3, the Phase 3 gate review (Opus)**, on main after the merge. It must include a live
   run of `molt update` on throwaway portable apps on Windows, macOS and Linux. Inputs
   found while testing the CLI on a real 23-app config (Linux):
   - A dry run's header says `updated N`; it should say what would happen. Copied from
     `watch.js`, so the change needs a D8 row.
   - `list-assets` reads the latest *stable* release, so for an app tracked with
     pre-releases it lists files older than the installed version. Also copied from
     `watch.js`: use the release `check` would use for a tracked app, and add `--beta`.
     Needs a D8 row.
   - Every `appState` event carries the full release notes (one line reached 120 KB).
     Send them on request, or cut them in the CLI stream.
   - The batch-finished toast is `success` even when apps were cancelled or failed.
   - O5 added a `verifying → waiting-installer` row transition (an installer Molt can't
     identify opens its own window). `docs/ux/row-states.md` §7 doesn't list it.
   - Not done in O5: retrying an installer elevated (`open_installer_elevated` isn't in
     the `Platform` trait), watching `config.json` for outside edits, `releases_behind`.
3. **O4, the macOS platform (Opus)**, needs a real Mac and vendor dmgs. Its to-do list is
   in PLAN "Carry-forward from R2". Until then `Native::new()` panics on macOS. It also
   needs to confirm the macOS untrusted-certificate error code (R2 F13).
4. **Phase 4, the GUI** (O7 first), after R3.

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
- The live keyring test (`molt-store`, ignored `live:`) has never run.

