# fixture-export (WP-F1)

Turns git-updater's pure functions into deterministic JSON fixtures in `../../fixtures/`.
git-updater at commit `e91c02d232be844b01e99edc4f7f6cd07c21c01e` is the behaviour spec; the
exporter refuses to run against any other commit. Output format and coverage:
[`fixtures/README.md`](../../fixtures/README.md).

## Use

```sh
./setup.sh                       # clone https://github.com/PlayingKarrde/git-updater OUTSIDE this repo,
                                 # check out the pinned SHA, npm ci --omit=dev (prints the checkout path)
node export.mjs <checkout>       # writes ../../fixtures/ (use --out DIR to write elsewhere, --only AREA for one area)
```

Node 22, no npm dependencies. Areas: `version assets config launch detect catalog platform install selfupdate runner`.
`<checkout>` must be at the pinned SHA with no modified tracked files (`lib/pin.mjs` checks `git rev-parse HEAD`).
`setup.sh` installs runtime dependencies only (`adm-zip`, needed to load `runner.js`, `install.js`, `selfupdate.js`); Electron and
the dev dependencies are not needed and are not installed (`--omit=dev --ignore-scripts`).

## How host-dependence is removed

- `export.mjs` re-executes itself with `LC_ALL=C TZ=UTC` and throw-away `GITUPDATER_CONFIG_DIR` / `GITUPDATER_DATA_DIR`, then asserts a POSIX
  path separator and the `en-US` collation locale (`assetChoices` breaks ties with `localeCompare`).
- Every call that depends on `process.platform` / `process.arch` runs inside `withPlatform` / `withArch` / `withPlatformAsync`
  (`lib/util.mjs`), and the pinned values are recorded in the case's `input`. Functions that read the arch without taking a parameter
  (`resolveAsset`, `retypeIfUnavailable`, `appImageAsset`) are called once per arch.
- Matrix: win32 x64/arm64/ia32, darwin x64/arm64 (with the universal and companion-zip handling), linux x64/arm64/ia32;
  linux flavours null/deb/rpm and Windows flavours null/msi/exe; hosts null, Ubuntu 22.04/24.04/26.04/28.04, Debian 12, Fedora 42, openSUSE 15.6.
- Functions that need `os.homedir()` get explicit directories (`dirs`, `portableRoot`).
- I/O helpers are exercised against a scratch directory built from the case's own description (`stripDirs`, `detectInstallerKind`, `versionFolders`),
  or with the I/O function injected (`renameWithRetry`), or with `platform.installedApps` etc. stubbed (`detect.*`).
- Unexported helpers (`core.splitVer`, `detect.tokenRuns`, `detect.tokens`, `detect.procMatches`, `mac.STORE_MANAGED`) are reached by
  `lib/internals.mjs`, which compiles the pinned file's own source with one extra export line. The checkout is never modified.
- `detect.osRelease()` caches and reads `/etc/os-release`, so each case runs in a fresh child process (`lib/osrelease-child.cjs`) with the file and platform stubbed.

## Corpus (`corpus/`, all committed, so the export is offline)

| File / dir | What | How made |
| --- | --- | --- |
| `from-tests.json` | Every call the 25 git-updater test files make to the fixtured functions, args as passed, with the test name | `node extract-test-corpus.mjs <checkout>` runs each test file under `node --test` with `lib/record-hook.cjs` preloaded; it wraps the module exports, records outermost calls, and scrubs author home paths, random temp suffixes and the recording machine's os-release |
| `releases/*.json` + `repos.txt` | Real asset-name lists of 45 public projects (tag, prerelease flag, sorted asset names; no URLs or sizes) | `corpus/fetch-releases.sh` (GitHub API via `gh`; only used when refreshing the corpus) |
| `versions.json`, `version-pairs.json` | Version strings and compare pairs: tricky ones from the tests, Brave registry-vs-tag, four-part, `v` prefixes, date tags, prerelease suffixes, non-numeric tags | hand-written, with notes |
| `asset-probes.json`, `configs.json`, `names.json`, `inventories.json`, `installers.json` | Hand-written probes for shapes no test or release covers | hand-written |
| `platform/<kind>/*` | Registry hive text, tasklist CSV, system_profiler JSON, Info.plist, ps, dpkg, rpm, flatpak, snap, Exec= lines, os-release | hand-written, plus two scrubbed captures from a Fedora machine (stock-package rpm sample, `/etc/os-release`) |

## Layout

`export.mjs` (driver) - `gen/<area>.mjs` (one generator per area, returns `Fixture[]`) - `lib/` (`util.mjs` Fixture class and stable JSON, `corpus.mjs` loaders,
`lists.mjs` release/matrix lists, `pin.mjs`, `internals.mjs`, `record-hook.cjs`, `osrelease-child.cjs`).
A full run also regenerates `fixtures/index.json` and the coverage table inside `fixtures/README.md`.
