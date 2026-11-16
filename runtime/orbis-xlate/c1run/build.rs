// SPDX-License-Identifier: BSD-2-Clause
//! Record the actual clean dependency pin for engine builds; pure tests need no Git.
use std::{path::PathBuf, process::Command};

fn git(root: &std::path::Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .expect("git for pin verification");
    assert!(output.status.success(), "cannot inspect x86jit pin");
    String::from_utf8(output.stdout).expect("git UTF-8")
}

fn main() {
    println!("cargo:rerun-if-changed=../X86JIT_COMMIT");
    if std::env::var_os("CARGO_FEATURE_ENGINE").is_none() {
        return;
    }
    let here = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = here
        .join("../x86jit")
        .canonicalize()
        .expect("link the approved x86jit checkout first");
    let expected = std::fs::read_to_string(here.join("../X86JIT_COMMIT")).unwrap();
    let actual = git(&root, &["rev-parse", "HEAD"]);
    assert_eq!(
        actual.trim(),
        expected.trim(),
        "x86jit must match X86JIT_COMMIT"
    );
    assert!(
        git(&root, &["status", "--porcelain", "--untracked-files=all"])
            .trim()
            .is_empty(),
        "x86jit must be clean"
    );
    for name in [
        "x86jit-core/src",
        "x86jit-core/Cargo.toml",
        "x86jit-cranelift/src",
        "x86jit-cranelift/Cargo.toml",
        "Cargo.toml",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(name).display());
    }
    let git_dir = git(&root, &["rev-parse", "--absolute-git-dir"]);
    for name in ["HEAD", "index"] {
        println!(
            "cargo:rerun-if-changed={}",
            PathBuf::from(git_dir.trim()).join(name).display()
        );
    }
    println!("cargo:rustc-env=C1_X86JIT_COMMIT={}", actual.trim());
}
