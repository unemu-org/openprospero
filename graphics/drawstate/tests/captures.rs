// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Derive a [`DrawState`] for every draw in game command buffers and report how many are
//! complete and which registers the incomplete ones lack.
//!
//! The captures are game data and are not in this repository; the tests read DCBs in
//! place from an unemups4 checkout. They are `#[ignore]`d, so a plain `cargo test` lists
//! them as ignored. Run them with
//!
//! ```text
//! UNEMUPS4=~/src/unemu-org/unemups4 cargo test --release --test captures -- --ignored --nocapture
//! ```
//!
//! A missing `UNEMUPS4`, or a path without the expected capture files, fails the test.
//!
//! Each directory is one recording: its DCBs are walked in file-name order (frame, then
//! submit) through one [`Tracker`], because context registers persist across submits.
//! CCBs (constant engine) are not walked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use opgpu_drawstate::{DrawState, Missing, Stage, Tracker};
use opgpu_pm4::Walker;

fn root() -> PathBuf {
    let root = PathBuf::from(
        std::env::var_os("UNEMUPS4")
            .expect("set UNEMUPS4 to an unemups4 checkout to run the capture tests"),
    );
    assert!(
        root.is_dir(),
        "UNEMUPS4={} is not a directory",
        root.display()
    );
    root
}

fn dcbs(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(suffix))
        .collect();
    // Natural order: frame000026_sub2 before frame000026_sub10.
    v.sort_by_key(|p| natural_key(&p.file_name().unwrap().to_string_lossy()));
    assert!(!v.is_empty(), "no *{suffix} in {}", dir.display());
    v
}

/// File name split into text and number runs, numbers compared as numbers.
fn natural_key(name: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut num = String::new();
    for c in name.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            if !num.is_empty() {
                out.push((std::mem::take(&mut text), num.parse().unwrap_or(u64::MAX)));
                num.clear();
            }
            text.push(c);
        }
    }
    out.push((text, num.parse().unwrap_or(0)));
    out
}

#[derive(Default)]
struct Report {
    files: usize,
    draws: u64,
    complete: u64,
    missing: BTreeMap<Missing, u64>,
    unknown: BTreeMap<(u32, &'static str, u32), u64>,
    reg_errors: u64,
    no_missing_but_unknown: u64,
    /// Every register any `SET_*_REG` or Type-0 in the recording writes.
    ever_written: std::collections::BTreeSet<u32>,
    /// Draws whose missing registers are all ones the recording never writes at all, i.e.
    /// registers the game leaves at their clear-state value.
    only_clear_state: u64,
    states: Vec<Vec<Missing>>,
    /// Launch decoding of the VS and PS of every draw: `(stage, outcome)` -> draws, where
    /// the outcome is the layout (`Ok`) or the error's reason.
    launches: BTreeMap<(String, String), u64>,
}

impl Report {
    fn add(&mut self, s: &DrawState) {
        self.draws += 1;
        if s.is_complete() {
            self.complete += 1;
        }
        if s.missing.is_empty() && !s.unknown.is_empty() {
            self.no_missing_but_unknown += 1;
        }
        for m in &s.missing {
            *self.missing.entry(*m).or_default() += 1;
        }
        self.states.push(s.missing.clone());
        for u in &s.unknown {
            *self.unknown.entry((u.reg, u.field, u.value)).or_default() += 1;
        }
        for stage in [Stage::Vs, Stage::Ps] {
            if stage == Stage::Ps && s.null_ps {
                continue;
            }
            let outcome = match s.launch(stage) {
                Ok(l) => format!(
                    "user {} sgprs {:?} vgprs {:?} outside allocation {} ambiguous {}",
                    l.user_sgprs,
                    l.sgprs.iter().map(|(_, i)| *i).collect::<Vec<_>>(),
                    l.vgprs.iter().map(|(_, i)| *i).collect::<Vec<_>>(),
                    l.sgprs_outside_allocation().len() + l.vgprs_outside_allocation().len(),
                    l.ambiguous.len()
                ),
                Err(e) => format!("error: {e}"),
            };
            *self
                .launches
                .entry((format!("{stage:?}"), outcome))
                .or_default() += 1;
        }
    }

    fn finish(&mut self) {
        self.only_clear_state = self
            .states
            .iter()
            .filter(|m| {
                !m.is_empty()
                    && m.iter().all(|x| match x {
                        Missing::Reg(i) => !self.ever_written.contains(i),
                        Missing::Packet(_) | Missing::UserData { .. } => false,
                    })
            })
            .count() as u64;
    }

    fn print(&self, label: &str) {
        eprintln!(
            "== {label}: {} files, {} draws, {} complete, {} incomplete, {} register errors",
            self.files,
            self.draws,
            self.complete,
            self.draws - self.complete,
            self.reg_errors
        );
        let mut top: Vec<_> = self.missing.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        eprintln!(
            "   incomplete only through registers the recording never writes (clear-state values): {}",
            self.only_clear_state
        );
        eprintln!("   missing ({} distinct), draws lacking each:", top.len());
        for (m, n) in top.iter().take(40) {
            let never = match m {
                Missing::Reg(i) if !self.ever_written.contains(i) => {
                    "  never written in this recording"
                }
                _ => "",
            };
            eprintln!("     {:<36} {n}{never}", m.name());
        }
        eprintln!(
            "   launches ({} distinct VS/PS layouts and errors):",
            self.launches.len()
        );
        for ((stage, outcome), n) in &self.launches {
            eprintln!("     {stage} {n:>6}  {outcome}");
        }
        eprintln!("   unknown enum values ({} distinct):", self.unknown.len());
        for ((r, f, v), n) in self.unknown.iter().take(20) {
            let name = opgpu_drawstate::catalog::name(*r).unwrap_or("?");
            eprintln!("     {name}.{f} = {v:#x}  ({n} draws)");
        }
    }
}

fn run(paths: &[PathBuf]) -> Report {
    let mut rep = Report::default();
    let mut t = Tracker::new();
    for p in paths {
        let bytes = std::fs::read(p).unwrap();
        rep.files += 1;
        for item in Walker::new(&bytes, 0) {
            match item {
                opgpu_pm4::Item::Type3 {
                    op: opgpu_pm4::Op::SetReg(sr),
                    ..
                } => rep
                    .ever_written
                    .extend((0..sr.values.len() as u32).map(|k| sr.first_dword() + k)),
                opgpu_pm4::Item::Type0 { header, values, .. } => rep
                    .ever_written
                    .extend((0..values.len() as u32).map(|k| header.type0_base() + k)),
                _ => {}
            }
            match t.step(&item) {
                Ok(Some(s)) => rep.add(&s),
                Ok(None) => {}
                Err(_) => rep.reg_errors += 1,
            }
        }
    }
    rep.finish();
    rep
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn celeste_real_console() {
    let rep = run(&dcbs(&root().join("data/celeste-real-dcb"), ".bin"));
    rep.print("Celeste (real PS4)");
    assert_eq!(rep.files, 600);
    // 658 DRAW_INDEX_AUTO + 1798 DRAW_INDEX_OFFSET_2 (opgpu-pm4 census).
    assert_eq!(rep.draws, 2456);
    assert_eq!(rep.reg_errors, 0);
    assert!(rep.launches.keys().all(|(_, o)| !o.starts_with("error")));
    assert_eq!(rep.launches.values().sum::<u64>(), 2 * 2456);
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn little_nightmares() {
    let r = root();
    for dir in ["dumps/ln", "dumps/ln-rings"] {
        let rep = run(&dcbs(&r.join(dir), "_dcb.bin"));
        rep.print(&format!("Little Nightmares {dir}"));
        assert!(rep.draws > 0);
        // LN never writes VGT_PRIMITIVEID_EN (its clear-state value is unknown here), so
        // the VS launches that load v2 list it as ambiguous; no launch is an error except
        // the GS copy shader, which is not decoded yet.
        for (stage, outcome) in rep.launches.keys() {
            if let Some(e) = outcome.strip_prefix("error: ") {
                assert_eq!(
                    (stage.as_str(), e),
                    ("Vs", "the VS stage runs the GS copy shader")
                );
            }
        }
    }
}
