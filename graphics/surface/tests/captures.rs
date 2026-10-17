// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Resolve every surface the Celeste and Little Nightmares captures bind and report how
//! many resolve and why the others are refused.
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
//! Per draw: every colour target, the depth and stencil planes, and T# candidates in the
//! VS and PS user SGPRs. GNM puts T#s directly in user data (unemups4
//! `tools/ps4-gnm-scrape`), but which slots hold one is shader metadata this crate does not
//! have, so a T# is recognised heuristically: eight user-data words at a 4-aligned offset
//! whose `TYPE` is an image type (8..=15) and whose base is not zero. T#s fetched from
//! memory through a pointer are not seen. Each distinct register/descriptor state is
//! resolved once.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_drawstate::{Stage, Tracker};
use opgpu_pm4::Walker;
use opgpu_surface::resolve::{color_target, depth_plane, image, stencil_plane, Refusal, Resolved};
use opgpu_tiling::{RowSize, Tables};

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

fn natural_key(name: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let (mut text, mut num) = (String::new(), String::new());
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

fn dcbs(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(suffix))
        .collect();
    v.sort_by_key(|p| natural_key(&p.file_name().unwrap().to_string_lossy()));
    assert!(!v.is_empty(), "no *{suffix} in {}", dir.display());
    v
}

#[derive(Default)]
struct Kind {
    bindings: u64,
    unique: u64,
    resolved: u64,
    refused: BTreeMap<String, u64>,
}

#[derive(Default)]
struct Report {
    draws: u64,
    kinds: BTreeMap<&'static str, Kind>,
    seen: BTreeSet<(&'static str, Vec<u32>)>,
    swizzled: BTreeSet<u64>,
    examples: BTreeMap<String, String>,
    /// Resolved surfaces by (kind, slot, format name, levels, degraded levels, metadata).
    shapes: BTreeMap<String, u64>,
    /// Level 0 of every resolved target and texture, by base.
    by_base: BTreeMap<u64, BTreeSet<LevelZero>>,
}

/// Level 0 of a resolved surface, as compared between a target and a texture at one base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct LevelZero {
    kind: &'static str,
    tile_index: u8,
    pitch: u32,
    height: u32,
    element_bytes: u32,
}

impl LevelZero {
    /// What a target and a texture over the same bytes must agree on.
    fn addressing(&self) -> (u8, u32, u32) {
        (self.tile_index, self.pitch, self.element_bytes)
    }
}

impl Report {
    fn add(
        &mut self,
        kind: &'static str,
        key: Vec<u32>,
        r: impl FnOnce() -> Result<Resolved, Refusal>,
    ) {
        let k = self.kinds.entry(kind).or_default();
        k.bindings += 1;
        if !self.seen.insert((kind, key.clone())) {
            return;
        }
        k.unique += 1;
        match r() {
            Ok(res) => {
                k.resolved += 1;
                let degraded = res
                    .levels
                    .iter()
                    .filter(|l| l.tile_index != res.levels[0].tile_index)
                    .count();
                let shape = format!(
                    "{kind} slot {} {} {} levels {} (degraded {degraded}) slices {:?}{}{}{}",
                    res.levels[0].tile_index,
                    res.format.data_format_name().unwrap_or("?"),
                    res.format.num_format_name().unwrap_or(""),
                    res.levels.len(),
                    res.view_slices,
                    if res.metadata.htile { " htile" } else { "" },
                    if res.metadata.cmask_fast_clear {
                        " fast-clear"
                    } else {
                        ""
                    },
                    if res.metadata.fmask { " fmask" } else { "" },
                );
                *self.shapes.entry(shape).or_default() += 1;
                let l = &res.levels[0];
                self.by_base.entry(res.base).or_default().insert(LevelZero {
                    kind,
                    tile_index: l.tile_index,
                    pitch: l.pitch,
                    height: l.height,
                    element_bytes: res.format.element.bytes,
                });
            }
            Err(e) => {
                if let Refusal::BaseSwizzle { base, .. } = e {
                    self.swizzled.insert(base);
                }
                let label = format!("{kind}: {}", e.reason());
                *k.refused.entry(label.clone()).or_default() += 1;
                self.examples
                    .entry(label)
                    .or_insert_with(|| format!("{e:?} from {key:x?}"));
            }
        }
    }

    /// Bases that a target writes and a texture samples: (agree, disagree) on slot, pitch
    /// and element size of level 0.
    fn aliases(&self) -> (u64, u64) {
        let (mut agree, mut disagree) = (0, 0);
        for set in self.by_base.values() {
            let tex: Vec<_> = set.iter().filter(|e| e.kind == "texture").collect();
            let tgt: Vec<_> = set.iter().filter(|e| e.kind != "texture").collect();
            for t in &tex {
                for g in &tgt {
                    if t.addressing() == g.addressing() {
                        agree += 1;
                    } else {
                        disagree += 1;
                        eprintln!("   alias disagreement: texture {t:?} vs {g:?}");
                    }
                }
            }
        }
        (agree, disagree)
    }

    fn totals(&self) -> (u64, u64) {
        self.kinds
            .values()
            .fold((0, 0), |(u, r), k| (u + k.unique, r + k.resolved))
    }

    fn print(&self, label: &str) {
        let (u, r) = self.totals();
        eprintln!(
            "== {label}: {} draws; {u} distinct surfaces, {r} resolved, {} refused",
            self.draws,
            u - r
        );
        for (name, k) in &self.kinds {
            eprintln!(
                "   {name:<8} bindings {:>7}  distinct {:>5}  resolved {:>5}  refused {:>5}",
                k.bindings,
                k.unique,
                k.resolved,
                k.unique - k.resolved
            );
            for (why, n) in &k.refused {
                eprintln!("            {n:>5}  {why}   e.g. {}", self.examples[why]);
            }
        }
        eprintln!("   distinct swizzled bases: {}", self.swizzled.len());
        let (a, d) = self.aliases();
        eprintln!("   render target sampled as texture (same base): {a} agree on slot/pitch/element, {d} disagree");
        if std::env::var_os("SURFACE_SHAPES").is_some() {
            for (shape, n) in &self.shapes {
                eprintln!("     {n:>4}  {shape}");
            }
        }
    }
}

fn scan_tsharps(user: &[u32]) -> Vec<ImageRsrc> {
    let mut out = Vec::new();
    let mut k = 0;
    while k + 8 <= user.len() {
        let mut w = [0u32; 8];
        w.copy_from_slice(&user[k..k + 8]);
        let t = ImageRsrc(w);
        if (8..=15).contains(&t.rsrc_type()) && t.base() != 0 {
            out.push(t);
            k += 8;
        } else {
            k += 4;
        }
    }
    out
}

fn run(paths: &[PathBuf]) -> Report {
    let tables = Tables::liverpool(RowSize::Kib2);
    let mut rep = Report::default();
    let mut t = Tracker::new();
    for p in paths {
        let bytes = std::fs::read(p).unwrap();
        for item in Walker::new(&bytes, 0) {
            let Ok(Some(s)) = t.step(&item) else { continue };
            rep.draws += 1;
            for c in &s.targets {
                let key = vec![
                    c.slot as u32,
                    c.base,
                    c.pitch,
                    c.slice,
                    c.view,
                    c.info,
                    c.attrib,
                ];
                rep.add("color", key, || color_target(&tables, c));
            }
            if let Some(d) = s.depth.target {
                let key = vec![
                    d.z_info,
                    d.stencil_info,
                    d.depth_info,
                    d.z_write_base,
                    d.stencil_write_base,
                    d.size,
                    d.view,
                ];
                if d.z_format() != 0 {
                    rep.add("depth", key.clone(), || depth_plane(&tables, &d));
                }
                if d.stencil_format() != 0 {
                    rep.add("stencil", key, || stencil_plane(&tables, &d));
                }
            }
            for stage in [Stage::Vs, Stage::Ps] {
                let Some(sh) = s.shader(stage) else { continue };
                for ts in scan_tsharps(&sh.user_data) {
                    rep.add("texture", ts.0.to_vec(), || image(&tables, &ts));
                }
            }
        }
    }
    rep
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn celeste_real_console() {
    let rep = run(&dcbs(&root().join("data/celeste-real-dcb"), ".bin"));
    rep.print("Celeste (real PS4)");
    assert_eq!(rep.draws, 2456);
    assert!(rep.totals().0 > 0);
}

#[test]
#[ignore = "needs UNEMUPS4 (local captures)"]
fn little_nightmares() {
    let r = root();
    for dir in ["dumps/ln", "dumps/ln-rings"] {
        let rep = run(&dcbs(&r.join(dir), "_dcb.bin"));
        rep.print(&format!("Little Nightmares {dir}"));
        assert!(rep.totals().0 > 0);
    }
}
