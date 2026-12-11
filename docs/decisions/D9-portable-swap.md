# D9: The transactional portable swap and relocations

> **Status: accepted 2026-12-11 (WP-O3).** The departures from git-updater described
> here are recorded in D8 as **D8-F17**.

A portable app's folder must end as the old version or the new version, never neither,
whatever fails and wherever the process dies. The same holds for relocations: every app
folder ends where the saved config says it is. Code: `crates/molt-install/src/swap/`.

## Why a journal

git-updater infers everything from folder names: `<dir>.git-updater-old` without `<dir>`
means "put it back", and anything else is disposable. That is right for the two renames,
but it can't tell an **uncommitted** new version (macOS: not yet signature-checked) from a
committed one. It can't find a stage folder it was creating either: those leak forever.
Molt writes a small journal *before* each phase, so recovery knows which side of the
commit point it is on and which stage folder belongs to the swap.

## Journal format

One JSON file per operation in flight, in a folder the caller passes in (Molt's data dir;
molt-store owns its location). Every write is `FsOps::write_atomic`: write `<file>.tmp`,
fsync, rename over, fsync the folder. A journal is therefore always one whole phase, and a
stale `.tmp` is ignored and removed. `version` is 1. The `version` is read before the rest
of the record, so a journal with another version (a newer Molt's, whose other fields may
have changed) is told apart from a damaged one. It is `Read::Unsupported`: reported and left
alone, never guessed at, never cleared (R2 F4, see "Unreadable journals" below).

**Swap**: `swap-<fnv1a64(target path)>.json`, so parallel swaps of different folders never
share one:

```json
{ "version": 1, "phase": "prepare" | "swap" | "commit",
  "target": "/apps/App", "parked": "/apps/App.molt-old",
  "stage": "/apps/.molt-stage-App-<pid>-<n>-<t>",
  "payload": "/apps/.molt-stage-App-…/app-2.0" | null, "hadOld": true }
```

**Relocation**: `relocate.json` (config saves are serialised, so there is one at a time):

```json
{ "version": 1, "phase": "applying" | "applied" | "undoing" | "committing",
  "moves": [ { "key": "owner/repo#portable", "from": "…", "to": "…",
               "toExisted": false, "state": "moving" | "renamed" | "copied" } ] }
```

## Swap states

| Step | Journal written first | On disk afterwards |
|---|---|---|
| 0 | (none) | `recover()` runs: the target is clean, with no `.molt-old` beside it |
| 1 | `prepare` (stage path chosen) | stage folder created (`create_dir`) |
| 2 | | extraction into the stage, flattening, macOS "before" signature check |
| 3 | | carry-over: user files are copied from the live old folder into the payload, and each is flushed to disk (`FsOps::sync_file`) |
| 4 | `swap` (payload, hadOld) | `target → target.molt-old` (if hadOld), then `payload → target` |
| 5 | | macOS "after" signature check of the target |
| 6 | `commit` (**the commit point**) | `.molt-old` removed, stage removed, journal removed |

Carry-over happens **in the stage, before the swap** (git-updater does it after the
swap, into the live folder). The finished folder is the same. The difference is that a
crash during carry-over now leaves the old version untouched and the stage disposable,
where git-updater would leave a new version missing some user files, with the old one
deleted by the next recovery.

A user **symlink** is carried over as a link, pointing where it pointed (`copy_tree`).
git-updater copied the bytes of its target, and silently dropped a link that pointed
nowhere or to a folder. Following links would make a dangling one abort every update of
that app, so Molt never follows them (D8-F17). A file whose name a case-insensitive file
system folds onto a name the new version ships (`config.ini` against `Config.ini`) still
replaces the shipped one, as it did before.

Each carried file is `fsync`ed before the `swap` phase is journaled, so deleting the
parked old version at commit can't lose it to a power cut (R2 F11).

A user file that **fails** to copy aborts the update before the swap. The stage is
removed, the old version stays live, and the error names the file. git-updater skipped
such a file silently. Molt prunes parked copies after a day, so a skipped file would be
lost for good (D8-F17).

## Recovery rules (`swap::recover`, `swap::recover_all`)

| Journal phase | Rule | Result |
|---|---|---|
| none | git-updater's: `.molt-old` without the target is renamed back; beside it, removed | old |
| `prepare` | remove the stage | old (untouched) |
| `swap` | if `.molt-old` exists: remove whatever is at the target, rename `.molt-old` back. Else if `hadOld`: the target was never parked, so it is the old version. Else (fresh install): remove the target | old |
| `commit` | remove `.molt-old` (or rename it to `.molt-old-<unique>` if it can't be deleted), remove the stage | new |

The journal is removed last. The legacy rule then runs as well, so a stray `.molt-old`
can't block the next swap.

### Unreadable journals (R2 F4)

| Journal | `recover` | `recover_all` | `recover_relocation` | `cleanup_leftovers` |
|---|---|---|---|---|
| Another `version` (a newer Molt's) | `Err`, journal kept; `begin` therefore refuses to start a swap of that app | reported `Err`, kept | `Err`, kept | no `.molt-stage-*` is pruned |
| Not parsable at all, or unreadable | cleared, then the parked-folder rule decides | reported `Err`, kept | `Err`, kept | no `.molt-stage-*` is pruned |

A newer Molt's journal may name the only copy of an app, so this Molt neither acts on it
nor removes it, and the folders it might name stay. The update of that app waits until a
Molt that understands the journal runs. The orphaned `<app>.molt-old-*` folders are still
pruned: they are never a journal's. A damaged journal that `recover_all` reported is
left for the user; `recover` for its own target clears it, because a journal is written
atomically and a half-written one is outside damage.

**Why each crash point recovers.** A rename is atomic. `.molt-old` only ever comes from
renaming the old target, and `begin()` guarantees that none exists before the `swap`
phase is written. So while `.molt-old` exists it is the whole old version, and anything at
the target is (part of) the new one. Taking each crash point in turn:

- **Before or during the `prepare` write:** at most a `.tmp` exists, and it is ignored.
- **During staging, extraction or carry-over:** the target was never touched, and the
  stage is removed.
- **Between the two renames:** the target is missing and `.molt-old` is whole, so it is
  renamed back.
- **After `payload → target`, before `commit` is durable:** the new version is
  uncommitted (possibly not signature-checked). It is removed and `.molt-old` is renamed
  back.
- **After the `commit` write:** the new version is accepted, and only deletions remain.
  These are idempotent: `remove_dir_all` on a half-deleted folder finishes it.
- **During recovery itself:** recovery is idempotent and the journal outlives it, so the
  next start repeats it from wherever it stopped.

## Relocation rules (`relocate`, `RelocationTxn`, `swap::recover_relocation`)

git-updater's sequence is relocate → save config → commit (or undo if the save fails).
Molt journals `applying` before any move. Each move is journaled `moving` before its
rename or copy, then `renamed` or `copied`. The phase becomes `applied` once every
folder has moved, `undoing` when undoing, and `committing` before cross-volume originals
are deleted.

| Phase | Rule |
|---|---|
| `applying`, `undoing` | The config can't have been saved (it is saved only after `relocate` returns), so every move is put back |
| `applied` | The save may or may not have landed. The caller passes `saved_folder_of(key)`, read from the config on disk: if it names a move's destination the moves stand (and originals of copies are deleted), otherwise they go back |
| `committing` | The config is saved; originals of copies are deleted |

Putting a move back is read from the folders, not from the recorded state, so it is
right whatever step a crash interrupted:

- **The original is still there:** the move was a copy (whole or partial) or nothing
  happened. The destination is removed, but only if this move created it (`toExisted` is
  false).
- **The original is gone:** the rename happened, and it is renamed back.

A move's source folder that exists but can't be listed is an error. It fails the whole
relocation, and every folder already moved goes back. git-updater's `dirHasFiles` read
it as "not installed": it skipped the move and saved a config pointing at an empty
folder (D8-F17).

## Bounded cleanup (`swap::prune`, `swap::cleanup_leftovers`)

git-updater never expired its leftovers. One machine had 33 config `.bak` files
(`electron/main.js` `saveConfigFile` writes one per save). `prune(dir, is_candidate, now,
policy)` removes the matching entries that are older than `max_age`, or beyond the newest
`keep_last` (default: one day, two kept). It takes `now` as a parameter, so it reads no
clock. It is for swap leftovers: molt-store keeps its own rotation of 10 config backups
(PLAN §5.1), which this policy must not replace.

`cleanup_leftovers` applies `prune` to what a swap can leave beside an app folder:
`.molt-stage-*` folders whose removal failed, and `<app>.molt-old-<unique>` folders that
were renamed aside because they couldn't be deleted. It never touches anything a live
journal names, and it prunes no `.molt-stage-*` at all while a swap journal exists that it
can't read (above), and it never touches `<app>.molt-old` itself: without `<app>`, that is the
only copy, and it belongs to recovery. Run it at startup, after recovery.

## Proof

These tests are in `crates/molt-install/tests/`:

- **`swap_faults.rs`** drives the swap through `FaultFs`, a fault-injecting `FsOps` over
  real temp dirs. It covers an update with carry-over, a fresh install and a rollback.
  - At **every** operation index it injects three faults: an error, a crash (a panic
    that also makes every later call panic, so no cleanup runs), and a torn crash (half a
    recursive delete or copy, or an atomic write's temp file and nothing else).
  - After each fault it runs `recover_all` and asserts the target is byte-identical
    (content, exec bit, symlinks) to the old or the new tree, with nothing left beside it
    and an empty journal folder.
  - It also crashes recovery itself at every operation, then recovers again.
  - Relocations get the same treatment: a same-volume rename, a cross-volume copy, a
    destination that already has files, and an app that isn't installed. The config
    save is modelled as one more fallible operation.
- **`swap_kill.rs`** runs the swap in a real child process and SIGKILLs it
  (TerminateProcess on Windows) before each operation in turn. It uses a stdin handshake,
  so every kill point is deterministic.

## FsOps

O3 extended `FsOps` in molt-install with `create_dir`, `remove_file`, `read_file`,
`write_atomic` and `modified`; R2 added `sync_file`. It also implemented `StdFs::copy_tree` (symlinks copied as
links, refusing to overwrite) and `make_temp_dir`. The journal and the cleanup go through
the seam, so faults are injected into them too.

## Not covered

- **Power loss.** The journal is fsynced, and so is each carried-over user file (R2 F11),
  but extracted files are not, so a power cut just after the `swap` phase could leave a
  payload with short files. The `swap` phase rolls back on recovery anyway. After
  `commit` the new files are assumed durable, as in git-updater.
- **The engine's state record.** The installed version and manifest are saved after
  `install_portable` returns. A crash in that gap leaves the new version on disk and the
  old record, so the next check offers the same update again. That is harmless.
- **Non-UTF-8 paths** can't be journaled. Such a swap fails before touching anything.
