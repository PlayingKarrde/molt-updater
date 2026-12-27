# D10: The engine (scheduler, locks, jobs, cancellation, recovery)

> **Status: accepted 2026-12-11 (WP-O5).** Code: `crates/molt-engine/src/`. Tests on fakes:
> `crates/molt-engine/tests/`.

The engine is one tokio task plus the tasks it spawns. The GUI and the CLI talk to it the
same way: `Command`s and `Query`s in through an `EngineHandle`, `Event`s out on one ordered
`EventStream` (O1). This note records how it schedules work, what it locks, how a job
moves and where it can be stopped, and the order of startup recovery.

## Shape

- **One shared `Inner`** (`engine.rs`), behind an `Arc`, used by the command loop, the
  config worker, every job and every installer watcher.
- **All mutable state in one `std::sync::Mutex<St>`**: config, rows, jobs, quota, banners,
  undo, blocked apps. It is never held across an `.await`; IO runs outside it. A row's
  `AppState` event is built and sent *while* the mutex is held, so two tasks touching one
  row can never reorder its states on the stream.
- **The command loop** answers non-config commands inline (start jobs, cancel, token,
  desktop actions). **Config commands** go to a single worker task, in arrival order, so
  a slow folder move never delays `Cancel` or a query. **Queries** each get a task and are
  dropped when the caller drops the reply (the Add sheet's debounced `Validate`).
- The five backends are one type parameter (`B: Bk`), so the code is generic once; the
  production wiring is `production_deps` / `production_settings` (`ProductionDeps` =
  `Native`, `GithubClient` with an ETag cache in `release-cache/`, `StdFs`, `Keyring`,
  `SystemClock`).

## Scheduler (`sched.rs`)

| Resource | Limit | Who takes it |
|---|---|---|
| Net slot | semaphore, 8 | every GitHub API call (release lookups, checksums file, quota) |
| Download slot | semaphore, 3 | each asset download |
| Install lane | one job per lane | each install, after the download and verification |

Lanes (PLAN §5.3): Windows has an **MSI** lane (the machine-wide MSI mutex) and an
**installer** lane for NSIS/Inno; on macOS and Linux every pkg/deb/rpm shares the
installer lane, so they run one at a time. Portable swaps take a **folder** lane keyed by
`norm_dir` of the target, so swaps of different folders run in parallel and two of the same
folder never do. An installer Molt can't identify takes no lane: it opens in its own window.

Progress is coalesced per row to `Limits::progress_hz` (10 Hz); the final callback (bytes =
total) is always sent.

**Rate limits.** A 429/403 rate-limit answer starts one engine-wide pause (`RateGate`) until
GitHub's reset (+1 s) or `retry-after`, or 60 s without either. Every job that needs the API
waits it out showing `waiting-github` with the countdown, then retries once; a second limit
fails the job with `rate-limited`. A job checks the gate again after getting its net slot,
so a pause that started while it queued still holds it. A known quota of zero pauses before
spending a request. Saving a token ends the pause.

**Bad token** stops the batch's remaining API work (`stopRun`): jobs still needing the API
are cancelled and report `Skipped { RunStopped }` (their row returns to its previous result),
the batch summary carries `stopped_by`, and banner B3 shows.

**Inventory** (`inventory.rs`): single-flight. A batch asks for generation *n*; the first
job to need it scans once (`InventoryScope::Fast`) while the others wait on the same scan.
A batch that starts while a scan is running shares it. After an install only that app is
re-probed (`probe_installed`), never the whole inventory; the installer watcher does the
same.

## Locks

| Lock | Scope | Held for |
|---|---|---|
| **Update lock** (`molt_store::acquire_update_lock`, flock, shared with the CLI) | machine | every install (portable swap or installer), every relocation, every `state.json` write, startup recovery |
| **Config lock** (`config.lock` in the config folder, fs4, shared with the CLI) | machine | read-modify-validate-save of `config.json` |
| `cfg_mutex` | process | the same, within this engine |
| `state_file` | process | every read-change-write of `state.json`; parallel swaps share the update lock, so it can't protect them from each other (R3) |
| `swap_gate` (RwLock) | process | swaps shared, relocations exclusive: no swap starts while folders move (D9, one relocation pending at a time) |
| Per-app install-field lock | row | edits to install fields refused (`AppBusy`) while the row is downloading/verifying/installing/… (row-states.md §5); other apps unaffected |

The update lock is reference-counted inside the process (`LockHolder`), so parallel jobs
share one OS lock; the last share releases it. Startup recovery that had to wait for the lock
finishes before any share is handed out: it undoes every journal it finds (R3). When another process holds it, the job
shows `queued` (reason `updateLock`) and banner B6, polls every second, and can be
cancelled. Order is always update lock, then config lock.

**Config saves.** Every change (`config_ops::change`) takes the config locks, reads
`config.json` **afresh**, refuses to go on if it doesn't load (never saving over an
unreadable config; the GUI's D8 screen or banner B1 says why), applies the edit to the fresh
copy, validates it (a portable app with no folder is reported per app, banner B5, not as a
failure of the whole config: D8-F20), plans relocations, moves folders under the update lock
with the rows in `moving`, saves, then commits or undoes the moves straight after the save.
Two processes editing at once therefore never lose each other's changes. Swaps stay out until
the moved folders' new config is in use, not just saved.

## Jobs (`jobs.rs`)

A batch is one user action; each app gets a job with an id attached to its row. The check
and update paths port git-updater's `handleRepo`:

```
check:  checking ─▶ result (current / available / choose-download / failure)
update: queued(download slot) ─▶ downloading ─▶ verifying ─▶ [queued(update lock | lane)]
        ─▶ installing ─▶ updated / installed / waiting-installer / failure
```

- **Scopes.** `UpdatesAndInstalls` (git-updater's `update`, the CLI's default) and `Force`
  take every selected app; `UpdatesOnly` and `InstallMissing` keep the installed or the
  missing ones, from `All` and from an explicit list that doesn't set `include_held`. A
  command with one of those two scopes first waits for the launch inventory scan (shared
  with the one already running), so a command sent right after `Ready` doesn't judge
  "installed" from rows the scan hasn't filled in.
- **Snapshot of the config.** A job reads its app's definition when it starts and again
  when it takes a download slot and when it gets its lane: if an install field changed
  or the app's folder (its category or the portable root) changed meanwhile, it starts over
  with the new one (row-states.md §5 "queued"). It also starts over if, once it holds the
  update lock, `state.json` shows that another Molt installed this app while it waited (R3). A check restarts
  the same way when an install field or beta changes while it runs.
- **Retypes** found by a check are persisted (git-updater `applyRetypes`): the row is
  re-keyed in place (`AppRekeyed`), a toast and an Activity entry say so. If the other type
  is already tracked, the config is left alone and the result still carries the retype
  note (git-updater behaviour, reproduced).
- **Verification**: GitHub's digest, else a checksums file in the release (D8-F18), else
  the download is installed with an `Unverified` notice. The checksums lookup happens
  before the download, while the row is still `queued`.
- **Installers**: the kind from config or byte sniffing; a silent install with the
  10-minute timeout; a refusal that needs elevation, or an unidentified installer, opens
  the installer's own window, kept under Molt's staging folder, and starts the **watcher**.
- **The watcher** polls only that app's inventory entry (3 s, ×1.5, at most 30 s). A
  version change checks the app; 10 minutes without one is `installer-unfinished`. Stop
  waiting and Reopen installer act on it.
- **After an install** `state.json` is read afresh under the update lock, the record is
  set and saved (after `install_portable` returns), and only that app's inventory entry is
  re-read. That entry serves its own batch; a later batch looks again (R3). Every batch
  starts by re-reading `state.json`, for what another Molt recorded.
- Results go to `JobFinished`, the Activity log, the check cache (`check-cache.json`, with
  each row's result state under `moltRows`, restored as stale at launch), and the batch's
  `BatchFinished` summary and toast.

## Cancellation points

A job can be cancelled (Cancel by job, batch, app or all; Shutdown cancels all) while it:

1. waits for a net slot or a rate-limit pause, or makes an API call;
2. waits for a download slot, downloads, or verifies;
3. waits for the update lock or an install lane.

From `installing` on it can't: a swap or a silent installer can't stop part-way (the swap
is journaled instead). Nothing outside Molt's staging folder changes before that point, and
the staging download folder is removed however the job ends, so a cancel leaves config,
state, journal and the app's folder as they were (property-tested). Shutdown waits for
running installs, reporting `ShuttingDown { installs }` as the count falls, flushes the
check cache and ends with `Stopped`.

## Startup and recovery order (`startup.rs`)

1. Load config (validated), state, check cache and the Activity id; a config that doesn't
   load is reported (`ConfigUnreadable { atLaunch: true }`) and nothing is saved over it.
2. **Under the update lock**, if it can be taken now:
   1. `swap::recover_all` for every swap journal. A journal from a newer Molt (or a
      damaged one) is left alone and blocks its app: the row shows the failure and every
      update of it fails without touching the folder (D9, R2 F4).
   2. `swap::recover_relocation`, deciding by the config **on disk** with the same
      `effective_dir` that `plan_relocations` uses.
   3. `swap::cleanup_leftovers` once per distinct parent folder of portable apps.
   4. `*.tmp-*` files older than an hour in the config folder, the data folder and the
      config file's folder (R2 F12), and staging leftovers older than a day.
3. If another process holds the lock (a CLI update is running), recovery **waits**: it runs
   the first time this engine takes the lock, before its own install. An engine starting
   while the CLI swaps therefore never rolls that swap back (R2 carry-forward, HIGH).
4. Token, rows (from the check cache, marked stale), `Ready`; then in the background the
   launch inventory scan (which a check-on-open batch shares) and a quota fetch.
   The check-on-open batch runs only if the config asks for it **and**
   `EngineSettings::check_on_open` is set: the window sets it, the CLI doesn't (a `molt
   update` would otherwise find its apps busy checking, and every `molt` command would spend
   a library's worth of API quota).

## Deliberately left for later

- Molt's own update (`Command::SelfUpdate`): returns `MoltError::SelfUpdate`; the check
  and banner B7a work (S18/O6).
- Retrying with an elevated installer window (`open_installer_elevated` is not in the
  `Platform` trait).
- Watching `config.json` for outside edits (`ReloadConfig` covers it on request).
- `TokenStatus::Env` and `releases_behind` are not computed.
