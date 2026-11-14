#!/bin/sh
# S34: serial, gated, background-policy builds. Run from the worktree root.
set -eu
export RUSTC_WRAPPER=
export CARGO_TARGET_DIR=/private/tmp/s34/target
wait_gate() {
    while ! test -e /private/tmp/ddesign/cargo-ok; do
        echo "S34: cargo gate absent $(date -u +%T)"
        sleep 60
    done
}
run_cargo() {
    wait_gate
    # macOS QoS clamp and I/O throttle; nice/setpriority is sandbox-denied.
    taskpolicy -c background -d throttle cargo "$@"
}
run_cargo test --offline --manifest-path graphics/transport/vhost/Cargo.toml --lib
run_cargo test --offline --manifest-path graphics/runtime/Cargo.toml --lib
run_cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
cp -f /private/tmp/s34/target/release/opgpu /private/tmp/s34/opgpu-s34
