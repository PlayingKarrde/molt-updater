//! The Win32 calls: process snapshot, `WM_CLOSE`, `TerminateProcess`, `ShellExecuteExW`.
//!
//! This is the only module in the workspace allowed `unsafe`. The `windows` crate has no safe
//! wrappers for these functions (they take raw handles and pointers), so each is wrapped once
//! here in a safe function whose arguments cannot break the contract, and the rest of the
//! crate never sees a handle or a raw pointer. Every `unsafe` block says why it is sound.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, HANDLE, HWND, LPARAM, WIN32_ERROR,
    WPARAM,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    TerminateProcess,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, SW_SHOWNORMAL, WM_CLOSE,
};
use windows::core::{BOOL, Owned, PCWSTR};

/// One row of the process snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProcessEntry {
    pub pid: u32,
    pub parent: u32,
    /// The image name (`notepad.exe`).
    pub name: String,
}

/// Every running process, from a Toolhelp snapshot.
pub(super) fn snapshot() -> Result<Vec<ProcessEntry>, String> {
    // SAFETY: `CreateToolhelp32Snapshot` takes two integers and returns a new handle or an
    // error; there is no pointer argument to get wrong.
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| format!("process snapshot: {e}"))?;
    // SAFETY: the handle was just returned to us, nothing else owns it, and closing it with
    // `CloseHandle` (what `Owned<HANDLE>` does on drop) is the documented way to free it.
    let snapshot = unsafe { Owned::new(handle) };

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut out = Vec::new();
    // SAFETY: `*snapshot` is a live snapshot handle, and `entry` is a valid, exclusively
    // borrowed PROCESSENTRY32W whose `dwSize` is set as the API requires.
    unsafe { Process32FirstW(*snapshot, &mut entry) }
        .map_err(|e| format!("process snapshot: {e}"))?;
    loop {
        let name_len = entry
            .szExeFile
            .iter()
            .position(|&u| u == 0)
            .unwrap_or(entry.szExeFile.len());
        out.push(ProcessEntry {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            name: String::from_utf16_lossy(&entry.szExeFile[..name_len]),
        });
        // SAFETY: as for `Process32FirstW` above. It fails with ERROR_NO_MORE_FILES at the
        // end of the list, which is the loop's exit.
        if unsafe { Process32NextW(*snapshot, &mut entry) }.is_err() {
            break;
        }
    }
    Ok(out)
}

struct CloseRequest {
    pid: u32,
    posted: usize,
}

unsafe extern "system" fn post_close_if_owned(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `CloseRequest` that `post_close` keeps alive and
    // exclusively borrowed for the whole `EnumWindows` call, which runs this callback on the
    // calling thread only.
    let request = unsafe { &mut *(lparam.0 as *mut CloseRequest) };
    let mut owner = 0u32;
    // SAFETY: `hwnd` is a window handle `EnumWindows` just gave us (a stale one only makes
    // the call return 0), and `owner` is a valid place to write to.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
    if owner == request.pid {
        // SAFETY: posting a message with no pointer payload to a window handle is sound for
        // any handle value; a dead or inaccessible window just makes it fail.
        if unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok() {
            request.posted += 1;
        }
    }
    BOOL(1) // keep enumerating
}

/// Post `WM_CLOSE` to every top-level window the process owns, visible or not (a tray app's
/// main window is hidden), and return how many accepted it. This is what `taskkill /PID`
/// without `/F` asks for: a request the app may answer with "save changes?", or ignore.
pub(super) fn post_close(pid: u32) -> usize {
    let mut request = CloseRequest { pid, posted: 0 };
    // SAFETY: the callback matches `WNDENUMPROC`, and `request` outlives the call; `lparam`
    // carries its address and the callback is the only place that reads it back.
    let _ = unsafe {
        EnumWindows(
            Some(post_close_if_owned),
            LPARAM(&mut request as *mut CloseRequest as isize),
        )
    };
    request.posted
}

/// Why a process could not be terminated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TerminateError {
    /// Protected, or running at a higher integrity level than this process.
    Denied,
    Other(String),
}

fn is_win32(err: &windows::core::Error, code: WIN32_ERROR) -> bool {
    err.code() == code.to_hresult()
}

/// Open a process for the two things a tree kill needs. `Ok(None)`: no such process (it is
/// already gone, which is what the caller wanted).
fn open(pid: u32) -> Result<Option<Owned<HANDLE>>, TerminateError> {
    // SAFETY: integers in, a new handle or an error out.
    match unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    } {
        // SAFETY: a handle we were just given and own; `Owned` closes it.
        Ok(handle) => Ok(Some(unsafe { Owned::new(handle) })),
        Err(e) if is_win32(&e, ERROR_INVALID_PARAMETER) => Ok(None),
        Err(e) if is_win32(&e, ERROR_ACCESS_DENIED) => Err(TerminateError::Denied),
        Err(e) => Err(TerminateError::Other(e.to_string())),
    }
}

/// `TerminateProcess` with exit code 1. `Ok(false)` when nothing was terminated: there was
/// no such process, or (when `started` is given) the process under this pid did not start at
/// that time, so the pid was reused and the process asked about is already gone (D8-F22).
///
/// One handle does both jobs: the start time is read through the handle that is then
/// terminated, so the pid can't be reused between the check and the kill (a handle names
/// one process, whatever happens to its pid number).
pub(super) fn terminate(pid: u32, started: Option<u64>) -> Result<bool, TerminateError> {
    let Some(handle) = open(pid)? else {
        return Ok(false);
    };
    if let Some(expected) = started {
        match handle_creation_time(&handle) {
            Some(actual) if actual == expected => {}
            Some(_) => return Ok(false),
            // Can't tell who this is, so don't end it.
            None => {
                return Err(TerminateError::Other(
                    "couldn't read the process's start time".to_owned(),
                ));
            }
        }
    }
    // SAFETY: `*handle` is an open process handle with PROCESS_TERMINATE access.
    match unsafe { TerminateProcess(*handle, 1) } {
        Ok(()) => Ok(true),
        Err(e) if is_win32(&e, ERROR_ACCESS_DENIED) => Err(TerminateError::Denied),
        Err(e) => Err(TerminateError::Other(e.to_string())),
    }
}

/// When the process behind `handle` started, as a Windows FILETIME.
fn handle_creation_time(handle: &Owned<HANDLE>) -> Option<u64> {
    let mut created = FILETIME::default();
    let (mut exited, mut kernel, mut user) = (created, created, created);
    // SAFETY: `**handle` is an open process handle with query access, and the four pointers
    // are to distinct, valid FILETIMEs on this stack frame.
    unsafe { GetProcessTimes(**handle, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

/// When the process started, as a Windows FILETIME, or `None` when it can't be read (gone,
/// or not ours to ask). Listed with each process and compared again at signal time, to tell
/// the process that was listed from a stranger that inherited its pid, and used by a tree
/// kill to tell a child from one that inherited a reused parent pid.
pub(super) fn creation_time(pid: u32) -> Option<u64> {
    let handle = open(pid).ok().flatten()?;
    handle_creation_time(&handle)
}

/// A COM apartment for the current thread, left again on drop. `ShellExecuteEx` may load
/// shell extensions that need one, and the threads this runs on belong to a pool.
struct ComApartment(bool);

impl ComApartment {
    fn enter() -> Self {
        // SAFETY: no pointer arguments. S_OK and S_FALSE both mean "initialised, balance it
        // with CoUninitialize"; RPC_E_CHANGED_MODE (an error) means the thread already has
        // another apartment, which is fine to use and must not be un-initialised by us.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self(hr.is_ok())
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` in `enter`, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// `ShellExecuteExW(verb, file)`, with `directory` as the working directory. Returns once the
/// shell has handed the request on, not when the program ends. `verb` is `open` (the file's
/// default action, which for an executable honours its manifest's UAC request) or `runas`
/// (always ask for elevation).
pub(super) fn shell_execute(
    verb: &str,
    file: &OsStr,
    directory: Option<&Path>,
) -> Result<(), String> {
    let _com = ComApartment::enter();
    let verb = wide(OsStr::new(verb));
    let file = wide(file);
    let directory = directory.map(|d| wide(d.as_os_str()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // No error dialogs of our own (the caller reports), and finish on this thread.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: `info` is a fully initialised SHELLEXECUTEINFOW with `cbSize` set, and every
    // string pointer in it points at a NUL-terminated buffer (`verb`, `file`, `directory`)
    // that lives until after the call returns. `hwnd` is null, so no window is borrowed.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, IsWindow, MSG, PM_REMOVE, PeekMessageW, WINDOW_EX_STYLE,
        WINDOW_STYLE,
    };
    use windows::core::w;

    use super::*;

    /// A hidden window owned by this test process, on its own thread with a message pump.
    /// Returns when the window has gone (it answered `WM_CLOSE`) or the time ran out.
    fn run_window(ready: mpsc::Sender<()>, gone: mpsc::Sender<bool>) {
        // SAFETY: a window of the system's own STATIC class with no parent, menu or creation
        // parameter; the module handle is this process's.
        let hwnd = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("module handle");
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("molt-platform close test"),
                WINDOW_STYLE(0),
                0,
                0,
                10,
                10,
                None,
                None,
                Some(module.into()),
                None,
            )
            .expect("create window")
        };
        ready.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut msg = MSG::default();
        while Instant::now() < deadline {
            // SAFETY: `msg` is a valid MSG; pumping our own thread's queue so WM_CLOSE
            // reaches the window procedure, which destroys the window.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            // SAFETY: `IsWindow` accepts any handle value.
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                gone.send(true).unwrap();
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        gone.send(false).unwrap();
    }

    #[test]
    fn post_close_reaches_a_window_this_process_owns_and_it_goes_away() {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (gone_tx, gone_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || run_window(ready_tx, gone_tx));
        ready_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("window created");

        let posted = post_close(std::process::id());
        assert!(
            posted >= 1,
            "WM_CLOSE should reach the test window, posted {posted}"
        );
        assert!(
            gone_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            "the window should have answered WM_CLOSE by closing"
        );
        thread.join().unwrap();
    }

    #[test]
    fn post_close_to_a_process_with_no_windows_posts_nothing() {
        // pid 0 owns no window; nothing to post to, no error.
        assert_eq!(post_close(0), 0);
    }

    #[test]
    fn snapshot_sees_this_process_with_its_parent() {
        let me = std::process::id();
        let all = snapshot().unwrap();
        let entry = all
            .iter()
            .find(|e| e.pid == me)
            .expect("own pid in snapshot");
        assert!(
            entry.name.to_ascii_lowercase().ends_with(".exe"),
            "{}",
            entry.name
        );
        assert_ne!(entry.parent, 0);
    }

    #[test]
    fn creation_time_exists_for_us_and_not_for_a_dead_pid() {
        assert!(creation_time(std::process::id()).is_some_and(|t| t > 0));
        assert_eq!(creation_time(u32::MAX - 3), None);
    }

    #[test]
    fn terminating_a_pid_that_does_not_exist_is_ok_false() {
        assert_eq!(terminate(u32::MAX - 3, None), Ok(false));
        assert_eq!(terminate(u32::MAX - 3, Some(1)), Ok(false));
    }
}
