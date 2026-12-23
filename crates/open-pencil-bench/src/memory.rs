//! Process resident memory and peak RSS sampling.

/// Current resident set size in kilobytes, or zero when unavailable.
#[must_use]
pub fn current_rss_kb() -> u64 {
    platform::current_rss_kb()
}

/// Peak resident set size in kilobytes, or zero when unavailable.
#[must_use]
pub fn peak_rss_kb() -> u64 {
    platform::peak_rss_kb()
}

/// Resets the platform peak RSS watermark to the current RSS where supported.
pub fn reset_peak_rss() {
    platform::reset_peak_rss();
}

#[cfg(target_os = "linux")]
mod platform {
    use std::fs::{self, OpenOptions};
    use std::io::Write as _;

    pub fn current_rss_kb() -> u64 {
        status_kb("VmRSS:")
    }

    pub fn peak_rss_kb() -> u64 {
        status_kb("VmHWM:")
    }

    pub fn reset_peak_rss() {
        if let Ok(mut file) = OpenOptions::new().write(true).open("/proc/self/clear_refs") {
            let _ = file.write_all(b"5\n");
        }
    }

    fn status_kb(field: &str) -> u64 {
        let Ok(status) = fs::read_to_string("/proc/self/status") else {
            return 0;
        };
        status
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .and_then(|value| value.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::mem::size_of;

    #[repr(C)]
    struct TimeValue {
        seconds: i32,
        microseconds: i32,
    }

    #[repr(C)]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: TimeValue,
        system_time: TimeValue,
        policy: i32,
        suspend_count: i32,
    }

    const TASK_BASIC_INFO_64: i32 = 5;

    unsafe extern "C" {
        static mach_task_self_: u32;
        fn task_info(
            target_task: u32,
            flavor: i32,
            task_info_out: *mut c_void,
            task_info_out_cnt: *mut u32,
        ) -> i32;
    }

    fn task_basic_info() -> Option<MachTaskBasicInfo> {
        let mut info = MachTaskBasicInfo {
            virtual_size: 0,
            resident_size: 0,
            resident_size_max: 0,
            user_time: TimeValue {
                seconds: 0,
                microseconds: 0,
            },
            system_time: TimeValue {
                seconds: 0,
                microseconds: 0,
            },
            policy: 0,
            suspend_count: 0,
        };
        let mut count = u32::try_from(size_of::<MachTaskBasicInfo>() / size_of::<u32>()).ok()?;
        // SAFETY: `mach_task_self_` is the current task port and `info`/`count` point to
        // writable storage whose size matches the Mach basic-info structure.
        let status = unsafe {
            task_info(
                mach_task_self_,
                TASK_BASIC_INFO_64,
                (&raw mut info).cast(),
                &raw mut count,
            )
        };
        (status == 0).then_some(info)
    }

    pub fn current_rss_kb() -> u64 {
        task_basic_info()
            .map(|info| info.resident_size / 1024)
            .unwrap_or(0)
    }

    pub fn peak_rss_kb() -> u64 {
        task_basic_info()
            .map(|info| info.resident_size_max / 1024)
            .unwrap_or(0)
    }

    pub fn reset_peak_rss() {}
}

#[cfg(target_os = "windows")]
mod platform {
    use std::ffi::c_void;
    use std::mem::size_of;

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
    }

    #[link(name = "psapi")]
    unsafe extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    fn counters() -> Option<ProcessMemoryCounters> {
        let cb = u32::try_from(size_of::<ProcessMemoryCounters>()).unwrap_or(u32::MAX);
        let mut counters = ProcessMemoryCounters {
            cb,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        // SAFETY: `GetCurrentProcess` returns the current process pseudo-handle and `counters`
        // is a valid writable PROCESS_MEMORY_COUNTERS with `cb` set to its byte size.
        let status = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, cb) };
        (status != 0).then_some(counters)
    }

    pub fn current_rss_kb() -> u64 {
        counters()
            .map(|value| u64::try_from(value.working_set_size / 1024).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }

    pub fn peak_rss_kb() -> u64 {
        counters()
            .map(|value| u64::try_from(value.peak_working_set_size / 1024).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }

    pub fn reset_peak_rss() {}
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn current_rss_kb() -> u64 {
        0
    }

    pub fn peak_rss_kb() -> u64 {
        0
    }

    pub fn reset_peak_rss() {}
}
