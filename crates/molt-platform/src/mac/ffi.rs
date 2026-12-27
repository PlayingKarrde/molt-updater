//! The one system call with no safe wrapper here: when a process started.
#![allow(unsafe_code)]

use std::mem::{MaybeUninit, size_of};

/// When `pid` started, in microseconds since 1970 (`proc_pidinfo`, `PROC_PIDTBSDINFO`).
/// `None` when the process is gone, or belongs to another user: the kernel tells only about
/// our own, which are also the only ones Molt could signal.
pub(super) fn process_start_time(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    let size = i32::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    // SAFETY: the buffer is a `proc_bsdinfo` of exactly the size passed, and the kernel
    // writes at most that many bytes. The struct is plain integers, so zeroed is valid.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: initialised above (zeroed, then filled in full by the kernel).
    let info = unsafe { info.assume_init() };
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}
