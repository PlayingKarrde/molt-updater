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
| D8-F1 | Odd config input crashes with a raw TypeError: a `null` app entry, or an installer kind named `toString`, `__proto__` or `constructor` (an inherited property lookup) | A typed `MoltError::Config` / validation error naming the entry. Installer kinds are matched against the closed set (`msi`, `nsis`, `inno`, `pkg`, `deb`, `rpm`) only. |
| D8-F2 | `validateConfig` accepts duplicate apps (same `owner/repo#type`), numeric owner/repo and a whitespace-only `tagPrefix` | Molt's schema v1 rejects all three with a `ConfigProblem` saying which app and why. Duplicates use the case-insensitive key (ARCHITECTURE.md, "Decided"). The **importer** (S21) skips such entries with a reason instead of failing the whole import. |
| D8-F3 | `buildSummary` prints `undefined` for a missing reason or `to`, and prints an unknown status like a failure | No `undefined` text, ever. A missing reason renders as the error's default copy; an unknown status is unrepresentable in Rust. |
| D8-F4 | `resolveAsset`, `retypeIfUnavailable` and `appImageAsset` read `process.arch`; `detect.nameMatches` defaults to `process.platform`; `assetChoices` breaks ties with the host's ICU `localeCompare` | Platform, arch and OS release are always explicit parameters (PLAN §8.2 rule 3). Ties break by a fixed, documented order: byte-wise comparison of the lower-cased name, then of the original name. Fixture cases that depended on host values are run with the values recorded in their `input`. |
| D8-F5 | Version components past 2^53 lose precision, so `99999999999999999999.1` equals `99999999999999999998.1` | Numeric components compare exactly (arbitrary length, compared as digit strings after stripping leading zeros). |
| D8-F6 | git-for-windows style rebuilds compare equal: `v2.56.1.windows.2` = `v2.56.1.windows.1` = `v2.56.1` | A trailing `.<word>.<n>` rebuild counter is compared after the main version: `2.56.1.windows.2` > `2.56.1.windows.1` > `2.56.1`. Molt will therefore offer these rebuilds. Applies only to that exact shape. Other suffix handling is unchanged (see K1). |
| D8-F7 | `validateConfig` and `planRelocations` mutate their arguments | Pure functions take inputs by reference and return new values. Fixture fields that capture the mutation (`inputAfter`, `newConfigAfter`) are compared against the returned value instead. |
| D8-F8 | `resolvePortableDir(null, "x")` returns `"null/x"` | Unrepresentable: the root is not optional at that call. A missing portable folder is `MoltError::PortableFolderUnset` earlier in the flow. |

## Keep (reproduce exactly)

| ID | git-updater behaviour | Why it stays |
|---|---|---|
| D8-K1 | `2026-12-06` compares older than bare `2026`; `4.8-stable` compares older than `4.8` | Rare in practice, and changing pre-release/suffix ordering risks regressions across hundreds of real tags. Revisit only with evidence from a real repo. |
| D8-K2 | Installer flavour is a preference, not a filter: asking for `rpm` when only a `.deb` exists still picks the `.deb`, and the reverse | Deliberate fallback in git-updater. The installed-flavour logic upgrades in place when it can, and still installs something when it can't. |
| D8-K3 | `/regex/` asset patterns use JavaScript semantics: unanchored, case-sensitive, lookahead allowed, and `//` matches everything | Keep the **meaning**. Implement with the `regex` crate plus `fancy-regex` only for patterns that need lookaround. Document any pattern JS accepts that Molt can't (backreferences, etc.) and turn it into a clear "pattern not supported" error rather than a silent mismatch. Engine-specific error messages (fixtures flagged `messageIsEngineSpecific`) are compared by kind, not text. |
| D8-K4 | A catalog entry with `platforms: []` is offered **nowhere** | Match JS. This corrects O1's placeholder `molt_catalog::on_platform`, which treats an empty list as everywhere. |
| D8-K5 | Linux inventory matching ignores the catalog's name regex and compares package identifiers exactly | Deliberate strictness (git-updater INTERNALS: `ed` is not Bedrock Panel; the `git` package is not git-updater). |
