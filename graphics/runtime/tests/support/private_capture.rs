// SPDX-License-Identifier: BSD-2-Clause
//! Optional external evidence, never captured bytes in the repository.
#![allow(dead_code)]
use std::path::PathBuf;

const DEFAULT: &str = "/Volumes/Dane/orbkit-dev/private/t5-capture-r25/runs/capture-r25/opgpu-ibs";

pub fn directory(variable: &str) -> Option<PathBuf> {
    let path = std::env::var_os(variable)
        .or_else(|| std::env::var_os("OPGPU_CAPTURE_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| DEFAULT.into());
    if !path.is_dir() {
        eprintln!("SKIP private capture: {path:?} absent; set {variable} or OPGPU_CAPTURE_DIR");
        return None;
    }
    Some(path)
}

/// Historical corruption evidence cannot be replaced with a healthy capture.
pub fn historical(variable: &str) -> Option<PathBuf> {
    let Some(path) = std::env::var_os(variable).map(PathBuf::from) else {
        eprintln!("SKIP historical evidence: set {variable} to the original run; synthetic public gates cover the execution contract");
        return None;
    };
    if !path.is_dir() {
        eprintln!("SKIP historical evidence: {variable}={path:?} absent");
        return None;
    }
    Some(path)
}

pub fn file(variable: &str, default_name: &str) -> Option<PathBuf> {
    let path = match std::env::var_os(variable) {
        Some(path) => PathBuf::from(path),
        None => directory("OPGPU_CAPTURE_DIR")?.join(default_name),
    };
    if !path.is_file() {
        eprintln!("SKIP private capture: {path:?} absent; set {variable}");
        return None;
    }
    Some(path)
}

pub fn frames(variable: &str) -> Option<Vec<PathBuf>> {
    let root = directory(variable)?;
    let mut paths: Vec<_> = std::fs::read_dir(root)
        .expect("capture directory")
        .map(|p| p.expect("capture entry").path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            (name.starts_with("draw-textures-") || name.starts_with("window-"))
                && p.extension().is_some_and(|x| x == "opgpdump")
        })
        .collect();
    paths.sort();
    if paths.is_empty() {
        eprintln!("SKIP private capture: no complete dependency snapshots; set {variable}");
        return None;
    }
    Some(paths)
}
