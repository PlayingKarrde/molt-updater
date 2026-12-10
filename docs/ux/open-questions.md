# Open questions for sign-off

> **Signed off 2026-12-10: every recommendation below is accepted as written.** The spec
> stands as is. Related O1 decision, also accepted: app keys (`owner/repo#type`) compare
> case-insensitively, as GitHub does.

Each question is a decision the spec has already made (so builders aren't blocked),
marked with my recommendation. Sign-off means "accept the recommendation" unless you
say otherwise. Where you pick the alternative, the files to change are listed.

| # | Question | Recommendation (what the spec does) | Alternative | Files affected |
|---|---|---|---|---|
| Q1 | Where do the status filters (PLAN's *smart views*: Updates, Failed, Not installed, Skipped) live? PLAN put them in **both** the sidebar and the toolbar. | **Toolbar chips only.** The sidebar holds scope (All apps, categories, No category); chips filter status within that scope, so "Updates in Games" works and nothing is duplicated. | Sidebar only (Mail-style smart mailboxes), losing the category × status combination. | main-window §1, §2, §4; copy §1 |
| Q2 | What do **Check / Update N / Install N** act on? | **The visible set** (scope + chip + search), or the selection when 2+ rows are selected. Labels say so: "Check all" only when nothing is filtered, otherwise "Check 5"; "Update 2 selected". | Always the whole library, ignoring filters. | main-window §1; interactions §6; copy §1 |
| Q3 | Are **paused** apps still checked? | **Yes.** They're checked and show "Update paused", but are left out of Update N, Install N and the Updates count. | Skip them on Check all too (saves quota; but then you never see what's waiting). | row-states §2.3; details-pane H6 |
| Q4 | When does a **skipped** version stop being skipped? | **Automatically, when a newer release appears**; the app returns to "Update available" for the newer one. "Stop skipping" clears it by hand. | Keep the skip until cleared (then a newer release would also be hidden, which defeats "skip this version"). | row-states §7.2 |
| Q5 | Should Molt fetch the **GitHub quota at launch** so the status bar always shows it (U14)? The `/rate_limit` call is free (doesn't use quota), but it is a network call at startup, which git-updater avoided. | **Yes**, one free `/rate_limit` request at launch. | Show "GitHub: not checked yet" until the first check or until Settings › GitHub opens. | main-window §7; settings §3 |
| Q6 | What happens when you **quit while updates run**? | **Dialog D3**: downloads and queued jobs are cancelled; installs already running finish, then Molt quits. Quitting with only checks running needs no dialog. | Quit immediately and cancel everything (risky mid-install), or always wait. | dialogs-and-toasts D3 |
| Q7 | **Release notes**: only the latest release, or every release since the installed one? | **Latest by default**, plus "You're 3 releases behind. Show all notes", which loads the in-between notes on demand (one API call). | Latest only. | details-pane H4 |
| Q8 | **Settings**: a view inside the main window, a separate window, or a modal sheet? | **A view inside the main window** (status bar stays live, jobs keep running, one window to manage, toolkit-neutral). | Separate window (the macOS norm for Preferences). | settings intro; main-window §8 |
| Q9 | Changing the **portable apps folder** when installed apps use it. git-updater moves nothing, so those apps silently show "Not installed" and the next update installs a second copy. | **Ask (D6): Move {n} apps / Leave them / Cancel.** | Keep git-updater's behaviour (move nothing, toast only). | dialogs-and-toasts D6; settings §2 |
| Q10 | Keep the **confirmation before gracefully closing** an app for Close & retry? (git-updater asks twice: close, then force-close.) | **Keep both.** On macOS and Linux the graceful close is a SIGTERM, which many apps obey without asking to save. | Drop the first confirmation; keep only force-close. | dialogs-and-toasts D1 |
| Q11 | **Reinstall** without confirmation? git-updater asked "Reinstall even if it's up to date?". | **No confirmation.** It's an explicit menu item, nothing is lost (transactional swap keeps user files), and the download can be cancelled. | Keep a confirmation. | row-states §4.1 item 7; dialogs-and-toasts |
| Q12 | **Group headers** by category in All apps (as git-updater does)? | **Yes**, collapsible, with sort applying within each group. | Flat list; categories only via the sidebar. | main-window §5.2 |
| Q13 | **Undo depth.** | **Single level**: the most recent undoable action, via the toast or `Ctrl+Z`, until the next undoable action. | A multi-step undo stack (more engine work; undoing old file moves gets fragile). | dialogs-and-toasts T2 |
| Q14 | On a **broken config.json** at launch, offer **Restore last backup**? This is a small engine addition (git-updater had none; it just showed the error). | **Yes.** The broken file is kept beside it, so nothing is lost. | Only Open file / Open folder / Try again. | dialogs-and-toasts D8 |
| Q15 | **Taskbar/dock progress and OS notifications** when a batch finishes in the background? | **Not in v1** (Molt is on-demand and the toolkits differ in support). Revisit after the O2 spike. | Add taskbar progress (Windows) and a dock badge (macOS). | — |
| Q16 | After **import / first run**, check automatically? | **No: offer it** with the banner "Check all 23 apps for updates now?", even when check-on-open was imported as on, so you see the imported list first. | Auto-check when check-on-open is on. | first-run-and-import §2 step 4 |
| Q17 | **Default type** in the Add sheet when both builds exist. | **Installer if the app is already installed by its installer, else Portable** (git-updater's default). | Always Portable. | add-sheet §2.3 |
| Q18 | Remove a **category that still has apps**? | **Not allowed** (parity): "Move its 5 apps to another category first." | Allow it and move the apps to No category (moves their files into the portable apps folder). | main-window §4 |
