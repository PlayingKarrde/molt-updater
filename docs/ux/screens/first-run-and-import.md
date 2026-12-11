# First run and the git-updater import wizard

PLAN §4.6 (first run) and §5.4 (import). The import wizard is also reachable later from
Settings › Import and from the empty table's **Import from git-updater…**.

---

## 1. When first run happens

First run = Molt starts and its config file doesn't exist. (A config that exists but
has no apps is *not* a first run: the main window opens with the empty state.)

First run is a **full-window flow** in the main window (no sidebar or table), one step
per page, with **Back** and a primary button at the bottom right, and a step indicator
("Step 2 of 3") at the top. Closing the window during first run quits; nothing is saved
until the final step except the token (saved when entered, as in Settings).

At startup Molt looks for git-updater's config in this order: `GITUPDATER_CONFIG`,
`GITUPDATER_CONFIG_DIR/config.json`, then the default location per OS
(`%APPDATA%\git-updater\config.json`, `~/Library/Application Support/git-updater/config.json`,
`$XDG_CONFIG_HOME` or `~/.config/git-updater/config.json`). Found means the file exists and
parses.

```
Path A (git-updater found):  Welcome → Import (preview) → GitHub token → Done
Path B (not found):          Welcome → Portable apps folder → GitHub token → Done
```

## 2. Steps

### Step 1: Welcome

```
┌────────────────────────────────────────────────────────────┐
│                         (Molt logo)                         │
│                     Welcome to Molt Updater                 │
│   Molt keeps apps up to date from their GitHub releases.    │
│   It checks when you ask, shows you what changed, and       │
│   installs updates safely: if anything goes wrong, the      │
│   previous version stays.                                   │
│                                                            │
│                                          [Get started]      │
└────────────────────────────────────────────────────────────┘
```

Primary: **Get started**. Focus starts on it.

### Step 2A: Import from git-updater (Path A)

```
Step 2 of 3
Import your 23 apps from git-updater?
Found git-updater's settings at C:\Users\…\AppData\Roaming\git-updater\config.json.

┌ Apps (23) ──────────────────────────────────────────────────┐
│ ARTCRAFT  → C:\Art                                    16 apps│
│   photocraft · vectorcraft · filmcraft · … (show all)        │
│ APPS      → C:\PortableApps\Apps                       4 apps│
│ GAMES     → D:\Games                                   3 apps│
│ Portable apps folder: C:\PortableApps                        │
│ Installed versions found for 21 portable apps.               │
└──────────────────────────────────────────────────────────────┘
┌ Won't be imported (1) ──────────────────────────────────────┐
│ ⚠ owner/thing (portable): its category "Tools" isn't defined │
└──────────────────────────────────────────────────────────────┘
ⓘ Molt only reads git-updater's files and doesn't move any app.
  Your apps stay where they are, and Molt manages them in place.
⚠ Don't run git-updater and Molt for the same apps. If both update
  the same folder, the last one to update wins and the other shows
  the wrong version. Once you've imported, you can uninstall
  git-updater.
  Your GitHub token can't be carried across; you can add it next.

[Choose a different file…]        [Back]  [Skip]  [Import 23 apps]
```

| Element | Spec |
|---|---|
| Heading | "Import your {n} apps from git-updater?" (n = importable count). |
| Source line | "Found git-updater's settings at {path}." Path start-ellipsized, full in tooltip. |
| Apps group | Grouped by category in git-updater's order: name, folder, count, first 4 app names + "(show all)" expanding the full list (app name, type badge, beta badge, "custom folder"/"custom download" markers). Then "Portable apps folder: {path}" and "Installed versions found for {k} portable apps." (from git-updater's `state.json`; if missing: warning "git-updater's install records weren't found, so portable apps will show their version as Unknown until they're next updated."). |
| Won't be imported | Shown only if any. Each: "{owner}/{repo} ({type}): {reason}". Reasons (`import.skip.*`): category not defined; missing owner or repo; owner or repo containing "/" or "#"; type not portable or installer; a setting with the wrong kind of value; unknown installer kind; empty tag prefix; duplicate entry; an entry that isn't an app; a bad category (no name, no folder, or defined twice). |
| Imported without their download pattern | Shown only if any (`import.cleared.heading`). These apps **are** imported, on automatic download choice. Each: "{owner}/{repo} ({type}): {reason}" with `import.skip.pattern`. |
| Settings carried | One muted line: "Also brings across: Check for updates when Molt opens ({on/off})." |
| Notices | The two notices above (info: files untouched; warning: don't run both). The token line. |
| Buttons | **Choose a different file…** (file picker; re-renders the preview, or shows "That file isn't a git-updater config: {error}"), **Back**, **Skip** (goes to Path B's folder step), **Import {n} apps** (primary). |
| Errors | Found config fails to parse: this step shows "git-updater's settings couldn't be read: {error}." with **Choose a different file…** and **Skip**. |

Import runs instantly (no network); then step 3.

### Step 2B: Portable apps folder (Path B)

```
Step 2 of 3
Where should portable apps go?
Molt puts each portable app in its own folder inside this one, for
example C:\PortableApps\ShareX. You can change this later, and give
categories their own folders.
[ C:\PortableApps                                   ] [Choose…]
Have git-updater settings somewhere else? Import from a file…
                                              [Back] [Skip] [Continue]
```

- The field is prefilled with a suggestion: Windows `%USERPROFILE%\PortableApps`, macOS
  `~/Applications`, Linux `~/Applications`. (Suggestion only; not created until an app
  is installed.)
- **Choose…** opens a folder picker. The field accepts typing; validation on Continue:
  must be an absolute path; if it exists it must be a folder; if it's a file:
  "That's a file, not a folder."
- **Skip**: no folder set; the banner and the Add sheet will ask later.
- **Import from a file…** opens the file picker and switches to Step 2A with that file.

### Step 3: GitHub token (optional)

```
Step 3 of 3
Add a GitHub token? (optional)
Without one, GitHub allows 60 requests an hour per network. Checking
23 apps uses about 23, so you could run out after a couple of checks.
With a token, it's 5,000 an hour.
A fine-grained token with Public repositories (read-only) access
and no other permissions is enough. Create one on GitHub ↗
[ github_pat_…                                  ] [Save token]
(git-updater's token can't be imported: it was encrypted in a way only
git-updater can read.)                                 ← only on Path A
                                              [Back] [Skip] [Continue]
```

Same token states and messages as Settings › GitHub access. **Continue** is enabled
when a token is saved or the field is empty; with unsaved text in the field, Continue
saves it first (and stays on the step if the token is rejected). If `GITHUB_TOKEN` is
set: "Molt will use your GITHUB_TOKEN environment variable. You can still save a token
here." The "{n} apps uses about {n}" sentence appears only when n ≥ 10.

### Step 4: Done → main window

No separate page: Continue on step 3 writes the config and opens the main window.

- Path A: rows show imported state: Current from the inventory and git-updater's
  install records, Available "—", status `not-checked`/`not-installed`. The first-run
  banner: "Check all {n} apps for updates now? [Check all] ✕". Toast: "Imported {n} apps
  and {c} categories. You can uninstall git-updater now."
- Path B: the empty table state (`main-window.md` §5.4).
- If check on open was imported as on, Molt does **not** auto-check on this first open;
  it shows the banner instead (so the user sees the imported list before anything runs).

## 3. Import wizard (later runs)

From Settings › Import or the empty table. A **sheet** (600 wide) with two pages:
Preview → Result.

**Preview** is Step 2A's content with these differences:

- Heading: "Import from git-updater".
- Merge rule (PLAN §5.4): apps already in Molt with the same `owner/repo#type` are
  skipped and listed under "Already in Molt ({n})" (collapsed).
- Categories: a git-updater category whose name matches a Molt category
  (case-insensitive) is merged; if their folders differ, Molt keeps its own folder and
  the preview says "Games: Molt keeps its folder D:\Games (git-updater used E:\Games).
  Apps imported into Games will be looked for in D:\Games." New categories are added
  at the end.
- Portable apps folder: if Molt already has one, it's kept, with the note "Molt keeps
  its portable apps folder ({molt}); git-updater's was {gu}." If Molt has none,
  git-updater's is used.
- `checkOnOpen` is not changed on later imports.
- Button: **Import {n} apps** (disabled with "Nothing new to import" when n = 0).

**Result** page: "Imported {n} apps and {c} categories." + "{s} skipped" (expandable list)
+ the don't-run-both warning + **Done** (closes; selects All apps; offers the check banner
for the newly imported apps: "Check the {n} imported apps now?").

Import is one Activity entry. It is not undoable through Undo (it can add dozens of
apps); the result page says "To undo, select the imported apps and choose Stop tracking."
and the imported rows are pre-selected when Done is pressed, so that is one step.
