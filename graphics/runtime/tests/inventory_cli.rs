// SPDX-License-Identifier: BSD-2-Clause
//! Authored capture and environment plumbing; no GPU device or VM required.
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
fn directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "opgpu-inventory-cli-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).unwrap();
    path
}
fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opgpu"));
    command
        .env_remove("OPGPU_INVENTORY")
        .env_remove("OPGPU_DISCOVERY")
        .env("OPGPU_FLOAT", "exact")
        .stdout(Stdio::null());
    command
}
#[test]
fn offline_cli_recurses_existing_dump_format_and_never_claims_execution() {
    let dir = directory();
    let input = dir.join("authored.opgpdump");
    let output = dir.join("inventory.json");
    std::fs::write(&input, opgpu_runtime::fixture::synthetic().encode()).unwrap();
    assert!(command()
        .arg("inventory")
        .arg("--output")
        .arg(&output)
        .arg(&dir)
        .status()
        .unwrap()
        .success());
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(summary["version"], 1);
    assert_eq!(summary["submits"], 1);
    assert_eq!(summary["completed_submits"], 0);
    assert_eq!(summary["executed_draws"], 0);
    assert_eq!(summary["published_labels"], 0);
    assert!(summary["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["requirement"]["name"] == "EVENT_WRITE_EOP"));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn live_replay_env_reports_actual_completion_and_normal_exit_flushes() {
    let dir = directory();
    let output = dir.join("inventory.json");
    assert!(command()
        .env("OPGPU_INVENTORY", &output)
        .args(["replay", "--no-draw", "synthetic-r86"])
        .status()
        .unwrap()
        .success());
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(summary["submits"], 1);
    assert_eq!(summary["completed_submits"], 1);
    assert_eq!(summary["published_labels"], 6);
    assert_eq!(summary["executed_draws"], 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn damaged_capture_does_not_hide_an_independent_valid_file() {
    let dir = directory();
    let output = dir.join("inventory.json");
    std::fs::write(dir.join("a-broken.opgpdump"), b"OPGPDUMP").unwrap();
    std::fs::write(
        dir.join("b-authored.opgpdump"),
        opgpu_runtime::fixture::synthetic().encode(),
    )
    .unwrap();
    assert!(!command()
        .arg("inventory")
        .arg("--output")
        .arg(&output)
        .arg(&dir)
        .status()
        .unwrap()
        .success());
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(summary["input_errors"], 1);
    assert_eq!(summary["submits"], 1);
    assert_eq!(summary["completed_submits"], 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn truncated_create_does_not_abort_independent_capture_inspection() {
    use opgpu_runtime::dump::{self, Dump, Record};
    let dir = directory();
    let output = dir.join("inventory.json");
    for len in 0..12 {
        let dump = Dump {
            records: vec![Record::Message(dump::message(0x10, 0, &vec![0; len]))],
        };
        std::fs::write(
            dir.join(format!("a-short-{len:02}.opgpdump")),
            dump.encode(),
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("b-valid.opgpdump"),
        opgpu_runtime::fixture::synthetic().encode(),
    )
    .unwrap();
    let status = command()
        .arg("inventory")
        .arg("--output")
        .arg(&output)
        .arg(&dir)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(summary["input_errors"], 12);
    assert_eq!(summary["submits"], 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn discovery_env_is_exact_and_summary_and_backend_log_mark_unfaithful_output() {
    for value in ["1", "0", "true", ""] {
        let dir = directory();
        let output = dir.join("inventory.json");
        let child = command()
            .env("OPGPU_DISCOVERY", value)
            .env("OPGPU_INVENTORY", &output)
            .args(["replay", "--no-draw", "synthetic-r86"])
            .output()
            .unwrap();
        assert!(child.status.success());
        let summary: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        assert_eq!(summary["discovery_mode"], value == "1");
        assert_eq!(summary["faithful_output"], value != "1");
        assert_eq!(
            String::from_utf8_lossy(&child.stderr)
                .contains("discovery_mode=true faithful_output=false"),
            value == "1"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    let dir = directory();
    let child = command()
        .current_dir(&dir)
        .env("OPGPU_DISCOVERY", "1")
        .args(["replay", "--no-draw", "synthetic-r86"])
        .output()
        .unwrap();
    assert!(child.status.success());
    assert!(dir.join("gpu-requirements.json").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn discovery_logs_each_signature_once_and_exit_summary_counts_all_occurrences() {
    use opgpu_pm4::{header::pkt3, opcode, words::to_bytes};
    use opgpu_runtime::{
        dump::{self, Dump, Record},
        Ib, Map, Submit, GPU_READ, GPU_WRITE,
    };
    let dir = directory();
    let input = dir.join("authored.opgpdump");
    let words = [
        pkt3(0xfe, 0, false),
        0,
        pkt3(0xfe, 0, false),
        0,
        pkt3(0xfd, 0, false),
        0,
        pkt3(opcode::WRITE_DATA, 3, false),
        0x500,
        0x2000,
        0,
        9,
    ];
    let submit = Submit {
        ctx: 1,
        queue: 0,
        submit_id: 1,
        flip_token: 0,
        flags: 0,
        ibs: vec![Ib {
            va: 0x1000,
            dwords: words.len() as u32,
            kind: 0,
        }],
    };
    let dump = Dump {
        records: vec![
            Record::Message(dump::create_message(1, 1, 1)),
            Record::Page {
                id: 0,
                offset: 0,
                bytes: to_bytes(&words),
            },
            Record::Page {
                id: 0,
                offset: 0x1000,
                bytes: vec![0; 4],
            },
            Record::Message(dump::map_message(
                1,
                &Map {
                    va: 0x1000,
                    size: words.len() as u64 * 4,
                    attr: GPU_READ,
                    backing: 0,
                    backing_offset: 0,
                },
                2,
            )),
            Record::Message(dump::map_message(
                1,
                &Map {
                    va: 0x2000,
                    size: 4,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 0,
                    backing_offset: 0x1000,
                },
                3,
            )),
            Record::Message(dump::submit_message(&submit, 4)),
            Record::Message(dump::submit_message(&submit, 5)),
        ],
    };
    std::fs::write(&input, dump.encode()).unwrap();
    for enabled in [false, true] {
        let output = dir.join("inventory.json");
        let mut cmd = command();
        cmd.env("OPGPU_INVENTORY", &output);
        if enabled {
            cmd.env("OPGPU_DISCOVERY", "1");
        }
        let child = cmd
            .args(["replay", "--no-draw"])
            .arg(&input)
            .output()
            .unwrap();
        assert_eq!(child.status.success(), enabled);
        let summary: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        let stderr = String::from_utf8_lossy(&child.stderr);
        if enabled {
            assert_eq!(
                stderr
                    .matches("opgpu: discovery skip faithful_output=false")
                    .count(),
                2
            );
            assert_eq!(summary["skipped"]["total"], 6);
            let records = summary["skipped"]["records"].as_array().unwrap();
            assert_eq!(records.len(), 2);
            assert!(records.iter().any(|r| r["count"] == 4));
            assert!(records.iter().any(|r| r["count"] == 2));
            assert_eq!(summary["completed_submits"], 2);
            assert_eq!(summary["published_labels"], 2);
            for row in summary["requirements"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["requirement"]["action"] == "discovery_skipped")
            {
                assert_eq!(row["counts"]["executed"], 0);
                assert!(row["counts"]["refused"].as_u64().unwrap() > 0);
            }
        } else {
            assert_eq!(summary["skipped"]["total"], 0);
            assert_eq!(summary["failed_submits"], 1);
            assert!(!stderr.contains("opgpu: discovery skip"));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
