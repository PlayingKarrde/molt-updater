# Molt Updater: architecture and contracts

Written in WP-O1 from `main` @ `f58c3c6`. Behaviour reference: git-updater @ `e91c02d`.
Plan: [PLAN.md](PLAN.md). This page explains the contracts every later work package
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
- **Row state machine**: `RowState`, one per row: `Unknown`; busy states `Queued{op}`,
  `WaitingForQuota{reset}`, `Checking`, `Downloading`, `Verifying`, `Installing`,
  `Relocating`, `Closing`, `WaitingForInstaller`; results `Current`, `Available`,
  `NotInstalled`, `Skipped`, `Paused`, `Updated`, `Installed`, `NeedsChooseDownload`,
  `Failed{error}`, `Cancelled`. The transition diagram is in `status.rs`.
  `is_busy()` and `locks_install_fields()` encode PLAN §5.3's per-app locking: folder, type
  and category are refused from the moment an update, install or relocation is queued
  until it ends. `AppSnapshot` is the whole row; events always carry it whole.
- **Results**: `AppResult { key, outcome, from, to, asset, verification, retyped }`,
  `Outcome`, `RetypeNotice`, `retype_decision` (the pure half of `retypeIfUnavailable`),
  `Summary` and `build_summary` (CLI text keeps git-updater's format).

## Error taxonomy (`molt_core::MoltError`)

One enum for every crate, `Clone + Serialize`, tagged `{"code": "...", ...}` on the wire.
git-updater's error flags become variants carrying their data. `stops_run()` is
git-updater's `stopRun`; `action()` gives the row's button (`UserAction`).

| Variant | git-updater | Stops run | User action |
|---|---|---|---|
| `ChooseAsset { reason, from, to, available }` | `e.chooseAsset` | | Choose download |
| `OnlyShipsOtherType { ships }` | "only ships an installer" | | Change type |
| `RepoMissing`, `NoReleases { tag_prefix }` | 404 split | | none |
| `RateLimited { limit: Primary{reset} \| Secondary{retry_after_secs}, authenticated }` | `e.rateLimited` | **yes** | Add token or wait / wait and retry |
| `BadToken { token: Saved \| Env }` | `e.badToken` | **yes** | Replace token |
| `Http`, `Network { tls_untrusted }` | status, `networkError` | | Retry |
| `AssetTooLarge` | size cap | | none |
| `VerificationFailed { algo, expected, actual }` | checksum mismatch | | Retry |
| `SignatureBroken { reason }` | `e.signature` (previous restored) | | none |
| `AppRunning { process, when }`, `FilesInUse` | running check, `e.locked` | | Close app and retry |
| `InstallerNeedsWindow { NeedsElevation \| UnknownKind \| LicenceAgreement }` | `e.elevation`, unknown kind, `e.licenceAgreement` | | (engine opens the window) |
| `InstallerFailed { exit_code, message }` | Windows exit codes | | Retry |
| `DmgContainsPkg` | `.pkg` in dmg | | Change type |
| `Extract` | extraction errors | | Retry |
| `Config(ConfigError { at, problem })` | `validateConfig` messages | | Fix config |
| `PortableFolderUnset` | "portable requires …" | | Set folder |
| `RelocationFailed { app, to, why }` | `relocate()` errors | | Close app (if in use) |
| `AppBusy`, `UpdateLocked { pid }` | `updating` flag, `err.locked` | | Retry |
| `AlreadyTracked`, `UnknownApp`, `Cancelled`, `NoCredentialStore`, `Import`, `SelfUpdate`, `Io`, `Internal` | | | none |

`InstallerNeedsWindow` is normally caught by the engine: it opens the installer's own
window and moves the row to `WaitingForInstaller`, the same thing git-updater does.

## Traits and seams

- **`Platform`** (molt-platform): `host`, `installed_apps(scope)`, `probe_installed(needle)`
  (cheap single-app poll for P6, with a correct default), `running_processes`,
  `signal_process`, `launch_target_for`, `launch`, `open`, `open_installer`, `run`
  (argv-only subprocess), `extract_bundle` (macOS dmg/zip), `verify_bundle` (differential
  codesign). Name matching and wait loops are not in the trait, so the rules stay pure and
  host-independent. Parsers are pure functions in `molt_platform::parse`.
- **`ReleaseSource`** (molt-github): `latest_release(repo, query)` (404 split, ETag
  cache inside), `quota(candidate)`, `last_quota`, `set_token`, `download(asset, dest,
  progress, cancel)`, `checksum_from_release`. `verify_file` and `parse_checksums` are free
  functions. `GithubToken` redacts itself in `Debug`.
- **`FsOps`** (molt-install): every filesystem step of the swap and relocations. `StdFs` is
  the real one; O3 wraps it to fail or "crash" after any step and then runs `recover`.
  `install_portable`, `recover`, `relocate` → `RelocationTxn { commit, undo }`.
- **`SecretStore`** (molt-store): the token in the OS keyring, faked in tests.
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
- **`Command`**: `Check`, `Update { scope: UpdatesOnly | InstallMissing | Force, dry_run }`,
  `Cancel { Job | Batch | App | All }`, `CloseApp { force }`, `AddApp { install }`,
  `EditApp { patch }`, `RemoveApps` (undoable), `Undo`, `ReorderApps`, `MoveToCategory`,
  `SkipVersion`, `SetPaused`, category add/edit/remove/reorder, `SetSettings`, `SetToken`,
  `LaunchApp`, `OpenFolder`, `OpenReleasePage`, `OpenLog`, `Import`, `SelfUpdate`, `Shutdown`.
  `Ack` is `Done | Started { batch, jobs } | Undoable { undo } | Relocated | Imported`.
- **`Query`**: `Snapshot` (config, every row, jobs, quota, banners), `Validate` (the Add
  sheet's preview: latest release, all assets, a `TypeOffer` per type, tracked types,
  default folder), `AssetChoices`, `ScanInstalled`, `Catalog`, `FindImportSources`,
  `ImportPreview`, `Quota { candidate }`, `Activity`, `SelfUpdateCheck`.
- **`Event`**: `Hello`, `Ready`, `AppState { app }` (whole row), `AppRemoved`,
  `AppRekeyed` (a retype changes the key), `ConfigChanged`, `BatchStarted`, `JobStarted`,
  `Progress { phase, bytes, total }` (coalesced to ~10 Hz per row), `JobFinished
  { result }`, `BatchFinished { summary }`, `Toast`, `Activity`, `Banner`,
  `BannerCleared`, `Quota`, `RateLimitPaused`, `RateLimitResumed`, `Stopped`. Toasts and
  banners are structured (`ToastKind`, `Banner`); the GUI words them (WP-U3).
- **Jobs**: `JobId`, `BatchId`, `UndoId`, `Phase`, `JobInfo`, `JobControl` (with its
  `CancellationToken`), `Limits { net: 8, downloads: 3, progress_hz: 10 }`.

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

## Open questions

1. **Key case.** `AppKey`/`RepoRef` equality ignores ASCII case, because GitHub does.
   git-updater compares keys exactly (except `--only`). The effect is that an imported
   config listing the same repo twice in different case imports once, with a `Duplicate`
   skip, rather than two entries managing one folder. Confirm.
2. **Per-app notes.** PLAN §5.3 says "notes and beta can still change", but neither
   git-updater nor §2 has a notes field. Not added. A hand-written `notes` survives in
   `extra`. U1 decides.
3. **System proxy (R2).** Not measured in O1. `reqwest` reads the proxy environment
   variables. I believe current versions also read the Windows registry proxy and the macOS
   system configuration, but not PAC. S7 must verify this on each OS and document any gap.
4. **`skipVersion` semantics.** I chose the conservative option: skip every release that
   compares ≤ the skipped tag (`cmp_version`), and use tag identity for non-numeric tags,
   the same fallback as `handleRepo`.
5. **Paused and explicit updates.** Paused apps are left out of `UpdatesOnly` and
   `InstallMissing` batches. Whether a per-row Update on a paused app should work (I assume
   yes) is for U1.
6. **CLI exit codes.** git-updater uses 0 (ok), 1 (any failure) and 2 (usage). S11 keeps
   those. Separate codes for "run stopped" and "lock held" are possible later.
7. **Timestamps** are Unix ms everywhere. The importer has to parse git-updater's ISO
   `installedAt` (S21: a small RFC 3339 parse, or the `time` crate in `molt-import` only).
8. **Categories stay keyed by name** (git-updater's shape, trivial import). A rename
   rewrites every app's `category` in one save. Stable ids can come in schema v2 if needed.
9. **Non-object-safe traits.** The engine is generic over its backends. If the GUI ever
   needs to swap backends at runtime, add boxed adapter types rather than changing the
   traits.
