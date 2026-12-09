// SPDX-License-Identifier: BSD-2-Clause
//! Structural cost guards for the disabled census. Behavior-only comparisons
//! cannot detect an extra CFG scan or temporary allocation on a warm draw.

const DRAW: &str = include_str!("../src/draw.rs");
const EXECUTOR: &str = include_str!("../src/executor.rs");
const TEXTURES: &str = include_str!("../src/textures.rs");

fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    source
        .split_once(start)
        .unwrap()
        .1
        .split_once(end)
        .unwrap()
        .0
}

fn compact(source: &str) -> String {
    source.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn live_fetch_preparation_retains_main_cached_loop_and_incremental_insertion() {
    let live = between(
        DRAW,
        "let mut prepared = Vec::new();",
        "for (code_va, q) in",
    );
    // This is the live fetch loop from main before S35. In particular, do not
    // replace cached calls with Program::calls() or collect Result<BTreeMap>:
    // the former scans every block; the latter allocates an intermediate Vec.
    assert_eq!(
        compact(live),
        compact(
            r#"
        for (shader, p) in d.shaders.iter().zip(&programs) {
            let mut subs = BTreeMap::new();
            for &target in &p.calls {
                let va = shader
                    .user_pointer(target as usize)
                    .ok_or(DrawError::Skip("skipped_fetch_target_not_user_pointer"))?;
                let sub = self
                    .read_current_program(maps, backing, ctx, va, Kind::Subroutine)
                    .map_err(|e| match e {
                        Fault::BadPacket { .. } => DrawError::Skip("skipped_fetch_shader_cfg"),
                        e => self.program_read_fault(
                            &format!("{:?} fetch subroutine", shader.stage),
                            va,
                            e,
                        ),
                    })?;
                subs.insert(va, sub);
            }
        "#
        )
    );

    // Diagnostics may continue after a missing target, but must retain the
    // pointer and CFG error gates of the original fail-stop live loop.
    let diagnostic = DRAW
        .split_once("pub(crate) fn resolve_subroutines")
        .unwrap()
        .1;
    let pointer_gate = between(live, "let va = shader", "let sub = self");
    assert!(compact(diagnostic).contains(&compact(pointer_gate)));
    // The CFG arm; the live loop's other arm only adds discovery's named skip
    // of an unreadable program address (program_read_fault).
    let cfg_gate = between(
        live,
        ".map_err(|e| match e {",
        "e => self.program_read_fault",
    );
    assert!(compact(diagnostic).contains(&compact(cfg_gate)));

    let live_draw = DRAW
        .split_once("pub(crate) fn resolve_subroutines")
        .unwrap()
        .0;
    for diagnostic_call in [
        "resolve_subroutines(",
        "inspect_descriptors(",
        "crate::inventory::",
    ] {
        assert!(!live_draw.contains(diagnostic_call), "{diagnostic_call}");
    }
}

#[test]
fn disabled_submit_has_one_check_before_entering_the_original_executor() {
    let submit = between(EXECUTOR, "pub fn submit(", "#[cold]");
    let body = submit.split_once("backing.submit_ingress()?;").unwrap().1;
    let body_without_comments = body
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<String>();
    assert_eq!(
        compact(&body_without_comments),
        compact(
            r#"
        if self.inventory.is_some() {
            return self.submit_inventory(submit, backing, clock, sink);
        }
        self.submit_inner(submit, backing, clock, sink)
    }
        "#
        )
    );
    // Taking/moving the census, scanning, and constructing an observer belong
    // only to the enabled helper, never to submit_inner or live draw code.
    let executor = between(EXECUTOR, "fn submit_inner(", "fn validate_ib(");
    assert!(!executor.contains("inventory"));
}

#[test]
fn live_descriptor_paths_keep_cached_plans_and_compile_out_audit_work() {
    for (start, end) in [
        ("pub(crate) fn discover_resident_plan(", "/// Probe"),
        (
            "pub(crate) fn needs_host_read_plan(",
            "fn discover_with_read",
        ),
    ] {
        let live = between(TEXTURES, start, end);
        // Live paths enter discovery once, with the callees' clobbers
        // (discover_with_calls is discover_with_read across fetch calls).
        assert_eq!(live.matches("discover_with_calls::<false>(").count(), 1);
        assert!(!live.contains("discover_with_read::<"));
        assert!(compact(live).contains(",None,)"));
        assert!(!live.contains("Plan::new"));
        assert!(!live.contains("inspect_descriptors"));
    }
    let production = TEXTURES.split_once("#[cfg(test)]\nmod tests").unwrap().0;
    assert!(!production.contains("discover_with_read::<true>"));
    let inspection = TEXTURES
        .split_once("pub(crate) fn inspect_descriptors(")
        .unwrap()
        .1;
    assert!(inspection.contains("discover_with_read::<true>"));
}
