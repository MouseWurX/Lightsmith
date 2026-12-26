// Windows only: ties a program the brain started (the engine, a kept helper, the browser) to the brain's own process,
// so it can't be left running when the brain ends without a goodbye (Task Manager, a crash, the window giving up).

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};

/// A job object that ends the program in it when it is closed, and so when the brain's process ends.
pub struct Job(HANDLE);
// SAFETY: a job handle may be used and closed from any thread.
unsafe impl Send for Job {}

impl Job {
    pub fn kill_on_close(child: &std::process::Child) -> Option<Job> {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: plain Win32 calls on a handle this function makes and the child's own process handle.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const core::ffi::c_void, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
            AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE);
            Some(Job(job))
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle made in kill_on_close, closed once.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
