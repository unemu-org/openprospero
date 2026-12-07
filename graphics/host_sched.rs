// SPDX-License-Identifier: BSD-2-Clause
//! Scheduling for latency-critical backend threads. Shared by vhost and Vulkan
//! without a dependency between the transport and renderer crates.

#[cfg(any(target_os = "linux", test))]
fn parse_min(value: Option<&std::ffi::OsStr>) -> Result<Option<u32>, &'static str> {
    let Some(value) = value else {
        return Ok(Some(1024));
    };
    let value = value.to_str().ok_or("expected off or 0..1024")?;
    if value == "off" {
        return Ok(None);
    }
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err("expected off or 0..1024");
    }
    value
        .parse::<u32>()
        .ok()
        .filter(|&n| n <= 1024)
        .map(Some)
        .ok_or("expected off or 0..1024")
}

/// Apply OPGPU_UCLAMP_MIN once at thread entry. Invalid settings use the default
/// 1024 and are reported in the same startup line as the syscall result.
/// Other hosts do nothing, including leaving the environment unread.
#[cfg(target_os = "linux")]
pub fn latency_critical_thread() {
    let current = std::thread::current();
    let name = current.name().unwrap_or("unnamed");
    let setting = std::env::var_os("OPGPU_UCLAMP_MIN");
    let (value, diagnostic) = match parse_min(setting.as_deref()) {
        Ok(value) => (value, ""),
        Err(_) => (Some(1024), " env=invalid-default-1024"),
    };
    let Some(value) = value else {
        eprintln!("opgpu: thread={name} uclamp_min=off result=disabled");
        return;
    };
    match set_min(value) {
        Ok(()) => eprintln!("opgpu: thread={name} uclamp_min={value} result=ok{diagnostic}"),
        Err(error) => eprintln!(
            "opgpu: thread={name} uclamp_min={value} result=errno:{} ({error}){diagnostic}",
            error.raw_os_error().unwrap_or(0)
        ),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn latency_critical_thread() {}

#[cfg(target_os = "linux")]
fn set_min(value: u32) -> std::io::Result<()> {
    // Linux UAPI sched_attr v1 (linux/sched/types.h). Define it here because
    // libc versions on our hosts do not all expose the utilisation fields.
    #[repr(C)]
    #[derive(Default)]
    struct SchedAttr {
        size: u32,
        sched_policy: u32,
        sched_flags: u64,
        sched_nice: i32,
        sched_priority: u32,
        sched_runtime: u64,
        sched_deadline: u64,
        sched_period: u64,
        sched_util_min: u32,
        sched_util_max: u32,
    }
    const SCHED_FLAG_KEEP_ALL: u64 = 0x18;
    const SCHED_FLAG_UTIL_CLAMP_MIN: u64 = 0x20;
    let attr = SchedAttr {
        size: std::mem::size_of::<SchedAttr>() as u32,
        sched_flags: SCHED_FLAG_KEEP_ALL | SCHED_FLAG_UTIL_CLAMP_MIN,
        sched_util_min: value,
        ..SchedAttr::default()
    };
    // SAFETY: attr matches the Linux ABI and lives through this synchronous
    // call. pid=0 selects only the calling thread; flags=0 is required. KEEP_ALL
    // preserves policy/priority/nice, and UTIL_CLAMP_MAX is deliberately absent.
    let result = unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &attr, 0) };
    if result == -1 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::parse_min;
    use std::ffi::OsStr;

    #[test]
    fn unset_defaults_to_maximum_and_off_disables() {
        assert_eq!(parse_min(None), Ok(Some(1024)));
        assert_eq!(parse_min(Some(OsStr::new("off"))), Ok(None));
    }

    #[test]
    fn accepts_the_full_inclusive_range_including_zero() {
        for value in 0..=1024 {
            assert_eq!(
                parse_min(Some(OsStr::new(&value.to_string()))),
                Ok(Some(value))
            );
        }
        assert_eq!(parse_min(Some(OsStr::new("0001"))), Ok(Some(1)));
    }

    #[test]
    fn rejects_invalid_and_out_of_range_values() {
        for value in [
            "",
            "OFF",
            "false",
            "-1",
            "+1",
            " 1",
            "1 ",
            "1\n",
            "1.0",
            "1025",
            "4294967296",
            "999999999999999999999999999999999",
            "\u{ff11}",
        ] {
            assert!(parse_min(Some(OsStr::new(value))).is_err(), "{value:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_unicode_environment_values() {
        use std::os::unix::ffi::OsStrExt;
        assert!(parse_min(Some(OsStr::from_bytes(b"\xff"))).is_err());
    }
}
