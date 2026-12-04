// SPDX-License-Identifier: BSD-2-Clause
use std::process::Command;

#[test]
fn keyboard_cli_documents_keys_and_rejects_invalid_sources() {
    let binary = env!("CARGO_BIN_EXE_opgpu");
    let help = Command::new(binary).arg("--help").output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("F8=attach, F9=detach"));
    assert!(help.contains("--pad-input keyboard"));
    for (options, error) in [
        (
            vec!["--pad-input", "keyboard"],
            "keyboard pad input requires --window",
        ),
        (
            vec!["--pad-input", "ds4", "--window"],
            "--pad-input requires keyboard",
        ),
        (vec!["--pad-input"], "--pad-input requires a value"),
    ] {
        let output = Command::new(binary)
            .args(["vhost", "--no-draw", "--fd", "-1"])
            .args(options)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8(output.stderr).unwrap().contains(error));
    }
}

#[test]
fn window_and_keyboard_platform_support_is_checked_without_opening_a_window() {
    for keyboard in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_opgpu"));
        command.args(["vhost", "--no-draw", "--fd", "-1", "--window"]);
        if keyboard {
            command.args(["--pad-input", "keyboard"]);
        }
        // A later validation error proves platform admission without requiring
        // a running display server or initializing a native event loop in CI.
        command.arg("--unsupported-option");
        let output = command.output().unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        assert!(error.contains("usage: opgpu vhost"), "{error}");
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let expected = if keyboard {
                "host pad input requires macOS or Linux"
            } else {
                "--window requires macOS or Linux (Vulkan)"
            };
            assert!(error.contains(expected), "{error}");
        }
    }
}
