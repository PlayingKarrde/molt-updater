//! The Windows implementation of [`Platform`](crate::Platform) (WP-S9).
//!
//! What git-updater did with `reg`, `tasklist` and `taskkill` is done in-process here:
//!
//! | Job | git-updater | Molt |
//! |---|---|---|
//! | Inventory | `reg query <hive> /s`, three hives | `winreg` over the same three hives, same recursion, feeding the same parser |
//! | Processes | `tasklist /fo csv /nh` | a Toolhelp snapshot (no subprocess to poll; it also carries the parent pids a tree kill needs) |
//! | Close | `taskkill /PID` | `WM_CLOSE` posted to the process's top-level windows |
//! | Force | `taskkill /PID /F /T` | `TerminateProcess` on the process and its descendants |
//! | Launch / open | Electron `shell.openPath` | `ShellExecuteExW`, verb `open` |
//!
//! Only the process, window and shell calls need the Win32 API, and `windows` has no safe
//! wrappers for them, so they sit in one module (`ffi`) that is the crate's only
//! `unsafe` code, each block with its safety argument. Everything that can be decided
//! without the OS (how a registry value reads, which programs may be started, how a spawn
//! error is classified) is a plain function in this module tree that compiles, and is
//! tested, on every host. The `windows` implementation itself exists only on Windows.
//!
//! Rules kept (PLAN §2): no shell and no self-elevation; every subprocess is started from
//! an argv array; a program inside a temp directory is never started.
//!
//! Not here, on purpose: the Windows exit-code table (3010 is success; 1602, 1603, 1618,
//! 1619 and 1620 have their own messages). `Platform::run` returns the raw
//! [`ProcessExit`](crate::ProcessExit) and `molt_install::install_silent` maps it.

// On other hosts the helpers are only reached from tests.
#![cfg_attr(not(windows), allow(dead_code))]

#![allow(warnings)]
use molt_core::host::Arch;

mod exec;
mod registry;

#[cfg(windows)]
mod ffi;
#[cfg(windows)]
mod platform;

pub use exec::{OpenKind, classify_open_target};
#[cfg(windows)]
pub use platform::WindowsPlatform;

/// The architecture this binary was built for, which is git-updater's `process.arch`: asset
/// choice follows the build, so an emulated x64 build on an ARM PC keeps asking for x64.
pub(crate) const fn built_arch() -> Arch {
    if cfg!(target_arch = "aarch64") {
        Arch::Arm64
    } else if cfg!(target_arch = "x86") {
        Arch::X86
    } else {
        Arch::X64
    }
}
