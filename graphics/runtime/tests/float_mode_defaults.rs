// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
use opgpu_gcn_spirv::FloatMode;
use opgpu_runtime::draw::DrawEngine;
use std::process::Command;

#[test]
fn direct_reference_tests_use_exact_unless_explicitly_selecting_fast() {
    const CHILD: &str = "OPGPU_TEST_FLOAT_DEFAULT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert_eq!(DrawEngine::default().float_mode(), FloatMode::Exact);
        for mode in [FloatMode::Exact, FloatMode::Fast] {
            assert_eq!(DrawEngine::with_float_mode(mode).float_mode(), mode);
        }
        return;
    }
    // Fresh processes cover both standalone and inherited environments without
    // mutating the environment of concurrently running tests.
    for setting in [None, Some("fast"), Some("exact")] {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "direct_reference_tests_use_exact_unless_explicitly_selecting_fast",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env_remove("OPGPU_FLOAT");
        if let Some(value) = setting {
            command.env("OPGPU_FLOAT", value);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "OPGPU_FLOAT={setting:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
