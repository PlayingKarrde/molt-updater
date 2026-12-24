# Molt Updater: architecture and contracts

Written in WP-O1 from `main` @ `f58c3c6`, aligned with the signed-off UX spec
([ux/](ux/README.md), WP-U1) and decision D1 (Slint) in the O1 follow-up. Behaviour
reference: git-updater @ `e91c02d`. Plan: [PLAN.md](PLAN.md). Where the UX spec and this
page disagree on behaviour, the UX spec wins; this page owns the shape of the types. This page explains the contracts every later work package
builds on. The types are in the code with `todo!()` bodies; the doc comments there are the
detailed spec, and this page is the map.

## Crates and dependency direction

```
molt-core  ◀── molt-platform ◀── molt-install ◀─┐
   ▲  ▲  ▲                                       │
   │  │  └──── molt-github ◀─────────────────────┤
   │  └─────── molt-store ◀──────────────────────┼── molt-engine ◀── apps/molt-updater (GUI)
   │           molt-import ◀─────────────────────┤                 ◀── apps/molt-cli (`molt`)
   └────────── molt-catalog ◀────────────────────┘
```

Every crate depends on `molt-core`; nothing depends on the engine except the two apps.
O1 dropped one O0 edge: **`molt-import` no longer depends on `molt-store`**. Import maps
JSON to a preview and merges it into a `Config` in memory; the engine saves it. The
temporary `unused_dependencies = "allow"` is gone, so cargo now flags any edge that
isn't used.

| Crate | Owns | IO | Async |
|---|---|---|---|
| `molt-core` | models, config schema, errors, version/asset/relocation/retype rules | none | no (no tokio) |
| `molt-platform` | `Platform` trait, `Native` impl, pure tool-output parsers | OS | trait futures |
| `molt-github` | `ReleaseSource` trait, `GithubClient`, checksum parsing, verification | network, files | trait futures |
| `molt-install` | unpack, transactional swap, relocations, installer sniffing, `FsOps` | files, via `Platform` | only platform hooks |
| `molt-store` | Molt's files, `MoltPaths`, update lock, `SecretStore` | files, keyring | no |
| `molt-import` | git-updater → Molt mapping and preview | read-only files | no |
| `molt-catalog` | known apps, Scan matching | none | no |
| `molt-engine` | scheduler, jobs, caches, `Command`/`Event`, protocol | through the traits | tokio |

External dependencies are only `serde`, `serde_json` (pure; also used for `Extra`),
`thiserror`, and, in the engine and github crates, `tokio` (`sync`, `rt`, `time`) and
`tokio-util` (`CancellationToken`). No GUI crate (O2 chooses).

## Model types (`molt-core`)

- **Identity**: `RepoRef` (`owner/repo`) and `AppKey` (`owner/repo#type`, serialized as
  that string, so it keys JSON maps). `AppType` is `portable | installer`. Equality ignores
  ASCII case (see open question 1).
- **Host**: `HostInfo { os, arch, os_release }`, `Os`, `Arch`, `OsRelease`, `Flavor`.
  Every pure function takes the host explicitly; nothing reads it from the process (PLAN
  §8.2 rule 3). The JS spellings (`win32`, `darwin`, `ia32`) are serde aliases, so F1
  fixtures load unchanged.
- **Releases**: `Release`, `Asset`, `Digest` (`"sha256:<hex>"`), `ReleaseQuery
  { prerelease, tag_prefix }`, `Verification` (digest, checksums file, or skipped).
- **Versions**: `norm_tag`, `Version::parse`, `cmp_version`, `align_installed_version`,
  `is_numeric_tag`. Custom, no semver (WP-S1).
- **Assets**: `compile_pattern` (opaque `PatternMatcher`), `match_asset`, `score_asset`,
  `pick_asset`, `resolve_asset`, `asset_pattern_for`, `asset_choices` (`AssetChoices`,
  `ChoiceStatus`), `guess_kind`, `installer_command` (argv only) (WP-S2).
- **Config**: `Config`, `Category`, `AppDef`, `AppPatch`, `InstallerKind`, `AssetPattern`,
  `validate`, folder helpers (`effective_dir`, `default_portable_dir`, …) and
  `plan_relocations` (WP-S3). See the schema section below.
- **Persisted state**: `StateFile`/`InstalledRecord` (`state.json`), `CheckCache`
  (`check-cache.json`), `ActivityEntry` (last 500).
- **Inventory**: `InventoryRecord`, `ProcessRecord`, `LaunchTarget`, and the pure matching
  rules `name_matches`/`proc_matches`/`token_runs`/`best_match`/`pick_launch_file` (WP-S4).
- **Row state machine** (`status.rs`): exactly the UX spec's catalogue
  ([row-states.md](ux/row-states.md) §2), with its IDs on the wire (`{"state":
  "waiting-github", …}`):
  - idle: `loading`, `not-checked`, `not-installed`;
  - working: `checking`, `waiting-github { resumeAt, throttled, op }`, `queued { op,
    reason: downloadSlot | installLane | updateLock }`, `closing-app`, `downloading`,
    `verifying { method }`, `installing { method: swap | silent{kind} }`,
    `waiting-installer { since, why }`, `moving { to }`;
  - results: `current`, `update-available`, `available-to-install`, `updated`,
    `installed`, `skipped`, `paused`;
  - failures: `failed { error }`, `app-running { error }`, `choose-download { reason }`,
    `rate-limited { limit }`, `bad-token { error }`, `repo-missing`, `no-releases
    { error }`, `type-unavailable { ships }`, `installer-unfinished`, `finish-by-hand`.

  `RowFlags { beta, paused, stale, locked }` plus `AppSnapshot.notice` (the `notice` flag,
  with the notice itself: retyped, relocation used existing files, copy not deleted,
  unverified). `AppSnapshot` also carries `installed` (present or not; `version: None` is
  the spec's "Unknown"), `latest`, `releasesBehind`, `asset`, `skipVersion` and
  `checkedAt`; events always send it whole. The previous result a cancel returns to is
  kept by the engine, not sent. Helpers: `RowState::for_failure(&MoltError)` (the error's
  row state, `None` for refusals and cancel), `primary_action(present, can_open)`
  (row-states §3, including "not present reads Install"), `is_working`,
  `locks_install_fields` (§5: closing, downloading, verifying, installing, waiting for
  the installer, moving; **not** queued, because the job snapshots config at start),
  `blocks_stop_tracking`, `is_cancellable`, `is_persistable`, and `can_become` (O5 encodes
  §7's transition tables).
- **Results**: `AppResult { key, outcome, from, to, asset, verification, retyped }`,
  `Outcome`, `RetypeNotice`, `retype_decision` (the pure half of `retypeIfUnavailable`),
  `Summary` and `build_summary` (CLI text keeps git-updater's format).

## Error taxonomy (`molt_core::MoltError`)

One enum for every crate, `Clone + Serialize`, tagged `{"code": "...", ...}` on the wire.
git-updater's error flags become variants carrying their data. `stops_run()` is
git-updater's `stopRun`. `refuses_command()` marks errors that refuse a command (a toast)
instead of ending a job. `RowState::for_failure` gives the row state and `action()` the
fix the spec suggests (`UserAction`); the row's button itself comes from
`RowState::primary_action`.

Every row of [copy.md §2.3](ux/copy.md) maps to one variant (and sub-kind):

| copy.md §2.3 row | Variant | Row state | `action()` |
|---|---|---|---|
| Network error / untrusted TLS | `Network { host, detail, tlsUntrusted }` | `failed` | Retry |
| Unexpected GitHub HTTP status | `Http { status, url }` | `failed` | Retry |
| Rate limited / throttled (after cancel) | `RateLimited { limit: primary{reset} \| secondary{retryAfterSecs}, authenticated }` (**stops run**) | `rate-limited` | AddTokenOrWait / WaitAndRetry |
| Bad token / bad token (env) | `BadToken { token: saved \| env }` (**stops run**) | `bad-token` | FixToken |
| Repo missing | `RepoMissing` | `repo-missing` | ChangeRepo |
| No releases / with tag prefix / only pre-releases | `NoReleases { why: none \| noneWithPrefix{prefix} \| onlyPrereleases }` | `no-releases` | — / EditTagPrefix / TurnOnBeta |
| chooseAsset ×3 | `ChooseAsset { reason: nothingForPlatform \| patternMatchesNothing \| patternAmbiguous, … }` | `choose-download` | ChooseDownload |
| Type unavailable ×2 | `OnlyShipsOtherType { ships }` | `type-unavailable` | SwitchType |
| App running (pre-download, pre-swap) | `AppRunning { process, when }` | `app-running` | CloseAndRetry |
| Files in use | `FilesInUse` | `app-running` | CloseAndRetry |
| Download HTTP error | `DownloadFailed { status, detail }` | `failed` | Retry |
| Download over size cap | `AssetTooLarge { file, bytes, cap }` | `failed` | — |
| Checksum mismatch | `VerificationFailed { algo, expected, actual }` | `failed` | Retry |
| Archive corrupt / extraction timed out | `Extract { file, timedOut, detail }` | `failed` | Retry |
| Installer 1602 / 1618 / 1619 / 1620 / other | `InstallerFailed { exitCode, exit: cancelled \| anotherRunning \| cantOpen \| invalid \| other, message }` | `failed` | Retry |
| Needs admin, no window (Windows); Linux package needs root | `InstallerNeedsWindow { why: needsElevation, file }` (copy chosen by OS) | `failed` | InstallByHand |
| Unknown installer kind, no window | `InstallerNeedsWindow { why: unknownKind, file }` | `failed` | SetInstallerKind |
| Licence dmg | `InstallerNeedsWindow { why: licenceAgreement, file }` | `finish-by-hand` | CheckWhenDone |
| macOS signature rollback | `SignatureBroken { reason }` | `failed` | — |
| dmg contains a .pkg | `DmgContainsPkg` | `failed` | InstallByHand |
| dmg mount failed / timed out; copy failed / timed out | `DiskImage { step: mount \| copy, file, timedOut, reason }` | `failed` | Retry |
| Installer window timeout | `InstallerTimedOut` | `installer-unfinished` | CheckWhenDone |
| Anything else | `Io { op, path, detail }`, `Internal { detail }` | `failed` | Retry |

Not in §2.3 because they refuse a command or come from elsewhere: `Config(ConfigError)`
(D8/B1; `ConfigProblem::Syntax` gives line and column), `PortableFolderUnset` (B5),
`RelocationFailed { app, to, why: inUse | insideOld | io }` (`t.move.*` toasts),
`AppBusy` (`t.lock.refused`), `CategoryNotEmpty` (Q18), `UndoUnavailable`
(`t.undo.unavailable`), `NoConfigBackup` (D8), `UpdateLocked { pid }` (B6), and
`AlreadyTracked`, `UnknownApp`, `Cancelled` (previous result), `NoCredentialStore`,
`Import`, `SelfUpdate` (B7d).

`InstallerNeedsWindow` with `needsElevation`/`unknownKind` is normally caught by the
engine: it opens the installer's own window and moves the row to `waiting-installer`, as
git-updater does. It becomes a failure only when no window can be opened.

## Traits and seams

- **`Platform`** (molt-platform): `host`, `installed_apps(scope)`, `probe_installed(needle)`
  (cheap single-app poll for P6, with a correct default), `running_processes`,
  `signal_process(&ProcessRecord, force)` (the record's `started_at` is checked against the
  live process, so a reused pid is never signalled: D8-F22), `launch_target_for`, `launch`,
  `open` (http(s) and existing paths only, one rule for every OS in
  `molt_platform::open_target`), `open_installer`, `run`
  (argv-only subprocess), `extract_bundle` (macOS dmg/zip), `verify_bundle` (differential
  codesign). Name matching and wait loops are not in the trait, so the rules stay pure and
  host-independent. Parsers are pure functions in `molt_platform::parse`.
- **`ReleaseSource`** (molt-github): `latest_release(repo, query)` (404 split, ETag
  cache inside), `releases_since(repo, query, installed_tag)` (Q7 notes), `quota(candidate)`, `last_quota`, `set_token`, `download(asset, dest,
  progress, cancel)`, `checksum_from_release`. `verify_file` and `parse_checksums` are free
  functions. `GithubToken` redacts itself in `Debug`.
- **`FsOps`** (molt-install): every filesystem step of the swap and relocations. `StdFs` is
  the real one; O3 wraps it to fail or "crash" after any step and then runs `recover`.
  `install_portable`, `recover`, `relocate` → `RelocationTxn { commit, undo }`, all taking
  the journal folder (in Molt's data dir). At startup the engine runs
  `swap::recover_all`, `swap::recover_relocation` (answering from the saved config) and
  `swap::cleanup_leftovers`. Journal, states and recovery rules:
  [`D9`](decisions/D9-portable-swap.md).
- **`SecretStore`** (molt-store): the token in the OS keyring, faked in tests.
- **`Store`** (molt-store): also `restore_config_backup` (Q14) and `update_lock_holder`
  (B6) beside `acquire_update_lock`.
- **`Clock`** (molt-engine): "now" for stamps. Waiting uses `tokio::time` (pausable in tests).

All async trait methods return `impl Future + Send`. The traits are therefore not
object-safe, so the engine is generic over them (`EngineDeps<P, R, F, S, C>`), with no
boxing. The apps pick the concrete types once.

## Engine API (`molt-engine`)

`spawn(deps, settings) -> (EngineHandle, EventStream)` starts the engine on the current
tokio runtime. The GUI and the CLI use the same two halves:

- **`EngineHandle`** (clone, any thread): `send(Command) -> Ack`, `query(Query) -> Reply`,
  or non-awaiting `submit`/`ask`, which return a `Pending` that a GUI thread can poll
  (`try_take`, `wait_blocking`). Dropping a pending query abandons it (Add-sheet debounce).
  `channel()` gives a handle plus raw inbox, so GUI and CLI tests can stand in for the
  engine.
- **`Command`**: `Check { apps }`, `Update { apps, scope: UpdatesOnly | InstallMissing |
  Force | UpdatesAndInstalls, include_held, dry_run }`, `Cancel { Job | Batch | App | All }`, `CloseApp
  { force }`, `StopWaiting`, `ReopenInstaller`, `AddApp { install }`, `EditApp { patch }`,
  `RemoveApps`, `Undo { expect }`, `DismissNotice`, `ReorderApps`, `MoveToCategory`,
  `SkipVersion`, `SetPaused`, category add/edit/remove/reorder, `SetSettings`,
  `SetPortableRoot { root, apps: Move | Leave }`, `RestoreConfigBackup`, `ReloadConfig`,
  `SetToken`, `LaunchApp`, `OpenFolder`, `OpenReleasePage`, `OpenLog`, `ClearActivity`,
  `Import`, `SelfUpdate`, `Shutdown`. `Ack` is `Done | Started { batch, jobs } | Undoable
  { undo } | Relocated | Imported`.
- **`Query`**: `Snapshot` (config or `configError`, every row, jobs, quota, banners, the
  current undo), `Validate` (the Add sheet's preview: latest release, all assets, a
  `TypeOffer` per type, tracked types, default folder), `AssetChoices`, `ScanInstalled`,
  `Catalog`, `FindImportSources`, `ImportPreview`, `Quota { candidate }`, `Activity`,
  `SelfUpdateCheck`, `ReleaseNotesSince { key }`, `PortableRootImpact { root }`,
  `QuitImpact`.
- **`Event`**: `Hello`, `Ready`, `AppState { app }` (whole row), `AppRemoved`,
  `AppRekeyed` (a retype changes the key), `ConfigChanged`, `ConfigUnreadable { error,
  atLaunch }`, `TokenChanged`, `BatchStarted`, `JobStarted`, `Progress { phase, bytes, total }` (coalesced
  to ~10 Hz per row), `JobFinished { result }`, `BatchFinished { summary }`, `Toast`,
  `Activity`, `Banner`, `BannerCleared`, `UndoChanged`, `Quota`, `RateLimitPaused
  { reset, throttled }`, `RateLimitResumed`, `ShuttingDown { installs }`, `Stopped`.
  Toasts and banners are structured (`ToastKind`, `Banner`); the GUI words them (U3).
  `Banner` is U1's B1–B8: `ConfigInvalid`, `SelfUpdateMismatch`, `BadToken`,
  `RateLimited`, `PortableFolderUnset { apps }`, `UpdateLocked { pid }`, `SelfUpdate
  { phase: available | downloading | restarting | failed }`, `CheckSuggested`. The token's
  Settings state (`none | saved | env | unreadable | noStore`, settings.md §3) is
  `EngineSnapshot.token` and `Event::TokenChanged`.
- **Jobs**: `JobId`, `BatchId`, `UndoId`, `Phase`, `JobInfo`, `JobControl` (with its
  `CancellationToken`), `Limits { net: 8, downloads: 3, progress_hz: 10 }`.

How the UX spec's engine asks land:

| UX spec | Contract |
|---|---|
| Batch targets the visible set or the 2+ selection (Q2) | The GUI resolves filters to `Selection::Apps(keys)` in visible order. The engine never sees filters. `Selection::All` (Check all, the CLI) also checks Molt itself. |
| Paused app updatable from its own row; 2+ selection includes skipped and paused | `Update { include_held: true }`. Update N over the visible set sends `false` (Q3). |
| Why a job is queued (C15) | `RowState::Queued { reason }` and banner `UpdateLocked` (B6) when another process holds the lock. |
| Free quota fetch at launch (Q5) | `spawn` calls `ReleaseSource::quota(None)` once after `Ready`; `EngineSnapshot.quota` and `Event::Quota`. |
| Releases behind + in-between notes (Q7) | `AppSnapshot.releases_behind`; `Query::ReleaseNotesSince` → `ReleaseSource::releases_since`. |
| Quit while running (Q6, D3) | `Query::QuitImpact` decides whether D3 shows; `Shutdown` cancels everything cancellable, stops watching installers, lets running installs finish, emits `ShuttingDown { installs }` then `Stopped`. |
| Portable folder change (Q9, D6) | `Query::PortableRootImpact` (empty: change silently); `SetPortableRoot { apps: Move \| Leave }`. |
| Single-level undo (Q13, T2) | `Undo { expect }` undoes the latest; `Event::UndoChanged { UndoOffer { id, action } }` keeps Ctrl+Z and Edit › Undo {action} current. `UndoAction` covers T2's rows. |
| Broken config at launch (Q14, D8) and later (B1) | `Event::ConfigUnreadable { atLaunch }`, `EngineSnapshot.config_error`; `RestoreConfigBackup`, `ReloadConfig`. |
| Remove a category with apps (Q18) | Refused with `CategoryNotEmpty`. |

## Event protocol (`molt --json`)

`molt_engine::protocol`: one `Event` per line, compact JSON, `\n`-terminated, in an
envelope:

```json
{"v":1,"seq":0,"at":1765360000000,"event":"hello","protocol":1,"moltVersion":"0.1.0"}
{"v":1,"seq":7,"at":1765360000420,"event":"appRemoved","key":"a/b#installer"}
```

- `v` = `PROTOCOL_VERSION` (1). `seq` starts at 0 with no gaps; `at` is Unix ms.
- `event` names the variant; its fields sit beside it in camelCase. Nested enums are tagged
  the same way: errors by `code`, row states by `state`, outcomes by `outcome`, toasts and
  banners by `kind`, offers by `offer`.
- The stream starts with `hello` and ends with `stopped`. A run's result is its
  `batchFinished` (`summary.counts`, `summary.text`).
- `appState` lines leave out `latest.notes` (one project's can be 100 KB, and a row is sent
  whole on every change); `latest.htmlUrl` links to them. In-process consumers (the GUI)
  still get the notes.
- **Compatibility**: adding events, fields, codes or variants does not change `v`, and
  consumers must ignore what they don't know. Removing or renaming anything, or changing a
  meaning, bumps `v`. `protocol_shape_is_stable` pins one exact line.
- Only events go over the protocol in v1; commands come from CLI flags. git-updater's
  `--json` printed one `{results, summary}` object at the end; Molt's is a stream.

## Config schema v1

Molt's `config.json` keeps git-updater's concepts. Example (the round-trip test in
`config.rs` uses a fuller one):

```json
{
  "version": 1,
  "portableRoot": "C:/PortableApps",
  "categories": [{ "name": "Games", "dir": "D:\\Games" }],
  "apps": [
    { "owner": "ShareX", "repo": "ShareX", "type": "portable", "asset": "ShareX-*-portable.zip",
      "skipVersion": "v17.0.0" },
    { "owner": "bitwarden", "repo": "clients", "type": "installer", "tagPrefix": "desktop-v",
      "detect": "Bitwarden", "installerKind": "nsis", "installerArgs": ["/S"], "paused": true }
  ],
  "checkOnOpen": true
}
```

**Kept as in git-updater:** `owner`, `repo`, `type`, `category` (by name, case-insensitive,
unknown is an error), `prerelease`, `tagPrefix`, `asset` (glob or `/regex/`), `detect`,
`process`, `portableRoot`, `categories[{name, dir}]`, `checkOnOpen`,
`selfUpdatePrerelease`, and list order as display order. Paths stay the strings the user
typed, because git-updater joins them with the user's own separator and compares them
case-insensitively on Windows.

**Departures, and why:**

| Change | Rationale |
|---|---|
| `"version": 1` (required; a newer version is refused, not overwritten) | Migrations (PLAN §5.4). Refusing protects a newer Molt's file from an older one. |
| `repos` → `apps` | One entry is one app (`owner/repo#type`); the same repo can be listed twice. "repos" invited deduplication by repo. |
| `install.{dir,kind,args,strip}` → `dir`, `installerKind`, `installerArgs`, `strip` | The nested object mixed portable and installer keys, and `validateConfig` wrote the *derived* folder into `install.dir` in memory, so a pin and a default looked the same (`planRelocations` needs a special case for it). Flat fields are simpler to patch from the details pane. |
| `dir` is only an explicit pin; the derived folder is never written | Removes that ambiguity. `effective_dir` computes the folder, and a retype writes `dir` only when it differs from the default (same rule as `applyRetypes`). |
| `portableRoot: ""` → absent | An empty string meant "unset". |
| New `skipVersion` (a tag) and `paused` per app | PLAN §4.3 / U11. A skipped tag hides releases up to and including it; a newer one shows. Paused apps are still checked but left out of Update N. |
| Unknown fields kept at every level (`#[serde(flatten)] extra`) | Hand edits and a newer Molt's fields survive a save. |
| Defaults are omitted on save (`false`, empty, `None`) | Short files that diff cleanly; the round trip is exact. |
| Collapsed categories move to `window-state.json` | They are view state (git-updater kept them in localStorage). |

`state.json` is `{ "version": 1, "apps": { "<key>": { tag, version, assetName,
installedAt, files } } }`. The JS record's redundant `repo` and `type` are dropped
(they are in the key), and `installedAt` is Unix ms. The importer maps git-updater's
files field by field (`molt_import::map` documents it) and brings across each portable
app's installed tag and version, which are its only version source.

## Where git-updater's behaviour lands

| git-updater @ e91c02d | Molt |
|---|---|
| `src/core.js` versions | `molt_core::version` (S1) |
| `core.js` assets, `platform/assets.js`, `platform/appfilter.js`, `installerCmd`, `guessKind` | `molt_core::assets` (S2) |
| `core.js` config, categories, `planRelocations`, `buildSummary`; `runner.retypeIfUnavailable` (decision) | `molt_core::config`, `molt_core::outcome` (S3) |
| `core.pickLaunchFile`, `detect.js` matching | `molt_core::inventory` (S4) |
| `platform/win.js`, `mac.js`, `linux.js` parsers; `detect.osRelease` | `molt_platform::parse` (S4) |
| `platform/*` IO, `platform/exec.js`, `detect.closeApp` / `isRunning` | `molt_platform::Native` (S9, S10, O4); wait loops in the engine (O5) |
| `src/github.js` | `molt_github` (S7) |
| `src/install.js`, `src/tar.js` | `molt_install` (S8 unpacking and sniffing, O3 swap) |
| `electron/main.js` `relocate()` | `molt_install::relocate` + `RelocationTxn` (O3) |
| `src/runner.js` `run`/`handleRepo`; `main.js` `applyRetypes`, `updating` guard | `molt_engine` jobs and scheduler (O5) |
| `src/state.js` (state + lock), `src/paths.js` | `molt_store` (S6) |
| `main.js` config save + `.bak`, token (`safeStorage`), window state | `molt_store` (backups capped at 10, `keyring`, `window-state.json`) |
| `src/catalog.js`, `scan:*`, `catalog:all` | `molt_catalog` (S5); `Query::ScanInstalled` / `Catalog` |
| IPC `check`, `update` | `Command::Check`, `Command::Update` |
| IPC `config:save` | `EditApp`, `MoveToCategory`, `Reorder*`, category commands, `SetSettings` |
| IPC `installed:get`, `asset:preview` | `AppSnapshot` (`installed`, `asset`) via `Snapshot` and `AppState` |
| IPC `asset:choices`, `asset:match` | `Query::AssetChoices`; `molt_core::assets::compile_pattern` called directly (pure) |
| IPC `repo:validate` | `Query::Validate` (now a full preview) |
| IPC `app:close`, `app:launch`, `folder:open`, `release:open`, `log:open` | `CloseApp`, `LaunchApp`, `OpenFolder`, `OpenReleasePage`, `OpenLog` |
| IPC `token:*` | `SetToken`, `Query::Quota { candidate }`, `Banner::TokenUnreadable` |
| `src/selfupdate.js`, `electron/macupdate.js`, IPC `selfupdate:*` | `Command::SelfUpdate`, `Query::SelfUpdateCheck`, `Banner::SelfUpdate*` (S18, O6) |
| `src/log.js` | `tracing` in the apps (later packages) |
| `bin/watch.js` | `apps/molt-cli` (S11) |

## Conventions for the packages that fill this in

- Signatures are the contract. Changing a public signature in another package's crate
  needs escalation (PLAN §8.2 rule 5).
- Stub modules carry `#![allow(unused_variables)]`; remove it with the module's last
  `todo!()`.
- Every persisted struct carries `extra: Extra` and omits defaults on save.

## Decided

- **Key case**: `AppKey`/`RepoRef` compare case-insensitively (approved).
- **Per-app notes**: none (approved). A hand-written `notes` survives in `extra`.
- **Paused apps**: still checked; left out of Update N/Install N; updatable from their own
  row and by a 2+ selection (approved; `include_held`).
- **`skipVersion`**: a release that compares ≤ the skipped tag stays skipped, so a newer
  release ends the skip automatically (U1 Q4); tag identity for non-numeric tags.
- **GUI toolkit**: Slint (D1). Nothing here depends on it; `molt-engine` has no UI types.
- **Row states, flags, failure copy, banners, undo, quit, folder change, broken config**:
  as the UX spec says (all 18 recommendations accepted). See the tables above.

## Open questions

1. **System proxy (R2).** Not measured in O1. `reqwest` reads the proxy environment
   variables. I believe current versions also read the Windows registry proxy and the macOS
   system configuration, but not PAC. S7 must verify this on each OS and document any gap.
2. **CLI exit codes.** git-updater uses 0 (ok), 1 (any failure) and 2 (usage). S11 keeps
   those. Separate codes for "run stopped" and "lock held" are possible later.
3. **Timestamps** are Unix ms everywhere. The importer has to parse git-updater's ISO
   `installedAt` (S21: a small RFC 3339 parse, or the `time` crate in `molt-import` only).
4. **Categories stay keyed by name** (git-updater's shape, trivial import). A rename
   rewrites every app's `category` in one save. Stable ids can come in schema v2 if needed.
5. **Non-object-safe traits.** The engine is generic over its backends. If the GUI ever
   needs to swap backends at runtime, add boxed adapter types rather than changing the
   traits.
6. **Counting releases behind (Q7).** `/releases/latest` can't count. Options for S7/O5:
   check with one page of `/releases?per_page=30` instead (same one request, ETag still
   works, count capped at 30), or count only when the check already listed releases
   (prerelease or tag-prefix apps) and leave `releases_behind` `None` otherwise. I lean to
   the first; it changes no contract.
7. **Undo in Activity.** T2 writes "Undid: {action}". `UndoAction` lives in the engine,
   `ActivityKind` in core; O5 either moves `UndoAction` into core or adds an
   `ActivityKind::Undid` carrying it. Shape only; no behaviour question.

## Spec gaps (for U1/U3)

1. **Portable folder unset, per row.** B5 covers the banner, but copy.md §2.3 has no
   short/long text for the row when Update runs on such an app. The contract gives it
   `failed { PortableFolderUnset }` with action SetPortableFolder; U3 needs its strings
   (or the engine could leave such apps out of batches, which the spec doesn't say).
2. **Undo of D6 "Move {n} apps".** D6 says the move is undoable, but T2's table has no row
   or string for it. `UndoAction::MovePortableRoot` exists; U3 needs the toast text.
3. **Linux "needs root" vs Windows 1603.** Both are `InstallerNeedsWindow
   { needsElevation }` once no window can be opened; copy.md has two rows, which the GUI
   picks by OS. Fine as is; noted so U3 doesn't look for a separate code.
4. **State count.** The brief says 28 states plus `paused`; row-states.md §2 lists 29
   IDs including `paused`. The enum has all 29.
5. **Releases behind, when unknown.** details-pane H4 shows the line only "when the
   engine reports the count"; open question 6 decides when that is. No spec change
   needed unless U1 wants it always shown.
