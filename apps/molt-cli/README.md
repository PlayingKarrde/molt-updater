# molt

Molt Updater's command line: the verbs of git-updater's `bin/watch.js`, driving the same
engine as the window. (PLAN §5.6, WP-S11.)

```text
molt check        [--only owner/repo]
molt update       [--only owner/repo] [--dry-run] [--force | --updates-only]
molt list-assets  owner/repo
```

Global flags, before or after the verb: `--json`, `--config FILE`, `--config-dir DIR`,
`--data-dir DIR`, `--help`, `--version`.

## From watch.js

| watch.js | molt |
|---|---|
| `--config p` | `--config FILE` (same as `MOLT_CONFIG`) |
| `--state p` | None. Molt keeps `state.json` and the update lock in the config folder; `--config-dir DIR` moves all of them. `--state` is refused with that explanation. |
| `--only owner/repo` | Same. Also `owner/repo#portable` or `#installer`. Case is ignored. A repo tracked as both types matches both. Matching nothing runs nothing: an empty summary, exit 0, and a line on stderr. |
| `--dry-run`, `--force` | Same on `update`. Accepted and ignored on `check`, as before. |
| `--json` | One protocol line per engine event (below), not one `{results, summary}` object. |
| `update` also installed apps that weren't installed | Same: `update` updates the installed apps that have a newer release and installs the ones that aren't installed. `update --updates-only` leaves the missing ones alone. `--force` reinstalls everything. |
| output | The summary text from `molt-core`'s `build_summary`: a header, then one line per app (`✓` updated, `·` current or skipped, `✗` failed, `…` waiting for an installer). Failures use Molt's wording. |

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done. A `check` that found failures still exits 0, as `watch.js check` did. |
| 1 | `update`: at least one app failed, or a rate limit cut the run short (`watch.js`: 1). |
| 2 | Usage error: unknown flag, missing argument, no `owner/repo` (`watch.js`: 2). |
| 3 | Molt couldn't run: `config.json` unreadable, the engine stopped, or GitHub refused `list-assets`. (`watch.js` used 1.) |
| 4 | Another Molt (the window, or another `molt` command) already holds the update lock. Nothing was changed. (`watch.js` used 1.) |
| 130 | Stopped with Ctrl-C. |

## Ctrl-C

The first Ctrl-C sends `Cancel` for everything and waits for the engine to finish what it
can't stop (an install that has started). The summary lists what finished and what was
cancelled. A second Ctrl-C stops waiting; an install left half-done is recovered the next
time Molt starts. Either way the exit code is 130.

A GitHub rate limit ends the run, as it did in `watch.js`: the CLI says when the limit
resets, cancels the jobs waiting for it, and shows the summary. An `update` cut short this way
exits 1.

## The update lock

An install holds the update lock; `check` and `--dry-run` never wait for it. When another
Molt holds it, the engine queues the installs and raises its "another Molt is updating" banner;
the CLI cancels the queue, says who holds the lock, and exits 4. Apps that finished before
the lock went elsewhere are still listed.

## `--json`

stdout carries nothing but protocol lines, one per engine event, flushed as they arrive:

```json
{"v":1,"seq":0,"at":1765360000000,"event":"hello","protocol":1,"moltVersion":"0.1.0"}
```

The envelope and the events are `molt_engine::protocol` (`docs/ARCHITECTURE.md`, "Event
protocol"); `seq` counts from 0 with no gaps, and the stream ends with `stopped`. A run's
result is its `batchFinished` (`summary.counts`, `summary.text`). Text meant for a person
(errors, "Cancelling") goes to stderr in both modes.

One line is the CLI's own, because a query has no engine event: `list-assets --json` adds

```json
{"v":1,"seq":5,"at":1765360000000,"event":"assets","repo":"owner/repo","tag":"v1.2.3","assets":[{"name":"a.zip","size":10}]}
```

before `stopped`. Consumers ignore events they don't know.

## Folders and environment

`MOLT_CONFIG`, `MOLT_CONFIG_DIR` and `MOLT_DATA_DIR` as in `molt-store`; the matching flags
win over the variables. `GITHUB_TOKEN` raises GitHub's limit from 60 to 5,000 an hour.

## Code

`src/engine.rs::start_engine` is the only place that calls `molt_engine::spawn`. The tests
(`tests/cli.rs`) stand in for the engine with `molt_engine::channel()` and
`event_channel()`; goldens are in `tests/golden/` (`MOLT_BLESS=1` rewrites them; read the
diff).
