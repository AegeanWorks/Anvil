//! Windows job ownership for the grader process tree.
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;

#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
}

pub(super) struct Job(OwnedHandle);

impl Job {
    pub(super) fn new() -> Option<Self> {
        let handle = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        if handle.is_null() { None } else { Some(Self(unsafe { OwnedHandle::from_raw_handle(handle) })) }
    }

    pub(super) fn assign(&self, child: &Child) -> bool {
        unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) != 0 }
    }

    pub(super) fn terminate(&self) -> bool {
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) != 0 }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.terminate();
    }
}
