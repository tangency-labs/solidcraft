//! Ends the app with its launcher (Windows).
//!
//! Windows doesn't end a program's children with it, so ending `solidcraft-cli.exe` from outside
//! (Task Manager, an agent's time limit) left `solidcraft.exe --cli` working on alone (#44795).
//! The app goes into a job object that only the launcher holds: however the launcher ends, Windows
//! closes its handles, and with the job's last handle it ends what is in the job.
//!
//! What the app starts itself, such as a slicer, stays outside the job (`SILENT_BREAKAWAY_OK`) and
//! outlives the CLI, as it does with the real one.
//!
//! Job objects have no safe API, hence the `unsafe_code` allowance on this module (this package
//! denies it; see Cargo.toml).
#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::process::Child;

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};

/// A job holding `child`, which ends when the job is dropped or this program ends. `None` when
/// Windows refuses one: the CLI then works as before, only without this.
pub fn holding(child: &Child) -> Option<OwnedHandle> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    let size = u32::try_from(size_of_val(&limits)).ok()?;
    // SAFETY: no attributes (so the child can't inherit the handle and keep the job open) and no
    // name; the handle is checked before `OwnedHandle` takes it, and nothing else closes it.
    let job = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        OwnedHandle::from_raw_handle(job)
    };
    // SAFETY: both handles are open for the calls, and `limits` is the structure this class takes,
    // with its size.
    let held = unsafe {
        SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) != 0
            && AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
    };
    held.then_some(job)
}
