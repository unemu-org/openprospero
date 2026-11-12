// SPDX-License-Identifier: BSD-2-Clause
//! Portable observable oracle. This file also compiles against the E1r base;
//! it must not refer to the interval implementation or its diagnostic controls.
use super::*;
use std::path::{Path, PathBuf};
const WRITE: &str = "OPGPU_INTERVAL_GOLDEN_WRITE_DIR";
const COMPARE: &str = "OPGPU_INTERVAL_GOLDEN_COMPARE_DIR";
fn blob(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend(bytes);
}
fn input(dump: &Dump, mode: opgpu_runtime::draw::GpuMode, budget: u64) -> Vec<u8> {
    let mut out = b"ADR019-observables-v1\0".to_vec();
    blob(&mut out, format!("{mode:?}/{budget}").as_bytes());
    for record in &dump.records {
        match record {
            Record::Message(bytes) => {
                out.push(0);
                blob(&mut out, bytes);
            }
            Record::Page { id, offset, bytes } => {
                out.push(1);
                out.extend(id.to_le_bytes());
                out.extend(offset.to_le_bytes());
                blob(&mut out, bytes);
            }
            Record::Expected(bytes) => {
                out.push(2);
                blob(&mut out, bytes);
            }
        }
    }
    out
}
fn output(
    runtime: &Runtime,
    bytes: &[Vec<u8>],
    observer: &Observer,
    fault: &Option<Fault>,
) -> Vec<u8> {
    let mut out = Vec::new();
    // Include every backing record, including command pages, padding and alias
    // storage. Labels capture the same ranges at each release, in event order.
    blob(&mut out, format!("{bytes:?}").as_bytes());
    blob(&mut out, format!("{:?}", observer.labels).as_bytes());
    blob(&mut out, format!("{:?}", observer.events).as_bytes());
    blob(&mut out, format!("{fault:?}").as_bytes());
    blob(&mut out, format!("{:?}", runtime.last_summary).as_bytes());
    blob(
        &mut out,
        format!("{:?}", runtime.state(fixture::CTX)).as_bytes(),
    );
    out
}
fn key(input: &[u8]) -> String {
    let hash = input.iter().fold(0xcbf29ce484222325u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}
pub(super) fn case_id(dump: &Dump, mode: opgpu_runtime::draw::GpuMode, budget: u64) -> String {
    key(&input(dump, mode, budget))
}
fn field_at(bytes: &[u8], at: usize) -> &'static str {
    let mut start = 0usize;
    for field in [
        "backing bytes",
        "label snapshots",
        "events",
        "fault",
        "summary",
        "register state",
    ] {
        let Some(length) = bytes.get(start..start + 8) else {
            return "encoding";
        };
        let end = start
            .saturating_add(8)
            .saturating_add(u64::from_le_bytes(length.try_into().unwrap()) as usize);
        if at < end {
            return field;
        }
        start = end;
    }
    "encoding"
}
fn check_file(path: &Path, expected: &[u8]) -> Result<(), String> {
    let actual = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if actual == expected {
        return Ok(());
    }
    let at = actual
        .iter()
        .zip(expected)
        .position(|(a, b)| a != b)
        .unwrap_or(actual.len().min(expected.len()));
    Err(format!(
        "{}: observable mismatch at byte {at}, base length {}, current length {}",
        path.display(),
        actual.len(),
        expected.len()
    ))
}
const BASE: &str = "c41dbf051349e1f5554267ff6dba10bd2c29f3ef";
fn base_revision() -> String {
    let result = std::process::Command::new("git")
        .args(["rev-parse", BASE])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "golden base must resolve to the pinned E1r revision"
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}
pub(super) fn verify_writer() {
    if std::env::var_os(WRITE).is_none() {
        return;
    }
    let git = |args: &[&str]| {
        let result = std::process::Command::new("git")
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "git provenance check failed");
        String::from_utf8(result.stdout).unwrap()
    };
    assert_eq!(
        git(&["rev-parse", "HEAD"]).trim(),
        git(&["rev-parse", BASE]).trim(),
        "goldens must be written by the pinned E1r production revision"
    );
    for path in git(&["diff", "HEAD", "--name-only"]).lines() {
        assert!(
            path.starts_with("graphics/runtime/tests/"),
            "golden production code changed: {path}"
        );
    }
}
pub(super) fn active() -> bool {
    std::env::var_os(WRITE).is_some() || std::env::var_os(COMPARE).is_some()
}
pub(super) fn observe(
    dump: &Dump,
    mode: opgpu_runtime::draw::GpuMode,
    budget: u64,
    runtime: &Runtime,
    bytes: &[Vec<u8>],
    observer: &Observer,
    fault: &Option<Fault>,
) {
    let writer = std::env::var_os(WRITE);
    let reader = std::env::var_os(COMPARE);
    assert!(
        !(writer.is_some() && reader.is_some()),
        "select golden writing or comparison, not both"
    );
    let Some(directory) = writer.as_ref().or(reader.as_ref()) else {
        return;
    };
    let input = input(dump, mode, budget);
    let id = key(&input);
    let directory = PathBuf::from(directory);
    let input_path = directory.join(format!("{id}.input"));
    let output_path = directory.join(format!("{id}.observables"));
    let output = output(runtime, bytes, observer, fault);
    if writer.is_some() {
        verify_writer();
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("base-revision"), base_revision()).unwrap();
        if input_path.exists() {
            check_file(&input_path, &input).unwrap();
        }
        std::fs::write(input_path, input).unwrap();
        // Repeated identical cases must have identical observables too.
        if output_path.exists() {
            check_file(&output_path, &output).unwrap();
        } else {
            std::fs::write(output_path, output).unwrap();
        }
    } else {
        check_file(&directory.join("base-revision"), base_revision().as_bytes()).unwrap();
        check_file(&input_path, &input).unwrap();
        if let Err(error) = check_file(&output_path, &output) {
            let base = std::fs::read(&output_path).unwrap();
            let at = base
                .iter()
                .zip(&output)
                .position(|(a, b)| a != b)
                .unwrap_or(base.len().min(output.len()));
            let current_path = directory.join(format!("{id}.current-observables"));
            std::fs::write(&current_path, &output).unwrap();
            panic!(
                "{error}; field={}; current output saved to {}",
                field_at(&base, at),
                current_path.display()
            );
        }
    }
    eprintln!("interval_golden fixture={id} mode={mode:?} max_labels={budget}");
}
#[test]
fn golden_comparison_detects_shared_output_and_fault_regressions() {
    let path = std::env::temp_dir().join(format!("opgpu-golden-codec-{}", std::process::id()));
    std::fs::write(&path, b"base-plane-and-fault").unwrap();
    assert!(check_file(&path, b"base-plane-and-fault").is_ok());
    assert!(check_file(&path, b"bad!-plane-and-fault").is_err());
    assert!(check_file(&path, b"base-plane-and-fault-suffix").is_err());
    std::fs::remove_file(path).unwrap();
}
