// SPDX-License-Identifier: BSD-2-Clause
//! Process controls sampled together when the first engine/device is created.
use super::EagerSubmit;
use std::sync::OnceLock;

pub(super) struct Settings {
    pub profile_sync: bool,
    pub gpu_timestamps: bool,
    pub eager_submit: EagerSubmit,
    pub attachment_copy_reference: bool,
}
pub(super) fn settings() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(|| Settings {
        profile_sync: std::env::var_os("OPGPU_PROFILE_SYNC").is_some(),
        gpu_timestamps: std::env::var_os("OPGPU_GPU_TIMESTAMPS").is_some(),
        eager_submit: EagerSubmit::parse(std::env::var("OPGPU_EAGER_SUBMIT").ok().as_deref()),
        attachment_copy_reference: std::env::var_os("OPGPU_ATTACHMENT_COPY_REFERENCE").is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_are_sampled_once_with_the_original_presence_and_value_rules() {
        const CHILD: &str = "OPGPU_TEST_ENVIRONMENT_CHILD";
        if let Ok(arm) = std::env::var(CHILD) {
            let enabled = arm != "unset";
            assert_eq!(settings().profile_sync, enabled);
            assert_eq!(settings().gpu_timestamps, enabled);
            assert_eq!(settings().attachment_copy_reference, enabled);
            assert_eq!(
                EagerSubmit::default(),
                if enabled {
                    EagerSubmit::All
                } else {
                    EagerSubmit::Bounded
                }
            );
            // This process runs only this test, so no concurrent env readers.
            for name in [
                "OPGPU_PROFILE_SYNC",
                "OPGPU_GPU_TIMESTAMPS",
                "OPGPU_ATTACHMENT_COPY_REFERENCE",
                "OPGPU_EAGER_SUBMIT",
            ] {
                std::env::set_var(name, "0");
            }
            assert_eq!(settings().profile_sync, enabled);
            assert_eq!(settings().gpu_timestamps, enabled);
            assert_eq!(super::super::attachment_copy_reference_from_env(), enabled);
            assert_eq!(
                EagerSubmit::default(),
                if enabled {
                    EagerSubmit::All
                } else {
                    EagerSubmit::Bounded
                }
            );
            return;
        }
        for arm in ["unset", "empty", "zero"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "environment::tests::controls_are_sampled_once_with_the_original_presence_and_value_rules", "--nocapture"]);
            child.env(CHILD, arm);
            for name in [
                "OPGPU_PROFILE_SYNC",
                "OPGPU_GPU_TIMESTAMPS",
                "OPGPU_ATTACHMENT_COPY_REFERENCE",
            ] {
                child.env_remove(name);
                if arm != "unset" {
                    child.env(name, if arm == "empty" { "" } else { "0" });
                }
            }
            child.env_remove("OPGPU_EAGER_SUBMIT");
            if arm != "unset" {
                child.env("OPGPU_EAGER_SUBMIT", "all");
            }
            let output = child.output().unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
