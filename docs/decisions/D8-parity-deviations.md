# D8: Where Molt deliberately departs from git-updater

> **Status: accepted 2026-12-10.**

The golden fixtures (`fixtures/`, WP-F1) record what git-updater @ `e91c02d` **does**,
including behaviour that looks wrong (`fixtures/README.md`, "Suspicious behaviour").
Molt reproduces the fixtures exactly, **except** for the cases below.

**Rules for every port (S1–S5 and later):**
1. A deviation is allowed only if it is listed here.
2. Each deviating fixture case is overridden **in the Rust test**, never by editing the
   fixture file. The override names the fixture case and cites this document's row ID
   (for example `// D8-F5: git-for-windows rebuilds compare higher`).
3. Something suspicious that isn't listed here is **reproduced** and reported to the
   coordinator. It is not fixed on the spot.

## Fix

| ID | git-updater behaviour | Molt behaviour |
|---|---|---|
| D8-F1 | Odd config input crashes with a raw TypeError: a `null` app entry, or an installer kind named `toString`, `__proto__` or `constructor` (an inherited property lookup) | A `null` app entry cannot exist in a v1 file: serde refuses it on load (`ConfigProblem::Syntax`, with line and column), and the importer skips it with a reason. Installer kinds are matched against the closed set (`msi`, `nsis`, `inno`, `pkg`, `deb`, `rpm`) only; an unknown kind on an installer is skipped by the importer (D8-F11). |
| D8-F2 | `validateConfig` accepts duplicate apps (same `owner/repo#type`), numeric owner/repo and a whitespace-only `tagPrefix` | Molt's schema v1 rejects all three with a `ConfigProblem` saying which app and why. Duplicates use the case-insensitive key (ARCHITECTURE.md, "Decided"). The **importer** (S21) skips such entries with a reason instead of failing the whole import. |
| D8-F3 | `buildSummary` prints `undefined` for a missing reason or `to`, and prints an unknown status like a failure | No `undefined` text, ever. A missing reason renders as the error's default copy; an unknown status is unrepresentable in Rust. |
| D8-F4 | `resolveAsset`, `retypeIfUnavailable` and `appImageAsset` read `process.arch`; `detect.nameMatches` defaults to `process.platform`; `assetChoices` breaks ties with the host's ICU `localeCompare` | Platform, arch and OS release are always explicit parameters (PLAN §8.2 rule 3). Ties break by a fixed, documented order: byte-wise comparison of the lower-cased name, then of the original name. Fixture cases that depended on host values are run with the values recorded in their `input`. |
| D8-F5 | Version components past 2^53 lose precision, so `99999999999999999999.1` equals `99999999999999999998.1` | Numeric components compare exactly (arbitrary length, compared as digit strings after stripping leading zeros). The same applies to digit runs inside prerelease labels (`rc99999999999999999999` > `rc99999999999999999998`). |
| D8-F6 | git-for-windows style rebuilds compare equal: `v2.56.1.windows.2` = `v2.56.1.windows.1` = `v2.56.1` | A trailing `.windows.<n>` rebuild counter (git-for-windows; `windows` matched ASCII case-insensitively) is compared after the main version: `2.56.1.windows.2` > `2.56.1.windows.1` > `2.56.1`. Molt will therefore offer these rebuilds. Any other word (`1.2.3.beta.2`) is unchanged and stays equal to `1.2.3`. Other suffix handling is unchanged (see K1). |
| D8-F7 | `validateConfig` and `planRelocations` mutate their arguments | Pure functions take inputs by reference and return new values. Fixture fields that capture the mutation (`inputAfter`, `newConfigAfter`) are compared against the returned value instead. |
| D8-F8 | `resolvePortableDir(null, "x")` returns `"null/x"` | Unrepresentable: the root is not optional at that call. A missing portable folder is `MoltError::PortableFolderUnset` earlier in the flow. |
| D8-F9 | App identity is case-sensitive in two places: `planRelocations` pairs old/new entries by `` `${owner}/${repo}#${type}` `` as written, and `matchInstalled` marks an entry tracked only when the caller's set holds its **lower-cased** `owner/repo` | Identity is case-insensitive everywhere (ARCHITECTURE "Decided: key case"). `plan_relocations` pairs `O/R#portable` with `o/r#portable`; `match_installed` takes `BTreeSet<RepoRef>`, which matches regardless of case. Fixture adapters drop non-lower-case tracked strings to reproduce the JS expectation. |
| D8-F10 | `isInstalledAppPath` resolves a relative path against `process.cwd()` and uses the host's `path` flavour; a `system_profiler` payload whose `SPApplicationsDataType` is not a list throws a raw TypeError out of `installedApps` (the `scanAppBundles` fallback never runs) | The app-path rule is POSIX and host-independent; a relative path is never an installed app. A malformed payload yields no records, so the directory-scan fallback runs. |
| D8-F11 | `validateConfig` throws on git-updater-shaped values that a typed v1 config cannot hold: a `type` other than portable/installer, a non-string `tagPrefix`/`asset`/`category`/`install.dir`, a non-object `install`, an unknown `install.kind` on an installer; it ignores an unknown `install.kind` or non-array `install.args` on a portable entry | In a v1 file serde refuses these on load (`ConfigProblem::Syntax`). The importer (S21) skips such an entry with its reason (`BadType`, `WrongFieldType(field)`, `BadInstallerKind`; null entries per D8-F1, numeric owner/repo per D8-F2) and drops the ignored portable-only values. A git-updater file with no `repos` is `import.badFile`; a v1 file with no `apps` is a valid empty config. |
| D8-F12 | `resolveAsset` flags an invalid saved `/regex/` with `chooseAsset: true` (fixture "an invalid saved regex surfaces the regex error without chooseAsset", whose name is wrong) | An invalid pattern is `MoltError::Config(BadAssetPattern)`, refused by `config::validate` at load, so `resolve_asset` never sees one from a valid config. The importer clears a pattern Molt cannot compile (D8-K3) with a reason and keeps the app on auto-pick. |
| D8-F13 | User-facing text is git-updater's: `buildSummary` prints the raw error/note text, retype notes read "switched to Portable — …", and `LICENCE_AGREEMENT` / `PKG_IN_DMG` / mount-failure text name git-updater | Wording comes from `docs/ux/copy.md` (PLAN §8.2.1: the plan wins for UX). Errors are typed `MoltError`s rendered from copy.md. Fixture tests compare structure and substitute the fixture's wording for Molt's exact text before comparing; constants pinned by `platform/mac/constants.json` are fixture data, never shown. |
| D8-F15 | After a 404 on the release lookup, `repoMissing` returns `e.status === 404`, so a rate limit, a 5xx or a network failure on the repo-exists probe is shown as "no releases found" | The probe's own error is returned (`RateLimited`, `Http`, `Network`). Only a 200 from the probe is `NoReleases`, and only a 404 is `RepoMissing`, so a temporary failure is never reported as "no releases". (Row text provisional: the coordinator owns D8 wording at integration.) |

## Keep (reproduce exactly)

| ID | git-updater behaviour | Why it stays |
|---|---|---|
| D8-K1 | `2026-12-06` compares older than bare `2026`; `4.8-stable` compares older than `4.8` | Rare in practice, and changing pre-release/suffix ordering risks regressions across hundreds of real tags. Revisit only with evidence from a real repo. |
| D8-K2 | Installer flavour is a preference, not a filter: asking for `rpm` when only a `.deb` exists still picks the `.deb`, and the reverse | Deliberate fallback in git-updater. The installed-flavour logic upgrades in place when it can, and still installs something when it can't. |
| D8-K3 | `/regex/` asset patterns use JavaScript semantics: unanchored, case-sensitive, lookahead allowed, and `//` matches everything | Keep the **meaning**. Implement with the `regex` crate plus `fancy-regex` only for patterns that need lookaround. Document any pattern JS accepts that Molt can't (backreferences, etc.) and turn it into a clear "pattern not supported" error rather than a silent mismatch. Engine-specific error messages (fixtures flagged `messageIsEngineSpecific`) are compared by kind, not text. A `fancy-regex` pattern that exceeds its backtracking limit counts as not matching. The case-insensitive catalog patterns must fold case the JavaScript way (no non-ASCII to ASCII folding). |
| D8-K4 | A catalog entry with `platforms: []` is offered **nowhere** | Match JS. This corrects O1's placeholder `molt_catalog::on_platform`, which treats an empty list as everywhere. |
| D8-K5 | Linux inventory matching ignores the catalog's name regex and compares package identifiers exactly | Deliberate strictness (git-updater INTERNALS: `ed` is not Bedrock Panel; the `git` package is not git-updater). |
