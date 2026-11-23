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
