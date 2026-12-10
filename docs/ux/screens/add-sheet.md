# Add sheet

One sheet for every way of adding apps. Replaces git-updater's Add form below the list
(U2) and its separate Scan window (U12).

- Opens from: **+ Add app** (sidebar), `Ctrl+N` (`Cmd+N`), the empty-state button, the
  macOS File menu, **paste-anywhere** and **drop-a-link** (§5).
- A **sheet**: modal over the main window, width 640 (or window width − 48), height up
  to window height − 96, dimmed backdrop. Jobs keep running underneath and the status
  bar stays visible and live above the backdrop dimming.
- Three tabs: **From URL** · **Known apps** · **Scan this PC**. *Scan this PC* exists on
  Windows and macOS only; on Linux the tab is absent (parity: the package manager already
  owns those apps, so adding one would install a second copy).
- The last-used tab is remembered for the session; the first open is From URL.
- `Esc` or **Cancel** closes; if the URL field has text or Known apps has a selection,
  closing is still immediate (nothing is lost that matters, and it's quick to redo).

---

## 1. Frame

```
┌──────────────────────────────────────────────────────────────┐
│ Add apps                                                   ✕ │
│ [ From URL ] [ Known apps ] [ Scan this PC ]                 │
├──────────────────────────────────────────────────────────────┤
│                                                              │
│                 (tab content, sections 2–4)                  │
│                                                              │
├──────────────────────────────────────────────────────────────┤
│                                   [Cancel] [Add] [Add & install]│  footer (per tab)
└──────────────────────────────────────────────────────────────┘
```

Tabs are a tab list (`Ctrl+Tab` / `Ctrl+Shift+Tab` switch; on macOS also `Cmd+Shift+]`/`[`).

---

## 2. From URL

```
GitHub repository
[ github.com/ShareX/ShareX                                    ]
Paste a link to the project's GitHub page or its releases, or type owner/repo.

┌────────────────────────────────────────────────────────────┐
│ ShareX/ShareX · latest 17.0.0 · released 3 days ago         │  preview card
│ Type   (•) Portable   ShareX-17.0.0-portable.zip · 12.4 MB  │
│        ( ) Installer  ShareX-17.0.0-setup.exe · 11.9 MB     │
└────────────────────────────────────────────────────────────┘
Category [ Apps                ▾]
Folder   C:\PortableApps\ShareX (default)          [Change…]
[ ] Include beta (pre-release) versions

                                  [Cancel]  [Add]  [Add & install]
```

### 2.1 Repository field

- Label "GitHub repository". Monospace. Autofocused when the tab opens.
- Accepts (parity with `parseRepo`): any text containing `github.com/{owner}/{repo}`
  (trailing `.git`, `/releases…`, `?…`, `#…` ignored), or exactly `{owner}/{repo}`.
  Leading/trailing whitespace is trimmed.
- Help text under it (always): "Paste a link to the project's GitHub page or its
  releases, or type owner/repo."
- `Enter` = **Add** when Add is enabled.

### 2.2 Lookup

When the text parses, Molt runs `Validate(owner/repo, beta)` after **400 ms** without
typing. A newer input cancels the older lookup (results for stale input are discarded).
Toggling *Include beta* re-runs it immediately.

### 2.3 Preview card states

| State | Card content | Add | Add & install |
|---|---|---|---|
| Empty field | *(no card)* | disabled | disabled |
| Text doesn't parse | No card; field error: "That doesn't look like a GitHub repository. Paste a link like github.com/owner/repo." Shown only after 400 ms idle or on blur, never while the first characters are typed. | disabled | disabled |
| Looking up | Spinner + "Looking up {owner}/{repo}…" | disabled | disabled |
| Found, both types publish a file | Header line; Type radio with both options enabled, each showing its file name and size | enabled | enabled |
| Found, one type only | The other option disabled with "No {type} build for {platform}" in place of the file | enabled | enabled |
| Found, neither type has an automatic pick | Both options enabled showing "No automatic pick"; note in warning role: "Nothing in this release is clearly a {platform} build. You can add it and choose the download yourself." | enabled (row will be `choose-download`) | disabled |
| Found, only pre-releases and beta off | Error role: "{owner}/{repo} has no stable releases yet." + inline button **Include beta versions** (ticks the checkbox and re-runs) | disabled | disabled |
| No releases | "{owner}/{repo} exists but has no releases, so there's nothing to install." | disabled | disabled |
| Repository not found | "Couldn't find {owner}/{repo}. It may have been deleted, renamed or made private. Check the spelling." | disabled | disabled |
| Already tracked as the selected type | Info role: "You already track {owner}/{repo} as {Portable/Installer}." + link **Show it** (closes sheet, selects the row). The other type stays addable: selecting it clears this message (same repo tracked both ways is allowed). | disabled for that type | disabled for that type |
| Network error | "Couldn't reach GitHub: {reason}." + **Try again** | enabled (adds without preview; the first check will tell) | disabled |
| Rate limited | "GitHub's rate limit is used up until {time}, so Molt can't preview this. You can still add it; Molt checks it when the limit resets." | enabled | disabled |
| Bad token | "GitHub rejected your token. Fix it in Settings › GitHub access." + link | enabled | disabled |

Header line: "{owner}/{repo} · latest {version} · released {age}" (+ " · pre-release" in
muted text when the latest is a pre-release).

**Default type**: if only one type publishes a file, that one. If both do: Installer when
the inventory shows the app already installed by an installer ("Installed on this
computer ({cur}) — Installer keeps it in place." shown under the Type row in muted
text); otherwise Portable (parity default).

### 2.4 Category

Dropdown: "No category", categories, separator, "New category…". Default: the category
selected in the sidebar, else "No category". Hidden when no categories exist (then a
muted link "Create a category…" stands in its place).

### 2.5 Folder (portable only; hidden for Installer)

- Shows the resolved install path: "{default path} (default)". The default follows the
  category: `{category folder}/{repo}`, or `{portable apps folder}/{repo}`.
- **Change…** opens a folder picker at the folder that would be used now (or its
  nearest existing parent). After picking, a checkbox "[✓] Put it in a subfolder named
  {repo}" appears (default ticked), and the line shows "Installs to {final path}".
  **Use default** link resets.
- **No folder available** (no category folder, no custom folder, no portable apps
  folder): the line reads in warning role "Choose where portable apps go." with
  **Choose folder…**. Picking a folder here asks inline: "[✓] Use this as the folder for
  all portable apps" (default ticked: sets the portable apps folder; unticked: sets this
  app's own folder). Add stays disabled until there is a folder, with tooltip "Choose a
  folder first."

### 2.6 Buttons

| Button | Effect |
|---|---|
| Cancel | Close. |
| Add | Saves the app (position: end of its category group). Sheet closes; the new row is selected and scrolled into view; the details pane shows it. The row's state comes from the preview (`available-to-install`, `update-available`, `current`, or `choose-download`) without another lookup, marked `stale` = false. Toast "Added {name}." |
| Add & install (primary) | As Add, then queues the install (or update, if already installed: label becomes **Add & update**). |

Focus after close: the new row.

---

## 3. Known apps

The catalog of 120+ apps Molt knows how to update, filtered to this platform (parity:
"Browse all").

```
[⌕ Search known apps                    ]        Show [All ▾]
┌──────────────────────────────────────────────────────────────┐
│ ☐  Name              Repository              Type             │
│ ☐  Bitwarden         bitwarden/clients       (Portable|Installer)
│ ✓  ShareX            ShareX/ShareX           Tracked          │
│ ☐  OBS Studio        obsproject/obs-studio   (Portable|Installer)
│    … virtualized …                                            │
└──────────────────────────────────────────────────────────────┘
Category [ No category ▾]     Folder: C:\PortableApps\<app>
3 selected                              [Cancel] [Add 3 apps]
```

| Element | Spec |
|---|---|
| Search | Filters by name and repository as you type. |
| Show | Dropdown: All · Not tracked yet. Default All. |
| Rows | Sorted by name. Checkbox, name (display name in tooltip), `owner/repo` (muted, monospace), Type segmented control (Portable · Installer; default = the catalog entry's type, else Portable). Tracked entries: no checkbox, "✓ Tracked" in the Type column, muted. If tracked as one type only, the row stays selectable for the other type, with the tracked type disabled in its segmented control. |
| Header checkbox | Selects every visible, not tracked row. |
| Category | Applies to every app added in this batch. |
| Folder line | Read-only: where portable apps in the batch will go ("{folder}\\<app>"). If portable apps are selected and there is no folder: the same "Choose where portable apps go" control as §2.5 and Add is disabled. |
| Count | "{n} selected". |
| Add {n} apps | Adds them in catalog order at the end of their group. Sheet closes. Each new row starts a check right away (they have no preview). Toast "Added {n} apps. Checking them now." Duplicates already tracked are skipped silently (they can't be selected). |

Empty search: "No known apps match "{query}". You can add any GitHub project from the From
URL tab." + link to the tab (prefilled if the query looks like owner/repo).

Each tab has its own selection, cleared when the user switches tabs (parity with the scan
window's mode switch).

---

## 4. Scan this PC (Windows and macOS)

Finds known apps installed on this computer (parity: "Installed on this PC").

| State | Content |
|---|---|
| First open in the session | Starts the scan immediately. Indeterminate bar + "Scanning this PC for apps Molt knows…" (macOS: "Scanning this Mac…"). Takes a few seconds; Cancel and the other tabs stay usable. |
| Results | "Found {n} known apps installed. {m} aren't tracked yet." List like Known apps, plus an **Installed** column with the detected version. Type is fixed to **Installer** for found apps (parity: they were installed by their installer), shown as text, not a control. |
| Nothing found | "Molt didn't find any apps it knows on this computer." + link "Browse known apps" (switches tab). |
| Error | "The scan didn't finish: {reason}." + **Scan again**. |
| Later opens | Show the cached result with "Scanned {age}." and **Scan again**. |

Footer as Known apps: Category, count, **Add {n} apps**. Added apps are installer apps,
so no folder is needed.

---

## 5. Paste anywhere and drop a link

- **Paste**: when focus is in the main window but **not** in a text field (table,
  sidebar, details pane outside its text fields), `Ctrl+V` (`Cmd+V`) reads the
  clipboard text. If it parses as a repository (§2.1), the Add sheet opens on From URL
  with the text filled in and the lookup starts at once. If it doesn't parse, nothing
  opens and a toast says "To add an app, paste a link to its GitHub page." (only for
  text under 2,000 characters; larger pastes are ignored silently).
- If the Add sheet is already open on another tab, paste with focus outside a text
  field switches to From URL and fills it.
- **Drop**: dragging a URL (text/uri-list or plain text) from a browser over the window
  shows a full-window drop overlay "Drop to add this app"; dropping behaves like paste.
  A dropped value that doesn't parse shows the same toast.

---

## 6. Accessibility notes (summary; full rules in `accessibility.md`)

- The sheet is a modal dialog named "Add apps"; focus is trapped inside; `Esc` closes.
- The preview card is a live region (polite): announces "Found {owner}/{repo}, latest
  {version}" or the error, once per lookup result.
- The Type radios announce the file name as their description.
