# Molt Updater

**Keep your apps up to date straight from their GitHub releases. Windows, macOS and Linux.**

Molt Updater ("Molt") tracks apps that ship on GitHub, portable or installed, shows the
version you have next to the latest release, and updates them safely: verified downloads,
transactional portable updates that roll back on failure, and no background service.

> **Status: early development.** Nothing is usable yet. The design and build plan is in
> [docs/PLAN.md](docs/PLAN.md).

## Coming from git-updater?

Molt is a new, native Rust successor to git-updater. When it is ready it will offer to
import your app list, categories and folders on first run. Your installed apps stay
where they are.

## Building

```bash
cargo build --workspace
cargo test --workspace
```

The toolchain version is pinned in `rust-toolchain.toml`.

## Layout

| Path | What |
|---|---|
| `crates/molt-core` | Pure domain logic, no IO |
| `crates/molt-store` | Molt's config, state and logs |
| `crates/molt-import` | Read-only import from git-updater |
| `crates/molt-github` | GitHub release client |
| `crates/molt-platform` | OS-specific inventory and process control |
| `crates/molt-install` | Extraction, installers, transactional swap |
| `crates/molt-engine` | Scheduler, jobs, caches, events |
| `crates/molt-catalog` | Known-apps catalog |
| `apps/molt-updater` | The desktop app |
| `apps/molt-cli` | The `molt` command-line tool |
| `tools/fixture-export` | Exports golden test fixtures from git-updater's reference engine |
| `fixtures` | Those fixtures |

## Licence

MIT. Molt's behaviour is informed by [git-updater](https://github.com/PlayingKarrde/git-updater),
whose measured findings on macOS, EDR and installer handling it builds on.
