# Details pane

Everything about one app, editable in place. Replaces git-updater's Add-form-as-Edit-form
(U2), the "Preview download" menu item, the per-app config.json overrides (U5) and the
hover tooltips that held the folder and the full failure reason (U1).

Docked at the right of the main window (width 340, resizable 280–520). At narrow widths it
becomes an overlay (`window-sizing.md`). Scrolls vertically as one column; the header
stays pinned.

The pane has three modes: **single app**, **multi-selection**, **nothing selected**.

---

## 1. Single app

```
┌─────────────────────────────────────┐
│ ShareX                            ✕ │  H1 header (pinned)
│ ShareX/ShareX ↗                     │
│ [Portable] [Beta]                   │
├─────────────────────────────────────┤
│ ⬆ Update available                  │  H2 status block
│ 16.1.0 → 17.0.0 · released 3 days ago│
│ [Update]  [Skip 17.0.0]             │
│ Checked 2 min ago                   │
├─────────────────────────────────────┤
│ ⓘ Switched to Installer             │  H3 notice (only when present)
│ This app publishes no portable build│
│ for Windows, so updates install     │
│ system-wide and will ask for        │
│ authorization.        [Dismiss]     │
├─────────────────────────────────────┤
│ WHAT'S NEW IN 17.0.0                │  H4 release notes
│ • Added scrolling capture…          │
│ • Fixed …                           │
│ [Show more]   View on GitHub ↗      │
├─────────────────────────────────────┤
│ DOWNLOAD                            │  H5 download
│ ShareX-17.0.0-portable.zip · 12.4 MB│
│ Picked automatically    [Change…]   │
│ Last install verified with GitHub's │
│ SHA-256 digest.                     │
├─────────────────────────────────────┤
│ SETTINGS                            │  H6 app settings
│ Type      (•Portable)( Installer)   │
│ Category  [Apps            ▾]       │
│ Folder    C:\PortableApps\ShareX    │
│           [Change…] [Open]          │
│ Updates   [✓] Include beta versions │
│           [ ] Pause updates         │
│ Repository ShareX/ShareX [Change…]  │
│ ▸ Advanced                          │  H7 advanced (collapsed)
├─────────────────────────────────────┤
│ HISTORY                             │  H8 per-app activity
│ Today 09:14  Updated 16.0.1 → 16.1.0│
│ 2 Dec        Checked: up to date    │
│ Show all in Activity                │
├─────────────────────────────────────┤
│ Stop tracking ShareX                │  H9 danger text button
└─────────────────────────────────────┘
```

### H1 Header (pinned)

| Element | Spec |
|---|---|
| Name | The repo name, heading level 2, wraps to 2 lines then ellipsizes. |
| `owner/repo ↗` | Link button: opens `https://github.com/{owner}/{repo}` in the browser. |
| Badges | Type, Beta, Paused (same as the row). |
| ✕ | Collapses the pane (`Ctrl+I`). Accessible name "Hide details". In overlay mode it closes the overlay. |

### H2 Status block

Content depends on the row state; the mapping is in `row-states.md` §3 (primary + extra
actions). Layout:

- Line 1: state icon + status text (same as the row, never truncated here).
- Line 2: versions. Present: "{cur} → {new}" when an update exists, else "{cur}";
  not present: "Not installed · latest {new}". Then " · released {age}".
- **Failure and attention states** replace line 2 with the full reason
  (`copy.md` §Row failure reasons, long form) and, for `failed`, a **Copy error** button
  that copies the full engine error text plus app key and Molt version.
- **Working states** show a progress area:
  - `downloading`: determinate bar, "{done} of {total} MB · {rate}/s" and "about {eta}
    left" once the rate is stable (after 3 s); unknown size: indeterminate bar and
    "{done} MB".
  - Other working states: indeterminate bar + one detail line (for `queued`, *why* it
    waits; for `verifying`, the method: "Checking GitHub's SHA-256 digest" / "Checking
    the release's SHA256SUMS file"; for `installing`, "Installing silently" or
    "Swapping in the new version"; for `waiting-installer`, "Finish the installer
    window. Molt will notice when it's done.").
- Buttons: primary first, then extras as secondary buttons. Wrap to a second line if
  needed.
- Last line, muted: "Checked {age}" or "Not checked yet". With `stale`: "Last checked
  {age} (before Molt was restarted)".

### H3 Notice

Shown when the app has the `notice` flag. One notice at a time, newest wins (older ones
remain in Activity). Kinds: retype to Portable, retype to Installer, relocation note
("already had files"), verification warning ("no checksum"). Copy in `copy.md` §Notices.
**Dismiss** clears the flag. Role: info (retype, relocation) or warning (verification).

### H4 Release notes

- Heading "What's new in {new}" (or "Release notes for {cur}" when up to date).
- The release body rendered from Markdown: headings (scaled down one level, max h3),
  paragraphs, lists, bold/italic, inline code, code blocks (monospace, horizontally
  scrollable), links (open in the browser; show the URL in the tooltip). Images are
  **not** loaded; they show as their alt text in brackets. Raw HTML is shown as text.
- Collapsed to 12 lines with a fade and **Show more** / **Show less**.
- **View on GitHub ↗** opens the release page.
- **Earlier releases**: when the installed version is more than one release behind and
  the engine reports the count, a line "You're {n} releases behind. Show all notes" loads
  the in-between releases on demand (one API call) and renders each under its own
  heading, newest first. See `open-questions.md` Q7.
- Empty states: not checked → "Check this app to see its release notes."; release has no
  body → "This release has no notes." + View on GitHub; loading (on-demand fetch) →
  skeleton lines; error → "Couldn't load the notes. Retry".

### H5 Download

The file the next update will use. Port of git-updater's *Preview download*.

| Line | Content |
|---|---|
| File | "{asset name} · {size}" (name wraps at `-`, `_`, `.`). Unknown (not checked): "Check this app to see which file it will download." |
| Source | "Picked automatically" or "Your choice: `{pattern}`". When the automatic pick was close (`close`), add in warning role: "Several files looked equally right. Check this is the one you want." |
| Button | **Change…** opens the download chooser (§4). Locked while install fields are locked. |
| Verification | After an install: "Last install verified with GitHub's SHA-256 digest." / "…with the release's {file} file." / warning role: "Last install wasn't verified: the release publishes no checksum." Before any install: hidden. |
| Installer flavour | Installer apps, when the engine reports it: "Matches your installed {MSI/EXE/deb/rpm} version." |

### H6 Settings

All fields save as you go. Rules per control type:

- **Toggles, segmented controls, dropdowns**: save on change.
- **Text fields**: save on `Enter` or when focus leaves, after validation passes. While
  invalid, the field shows the error under it and keeps the last saved value in force;
  `Esc` reverts the text to the saved value.
- **Folder pickers**: save when the picker returns a folder.
- Changes that move files or change what is downloaded raise an **undo toast**
  (`dialogs-and-toasts.md` §T). Others save silently.
- A save that fails (disk error, validation in the engine) reverts the control and shows
  an error toast with the reason.

| Field | Control | Behaviour |
|---|---|---|
| **Type** | Segmented: Portable · Installer | If the latest release is known and publishes no build of a type, that segment is disabled with tooltip "{owner}/{repo} publishes no {type} build for {platform}." Changing type: the row keeps its position, gets the new key, and is checked. If an entry with the new key already exists: refused, inline error "You already track {owner}/{repo} as {type}." Confirmation-free; undo toast states the consequence (`copy.md` §Type change). The portable folder is left as it is. |
| **Category** | Dropdown: "No category", each category, separator, "New category…" | Portable apps: moving files (row → `moving`), undo toast. Installer apps: no files move; silent save. "New category…" opens the New category dialog, then assigns the app to it. Hidden when no categories exist and replaced by a link "Create a category…". |
| **Folder** (portable only) | Read-only path (selectable text, start-ellipsized) + **Change…** + **Open** + "Use default" link when a custom folder is set | Change… opens a native folder picker at the current folder (or nearest existing parent). After picking, a checkbox row appears inline: "[✓] Put it in a subfolder named {repo} (installs to {path})" with **Move here** / **Cancel** buttons, because this choice decides the final path (parity with git-updater's "subfolder" checkbox). Move here → `moving`, undo toast. "Use default" clears the custom folder and moves the files to the default ({category or portable folder}/{repo}). Shown read-only with "Default" label when no custom folder is set: "C:\PortableApps\ShareX (default)". |
| **Include beta versions** | Checkbox | Saves and re-checks the app. Help text: "Follow pre-releases as well as stable releases." |
| **Pause updates** | Checkbox | Help text: "Molt still checks it, but leaves it out of Update {n}." Undo toast. |
| **Skip** | Not a field here: Skip is an action in the status block when an update is available; while a skip is set a line appears under Pause: "Skipping {v}. [Stop skipping]" | |
| **Repository** | Text "owner/repo" + **Change…** | Change… turns it into an inline editor: text field (accepts URL or owner/repo) with the same live lookup as the Add sheet (`add-sheet.md` §2.3), compact form: "✓ Found {owner}/{repo} · latest {new}" or the error. **Save** / **Cancel**. Saving keeps every other setting and the row position (parity with git-updater's in-place edit), re-checks, and adds an undo toast. Duplicate key → inline error. |

### H7 Advanced (disclosure, collapsed by default)

"Advanced" disclosure button with `aria-expanded`. Its open state is remembered per
session, not per app. Each field shows its default as placeholder text and an inline
help line. Empty means "use the default".

| Field | Control | Placeholder / default | Help text | Validation |
|---|---|---|---|---|
| Release tag prefix | Text | "Any tag" | "Only follow releases whose tag starts with this, for projects that publish several products in one repository (for example `desktop-v`)." | Not just whitespace. On save: re-check. If the check finds no release with the prefix → `no-releases` with that reason. |
| Installer type (installer apps only) | Dropdown: "Detect from the file (recommended)", then per OS: Windows: MSI, NSIS, Inno Setup; macOS: pkg; Linux: deb, rpm | Detect | "Molt reads the installer's bytes to tell what kind it is. Set this only if detection fails." | — |
| Installer arguments (installer apps only, enabled when a type is set) | Multi-line text, one argument per line | "Default silent arguments for {kind}" with the actual defaults listed underneath in muted text | "Replaces the silent-install arguments. One argument per line; no quoting needed." | No line may be only whitespace (trimmed and removed silently). |
| Installed name to look for | Text | "{repo}" | "The name Molt looks for in the list of installed apps, if it differs from the repository name." | — |
| Process name | Text | "{repo}" | "The program name Molt checks to see whether the app is running." | — |

Changing Installer type or arguments saves silently (no re-check needed). Changing the
installed name re-reads that app's inventory entry (Current may change). All five are
install fields and lock with the rest.

### H8 History

The last 5 Activity entries for this app (time, one-line summary, role icon). Each entry
expands in place to show its detail (same as Activity). **Show all in Activity** opens
the Activity view filtered to this app. Empty: "Nothing yet."

### H9 Stop tracking

Danger-role text button "Stop tracking {name}". Immediately removes the app and shows
the undo toast "Stopped tracking {name}. Its files are still installed. — Undo". Disabled
in the states listed in `row-states.md` §4.1 item 15, with the reason shown as helper
text under it.

### Locked fields

While install fields are locked (`row-states.md` §5), those controls render read-only
with a lock glyph, and a single line appears at the top of H6: "(lock icon) Some settings are
locked while {name} is updating. You can change them when it finishes." Beta, Pause and
Skip stay editable.

---

## 2. Multi-selection (2+ rows)

```
┌─────────────────────────────────────┐
│ 3 apps selected                   ✕ │
├─────────────────────────────────────┤
│ ShareX · rusty-psn · SWMM           │
│ 2 updates · 1 running               │
│ [Update 2]  [Check 3]               │
│ [Pause updates]  [Move to ▾]        │
├─────────────────────────────────────┤
│ Stop tracking 3 apps                │
└─────────────────────────────────────┘
```

- Names listed (first 8, then "and {n} more").
- A summary line counting states by family: "{u} updates · {f} failed · {w} working ·
  {c} up to date" (zero parts omitted).
- Buttons mirror the multi-selection context menu (`row-states.md` §4.2), same labels,
  counts and enable rules. "Move to ▾" is a menu button listing categories and "No
  category".
- "Stop tracking {n} apps": one undo toast for the whole set ("Stopped tracking 3 apps.
  Their files are still installed. — Undo").

## 3. Nothing selected

```
┌─────────────────────────────────────┐
│ Library                           ✕ │
│ 23 apps · 4 updates · 1 failed      │
│ Last checked 2 min ago              │
│ [Check all]                         │
│                                     │
│ Select an app to see its details,   │
│ release notes and settings.         │
└─────────────────────────────────────┘
```

Counts are within the current scope; the heading is the scope name ("Library" for All
apps, else the category name, plus its folder for categories).

---

## 4. Download chooser

A **sheet** over the main window (not inside the pane: file names need the width).
Opened from the details pane (**Change…**), the row's **Choose…** button, or the context
menu (**Choose download…**). Port of git-updater's chooser modal
(`openAssetChooser`, `renderChoices`, `checkPattern`, `saveAssetChoice` in
`ui/index.html` @ `e91c02d`). Width 680 (or window width − 48), height up to window
height − 96.

```
┌─────────────────────────────────────────────────────────────────────┐
│ Choose the download                                               ✕ │
│ ShareX/ShareX · v17.0.0 · Portable on Windows x64                   │
│ ┌─────────────────────────────────────────────────────────────────┐ │
│ │ ⚠ Nothing in this release is clearly a Windows x64 portable     │ │  note (conditional)
│ │   build, so Molt won't guess. If one of these is right, pick it.│ │
│ └─────────────────────────────────────────────────────────────────┘ │
│ ┌─────────────────────────────────────────────────────────────────┐ │
│ │ (•) ShareX-17.0.0-portable.zip  [Automatic pick]       12.4 MB  │ │  list (radio group)
│ │ ( ) ShareX-17.0.0-portable-arm64.zip                   12.1 MB  │ │
│ │ ( ) ShareX-17.0.0-debug.zip                             3.0 MB  │ │
│ │     ⚠ Nothing in the name says it's a Windows x64 portable      │ │
│ │       build. Choose it only if you know it is.                  │ │
│ │ ( ) ShareX-17.0.0-src.tar.gz                            8.8 MB  │ │
│ │     ✕ Looks like a build for another platform, source code or   │ │
│ │       debug files, not Windows x64.                             │ │
│ │ ( ) ShareX-17.0.0-setup.exe   (disabled)               11.9 MB  │ │
│ │     An installer build. To use it, change this app's type to    │ │
│ │     Installer.                                                  │ │
│ └─────────────────────────────────────────────────────────────────┘ │
│ Remember as [ ShareX-*-portable.zip                             ]   │  pattern field
│ ✓ Matches ShareX-17.0.0-portable.zip.                               │  live validation
│ The version number is replaced with * so future releases pick the  │
│ same kind of file. * matches anything; wrap a regular expression in │
│ /…/.                                                                │
│                                                                     │
│ [Go back to automatic]                       [Cancel]  [Save]       │
└─────────────────────────────────────────────────────────────────────┘
```

### 4.1 Loading and errors

- Opening fires `AssetChoices(key)`. While it runs, the sheet shows its title, the
  subtitle with what is known, and a skeleton list with "Loading the files in
  {owner}/{repo}'s latest release…". Cancel works.
- Errors (network, rate limit, repo missing, no releases) replace the list with the
  error text from `copy.md` and **Retry** / **Close**.
- Rate limited: "GitHub's rate limit is used up. Try again after {time}." **Close** only.
- Opening is allowed while other apps run jobs; it is refused only when this app's
  install fields are locked (the trigger is disabled, so the sheet never opens locked).

### 4.2 Subtitle

"{owner}/{repo} · {tag} · {Portable|Installer} on {platform label}" — platform label from
the engine (`label`, e.g. "Windows x64", "macOS arm64", "Linux x64").

### 4.3 Note (at most one, in this priority)

| Condition | Text | Role |
|---|---|---|
| A saved pattern exists and matches nothing (`pattern && !current`) | "Your saved choice (`{pattern}`) matches nothing in this release. The project may have renamed its files. Pick again." | warning |
| No saved pattern and nothing picks automatically (`!pattern && !auto`) | "Nothing in this release is clearly a {label} {type} build, so Molt won't guess. If one of these is right, pick it." | warning |
| No saved pattern and the automatic pick was close (`!pattern && close`) | "Several files look equally right for this computer, so the automatic pick is close to a guess. Check it's the one you want." | info |

### 4.4 List

- One radio option per file, in the engine's order: status `ok` (best score first),
  then `unknown`, `rejected`, `other-type`; ties by name (`core.assetChoices` rank).
- Each option: radio, file name (wraps anywhere), tags, size (right-aligned; "KB" under
  1 MB, one decimal for MB).
- Tags: **Automatic pick** (info role) on the `auto` file; **Your choice** (success role)
  on the file the saved pattern matches (`current`).
- Status line under the name:

| Status | Line | Role | Selectable |
|---|---|---|---|
| `ok` | *(none)* | — | yes |
| `unknown` | "Nothing in the name says it's a {label} {type} build. Choose it only if you know it is." | warning | yes |
| `rejected` | "Looks like a build for another platform, source code or debug files, not {label}." | danger | yes |
| `other-type` | "{A portable / An installer} build. To use it, change this app's type to {OtherType}." | muted | **no** (disabled radio) |

- Empty release: "This release has no downloadable files." and Save disabled.
- Initial selection: `current`, else `auto`, else the first option that is not
  `other-type`, else none.
- Selecting an option sets the pattern field to that option's `pattern`
  (`core.assetPatternFor`) and re-validates.
- Keyboard: standard radio group (arrows move and select; disabled options are skipped).

### 4.5 Pattern field ("Remember as")

- Initial value: the selected option's pattern; but when a saved pattern exists and
  matches (`current && pattern`), the saved pattern as it was (keeps hand edits).
- Monospace, no spellcheck. Validation runs on every input (`MatchAsset(pattern,
  names)`, pure; results from older inputs are ignored by sequence number).

| Result | Message under the field | Role | Save |
|---|---|---|---|
| Empty | "Pick a file above, or type a pattern." | danger | disabled |
| Invalid pattern | "Not a valid pattern: {error}" | danger | disabled |
| No match | "Matches no file in this release." | danger | disabled |
| Several matches | "Matches {n} files ({names}). Make it more specific." | danger | disabled |
| One match, `other-type` | "Matches {file}, which is {a portable / an installer} build. Change the app's type to use it." | danger | disabled |
| One match | "Matches {file}." — and if that file is not the selected option, the selection **moves** to it, so what is saved and what is shown never disagree | success | enabled |

- Help text under the message (always): "The version number is replaced with `*` so
  future releases pick the same kind of file. `*` matches anything; wrap a regular
  expression in `/…/`."
- `Enter` in the field = Save (when enabled).

### 4.6 Buttons

| Button | Shown | Effect |
|---|---|---|
| Go back to automatic | only when a pattern is saved | Removes the pattern. Sheet closes. Toast "{name} picks its download automatically again. — Undo". App re-checked. |
| Cancel | always | Closes, nothing saved. `Esc` too. |
| Save (primary) | always | Saves the pattern. Sheet closes. Toast "{name} will download {pattern} from now on. — Undo". App re-checked; a `choose-download` row goes to `checking`. |

Focus: opens on the selected radio option (or the first enabled one); returns to the
control that opened it.

---

## 5. Pane states summary

| Situation | Pane shows |
|---|---|
| App removed while shown (Stop tracking, or config reload) | Nothing-selected mode. |
| App's key changes (type or repo change) | Stays on the same app under its new key. |
| Data not loaded yet (`loading`) | Header + status block with "Loading…"; other sections show skeletons; Settings already editable. |
| Very long values (paths, patterns, tags) | Wrap (paths wrap at separators); never truncate in the pane except the folder line (start-ellipsized with full text on hover and selectable). |
