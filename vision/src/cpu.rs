//! Keeps the helper to a share of the CPU. Cactus's engine ignores its thread setting on Windows (measured on the desktop,
//! 6 December 2026: the same speed and about ten busy cores at 1 to 16 threads), so the helper limits its own process:
//! it may run only on the last `threads` logical cores (games lean on the first ones), at below-normal priority.
//!
//! Windows: SetProcessAffinityMask and SetPriorityClass cover every thread, now and later. Linux: each of the
//! process's threads is moved, and threads made later inherit it. Mac has no core affinity: only the priority is
//! lowered there.

/// The cores to run on: the last `threads` of `logical` (at most 64, the width of one Windows affinity mask).
pub fn mask(threads: usize, logical: usize) -> u64 {
    let logical = logical.clamp(1, 64);
    let n = threads.clamp(1, logical);
    let ones = if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
    ones << (logical - n)
}

fn logical() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// Limits this process to `threads` cores at lower priority. Returns what it could not do, if anything.
pub fn limit(threads: usize) -> Result<(), String> {
    imp::limit(mask(threads, logical()))
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, SetProcessAffinityMask, BELOW_NORMAL_PRIORITY_CLASS};

    pub fn limit(mask: u64) -> Result<(), String> {
        // SAFETY: the pseudo-handle of this process; plain values.
        unsafe {
            let me = GetCurrentProcess();
            let a = SetProcessAffinityMask(me, mask as usize);
            let p = SetPriorityClass(me, BELOW_NORMAL_PRIORITY_CLASS);
            if a == 0 || p == 0 {
                return Err(format!("could not limit the vision helper's CPU use ({})", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    pub fn limit(mask: u64) -> Result<(), String> {
        // SAFETY: cpu_set_t is plain data; CPU_SET writes inside it; sched_setaffinity reads it.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            for cpu in 0..64 {
                if mask & (1 << cpu) != 0 {
                    libc::CPU_SET(cpu, &mut set);
                }
            }
            let mut failed = false;
            // Every thread the process has now; threads made later inherit from their maker.
            let tids: Vec<i32> = std::fs::read_dir("/proc/self/task")
                .map(|d| d.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).collect())
                .unwrap_or_else(|_| vec![0]);
            for tid in tids {
                failed |= libc::sched_setaffinity(tid, std::mem::size_of::<libc::cpu_set_t>(), &set) != 0;
            }
            failed |= libc::setpriority(libc::PRIO_PROCESS, 0, 10) != 0;
            if failed {
                return Err(format!("could not fully limit the vision helper's CPU use ({})", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod imp {
    pub fn limit(_mask: u64) -> Result<(), String> {
        // SAFETY: plain values; lowers only this process.
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) } != 0 {
            return Err(format!("could not lower the vision helper's priority ({})", std::io::Error::last_os_error()));
        }
        Ok(())
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    pub fn limit(_mask: u64) -> Result<(), String> {
        Err("this system has no way to limit the vision helper's CPU use".into())
    }
}

#[cfg(test)]
mod tests {
    use super::mask;

    #[test]
    fn the_mask_takes_the_last_cores() {
        assert_eq!(mask(2, 16), 0b1100_0000_0000_0000);
        assert_eq!(mask(1, 4), 0b1000);
        assert_eq!(mask(8, 4), 0b1111);
        assert_eq!(mask(0, 4), 0b1000);
        assert_eq!(mask(64, 64), u64::MAX);
        assert_eq!(mask(2, 128), 0b11 << 62);
    }
}
