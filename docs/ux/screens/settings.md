# Settings

Replaces git-updater's collapsible Settings panel at the bottom of the page (U6), where
global preferences, categories and the token were mixed, each with its own Save button.

- Opens from ⚙ in the toolbar, `Ctrl+,` (`Cmd+,`), the macOS app menu, the quota in the
  status bar (→ GitHub access), banners and row actions (→ the relevant section).
- **A view inside the main window**, not a separate window and not modal: it replaces the
  sidebar, table and details pane; the toolbar is replaced by a header with **← Back to
  apps**; the banner area and the status bar stay. Jobs keep running and the status bar
  stays live. See `open-questions.md` Q8.
- `Esc` (when focus is not in a text field) or **← Back to apps** returns to the apps
  view with its previous scope, filter, selection and scroll position.
- **Everything saves as you change it.** No Save buttons except where a value must be
  verified first (the token). Text fields save on `Enter` or blur after validation.

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ [← Back to apps]   Settings                                                  │
├────────────────────┬─────────────────────────────────────────────────────────┤
│ General            │ GitHub access                                           │
│ Folders & categories│                                                        │
│ GitHub access    ● │ Token  [••••••••••••••• saved          ] [Replace] [Remove]│
│ Updates            │ ✓ Token saved. 4,812 of 5,000 requests left this hour.  │
│ Import             │                                                         │
│ Advanced           │ Without a token GitHub allows 60 requests an hour per   │
│                    │ network; with one, 5,000. A fine-grained token with     │
│                    │ Public repositories (read-only) access and no other     │
│                    │ permissions is enough. Create one on GitHub ↗           │
│                    │                                                         │
├────────────────────┴─────────────────────────────────────────────────────────┤
│ (status bar)                                                                 │
└──────────────────────────────────────────────────────────────────────────────┘
```

Left: section list (a list of six items; arrow keys move, selection follows focus). Right:
the selected section, scrollable. The last-viewed section is remembered for the session.
A section can be opened directly (`OpenSettings(section, focus?)`), e.g. **Fix token…**
opens GitHub access with the token field focused.

---

## 1. General

| Control | Spec |
|---|---|
| **Check for updates when Molt opens** (checkbox) | Parity `checkOnOpen`. Off by default. Help: "Off by default, so Molt stays on-demand. On, opening Molt checks every app. It never updates or installs anything by itself." |
| **About** (group) | "Molt Updater {version}" · "{os} {arch}" · links: "Molt Updater on GitHub ↗", "Licence", "Open-source licences" (opens a sheet listing third-party licences). Button **Copy version info** (copies version, OS, arch for bug reports). |

## 2. Folders & categories

```
Portable apps folder
[ C:\PortableApps                              ] [Change…] [Open]
Portable apps go in <folder>\<app> unless their category has its own folder.

Categories
  ⠿ Apps       C:\PortableApps\Apps     4 apps   [Change folder…] [⋯]
  ⠿ Games      D:\Games                 3 apps   [Change folder…] [⋯]
  ⠿ Artcraft   C:\Art                  16 apps   [Change folder…] [⋯]
[+ New category]
Each category has its own folder: its portable apps go in <category folder>\<app>.
Moving an app to another category, or changing a category's folder, moves the app's
files too.
```

| Control | Spec |
|---|---|
| Portable apps folder | Read-only path + **Change…** (folder picker) + **Open**. Unset: "Not set" in warning role + **Choose folder…**, and help "Choose a folder before adding portable apps without a category." Changing it when installed portable apps use the default folder opens dialog D6 (`dialogs-and-toasts.md`): **Move {n} apps** or **Leave them** (git-updater's behaviour: nothing moves). With no affected apps the change is silent apart from the toast "Portable apps folder set to {path}." See `open-questions.md` Q9. |
| Category list | Same items and menu as the sidebar (`main-window.md` §4): name (inline rename on double-click or `F2`), folder, app count, **Change folder…**, ⋯ menu (Rename, Open folder, Move up, Move down, Remove). Drag handle ⠿ to reorder; `Alt+↑/↓` on a focused item. |
| + New category | Opens the New category dialog (`dialogs-and-toasts.md` §D5). |

Changing a category folder from here behaves exactly as from the sidebar (moves files,
undo toast, refused while one of its apps is locked).

## 3. GitHub access

| State | Field | Status line | Buttons |
|---|---|---|---|
| No token, no env var | Password field, placeholder "github_pat_… or ghp_…" | "No token. GitHub allows 60 requests an hour per network." + quota if known: "{r} of 60 left this hour." | **Save** (disabled until text) |
| Checking a new token | Field disabled | Spinner + "Checking the token with GitHub…" | — |
| Token rejected on save | Field keeps the text, error state | danger: "Token not saved: {reason}." (e.g. "GitHub says this token is invalid or expired.") | **Save** |
| Token saved | Field shows a masked placeholder "Saved — paste a new token to replace it" | success: "Token saved. {r} of {limit} requests left this hour. Resets at {time}." | **Save** (enabled when text is pasted), **Remove** |
| Token saved but unreadable (keyring locked or key changed) | as no token | warning: "The saved token couldn't be read on this computer and isn't being used. Paste it again." | **Save**, **Remove** |
| Token rejected during use (`bad-token`) | as saved | danger: "GitHub rejected this token (expired or revoked?). Paste a new one or remove it." | **Save**, **Remove** |
| Env var in use (no saved token; parity: a saved token takes precedence over `GITHUB_TOKEN`) | Field enabled, placeholder as "No token" | "Using the GITHUB_TOKEN environment variable. {r} of {limit} left." | **Save** |
| No secure store (Linux without Secret Service) | Field disabled | warning: "This computer has no secure credential store to keep a token in. Set the GITHUB_TOKEN environment variable instead." | — |

- The token is never displayed, logged or copied; the field is write-only. Paste is
  allowed (WCAG 3.3.8). `Enter` in the field = Save.
- **Remove** asks for confirmation (`dialogs-and-toasts.md` §D4), because a removed token
  can't be recovered from Molt.
- Help text (always): "Optional. Without a token GitHub allows 60 requests an hour per
  network; with one, 5,000. A fine-grained token with **Public repositories (read-only)**
  access and no other permissions is enough. Molt keeps it in {Windows Credential
  Manager / your macOS Keychain / your system keyring}, never in its config file."
  + link "Create a token on GitHub ↗" (opens `https://github.com/settings/personal-access-tokens/new`).
- Quota is refreshed when this section opens (the `/rate_limit` call doesn't use quota).

## 4. Updates

Molt's own updates (git-updater's "git-updater updates").

| Control | Spec |
|---|---|
| Status | "Molt Updater {version}" and one of: "Up to date · checked {age}", "Version {v} is available" + **Update** (or **Download** when this build can't replace itself, which opens the release page), "Downloading {v}… {pct}%", "Restarting into {v}…", "Couldn't check: {reason}", "Not checked yet". |
| **Check for Molt updates** button | Runs the self-check now (Check all also runs it). |
| **Update Molt to beta (pre-release) versions** (checkbox) | Parity `selfUpdatePrerelease`. Off by default. Help: "Off by default: Molt updates itself only to stable releases. This is separate from each app's beta setting." |

The status here and the self-update banner are two views of the same state.

## 5. Import

| Control | Spec |
|---|---|
| Text | "Bring your apps, categories and folders across from git-updater. Molt only reads git-updater's files; it never changes or moves them." |
| Found config | "Found git-updater's settings at {path}." (or "Didn't find git-updater's settings in the usual places.") |
| **Import from git-updater…** | Opens the import wizard (`first-run-and-import.md` §3) at its preview step, using the found config. |
| **Choose a file…** | File picker for a `config.json`, then the wizard. |
| Last import | "Last imported {date}: {n} apps, {c} categories." when one happened. |

## 6. Advanced

| Control | Spec |
|---|---|
| **Files** group | Read-only rows, each with **Open** (reveals in the file manager) and **Copy path**: "Config file", "Config folder" (backups live here; the last 10 are kept), "Data folder" (downloads and staging), "Log folder". When an override is active, the row says "(set by MOLT_CONFIG)" / "(MOLT_CONFIG_DIR)" / "(MOLT_DATA_DIR)". |
| **Open config file** button | Opens `config.json` in the system editor. Help: "For hand edits. Molt notices changes when you save the file. If the file has a mistake, Molt keeps using the last good version and tells you what's wrong." (See `dialogs-and-toasts.md` §B config error.) |
| **Open log folder** | Opens the folder with Molt's log files (the technical log; Activity is the readable history). |
| **Command line** | Text: "Molt also has a command-line tool, `molt`, for checking and updating from scripts. It and this window never update at the same time." |
