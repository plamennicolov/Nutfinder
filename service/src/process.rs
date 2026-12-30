//! A program that works for this one, with everything that it starts itself. It ends when this program ends, even if that
//! crashes, so that nothing stays behind.

use std::io;
use std::process::{Child, Command};

/// Start without a black console window
#[cfg(windows)]
fn quiet(command: &mut Command) -> &mut Command {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW)
}

pub struct Program {
    pub child: Child,
    #[cfg(windows)]
    job: job::Job,
}

impl Program {
    #[cfg(windows)]
    pub fn start(command: &mut Command) -> io::Result<Self> {
        let job = job::Job::new()?;
        let mut child = quiet(command).spawn()?;
        if let Err(e) = job.add(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Self { child, job })
    }

    #[cfg(not(windows))]
    pub fn start(command: &mut Command) -> io::Result<Self> {
        Ok(Self { child: std::os::unix::process::CommandExt::process_group(command, 0).spawn()? })
    }

    pub fn has_ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Bytes of memory that all of it uses
    #[cfg(windows)]
    pub fn memory(&self) -> u64 {
        self.job.memory()
    }

    #[cfg(not(windows))]
    pub fn memory(&self) -> u64 {
        let pages = std::fs::read_to_string(format!("/proc/{}/statm", self.child.id())).ok()
            .and_then(|text| text.split(' ').nth(1)?.parse::<u64>().ok());
        pages.unwrap_or(0) * 4096
    }

    /// End all of it
    pub fn stop(&mut self) {
        #[cfg(windows)]
        self.job.stop();
        #[cfg(not(windows))]
        // SAFETY: the process was started as the head of its own group, and is collected only below
        unsafe {
            libc::killpg(self.child.id() as i32, libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod job {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Child;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    /// Processes of one program that are counted
    const MOST: usize = 64;

    /// Windows' way to keep a process and all that it starts together
    pub struct Job(OwnedHandle);

    impl Job {
        pub fn new() -> io::Result<Self> {
            // SAFETY: the handle is checked and owned from here on; the structure lives through the call
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let job = Self(OwnedHandle::from_raw_handle(handle));
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let size = size_of_val(&limits) as u32;
                if SetInformationJobObject(handle, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub fn add(&self, child: &Child) -> io::Result<()> {
            // SAFETY: both handles are open
            match unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) } {
                0 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        }

        pub fn stop(&self) {
            // SAFETY: the handle is open
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }

        pub fn memory(&self) -> u64 {
            #[repr(C)]
            struct List {
                head: JOBOBJECT_BASIC_PROCESS_ID_LIST,
                more: [usize; MOST],
            }
            // SAFETY: the list has room for as many numbers as Windows is told, and each process is closed after its use
            unsafe {
                let mut list: List = std::mem::zeroed();
                let size = size_of::<List>() as u32;
                let handle = self.0.as_raw_handle();
                QueryInformationJobObject(handle, JobObjectBasicProcessIdList, (&raw mut list).cast(), size, std::ptr::null_mut());
                let ids = (&raw const list.head.ProcessIdList).cast::<usize>();
                (0..(list.head.NumberOfProcessIdsInList as usize).min(MOST)).map(|n| {
                    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, ids.add(n).read() as u32);
                    if process.is_null() {
                        return 0;
                    }
                    let mut used: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                    GetProcessMemoryInfo(process, &mut used, size_of_val(&used) as u32);
                    CloseHandle(process);
                    used.WorkingSetSize as u64
                }).sum()
            }
        }
    }
}
