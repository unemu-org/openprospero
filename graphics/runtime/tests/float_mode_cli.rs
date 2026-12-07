// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
use std::process::Command;

#[test]
fn float_policy_is_validated_and_logged_once_before_startup() {
    for (setting, want) in [
        (None, "fast"),
        (Some("fast"), "fast"),
        (Some("exact"), "exact"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_opgpu"));
        command.arg("capabilities").env_remove("OPGPU_FLOAT");
        if let Some(value) = setting {
            command.env("OPGPU_FLOAT", value);
        }
        let out = command.output().unwrap();
        assert!(out.status.success());
        let log = String::from_utf8(out.stderr).unwrap();
        assert_eq!(log.trim(), format!("opgpu: OPGPU_FLOAT={want}"));
    }
    for value in ["", "FAST", "exact ", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_opgpu"))
            .arg("capabilities")
            .env("OPGPU_FLOAT", value)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("OPGPU_FLOAT") && error.contains("fast|exact"),
            "{error}"
        );
        assert!(out.stdout.is_empty());
    }
}
