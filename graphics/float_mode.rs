// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Process-wide float policy, shared by translation and Vulkan cache identities.

use std::{ffi::OsStr, sync::OnceLock};

/// Global arithmetic policy. This is never selected per title or per shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u64)]
pub enum FloatMode {
    /// Native arithmetic; host float deviations are accepted.
    Fast = 0,
    /// The original portable GCN lowering, including its existing host assumptions.
    Exact = 1,
}

impl FloatMode {
    /// Parse the startup setting. An absent setting selects native arithmetic.
    pub fn parse(value: Option<&OsStr>) -> Result<Self, String> {
        match value {
            None => Ok(Self::Fast),
            Some(v) if v == "fast" => Ok(Self::Fast),
            Some(v) if v == "exact" => Ok(Self::Exact),
            Some(v) => Err(format!(
                "invalid OPGPU_FLOAT={v:?}; allowed values: fast|exact"
            )),
        }
    }

    /// Read and validate once. The runtime calls this before starting any work.
    pub fn global() -> Result<Self, String> {
        static MODE: OnceLock<Result<FloatMode, String>> = OnceLock::new();
        MODE.get_or_init(|| Self::parse(std::env::var_os("OPGPU_FLOAT").as_deref()))
            .clone()
    }

    /// Stable name used by the startup diagnostic and persistent cache namespace.
    pub fn name(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Exact => "exact",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_policy_is_strict_and_defaults_to_fast() {
        assert_eq!(FloatMode::parse(None), Ok(FloatMode::Fast));
        for mode in [FloatMode::Fast, FloatMode::Exact] {
            assert_eq!(FloatMode::parse(Some(OsStr::new(mode.name()))), Ok(mode));
        }
        for value in ["", "FAST", "Exact", " fast", "exact ", "0", "frag"] {
            let error = FloatMode::parse(Some(OsStr::new(value))).unwrap_err();
            assert!(error.contains("OPGPU_FLOAT") && error.contains("fast|exact"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert!(FloatMode::parse(Some(OsStr::from_bytes(&[0xff]))).is_err());
        }
    }
}
