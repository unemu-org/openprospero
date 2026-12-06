// SPDX-License-Identifier: BSD-2-Clause
//! ADR-019 E1: completed immutable image versions, with explicit byte consumers.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuMode {
    Faithful,
    Resident,
}
impl Default for GpuMode {
    fn default() -> Self {
        match std::env::var("OPGPU_MODE").as_deref() {
            Ok("resident") => Self::Resident,
            Ok("faithful") | Err(_) => Self::Faithful,
            Ok(other) => {
                opgpu_vulkan::profile_eprintln!(
                    "opgpu: unsupported OPGPU_MODE={other:?}; using faithful"
                );
                Self::Faithful
            }
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct ResidentStats {
    pub hits: u64,
    pub publications_avoided: u64,
    pub materializations: BTreeMap<&'static str, u64>,
    pub bytes: u64,
    pub evictions: u64,
    pub invalidations: u64,
    pub versions: u64,
}
impl ResidentStats {
    pub fn fields_since(&self, before: &Self) -> String {
        let reasons: BTreeMap<_, _> = self
            .materializations
            .iter()
            .filter_map(|(&r, &n)| {
                let delta = n - before.materializations.get(r).copied().unwrap_or(0);
                (delta != 0).then_some((r, delta))
            })
            .collect();
        format!("resident_hits={} publications_avoided={} materializations={reasons:?} resident_bytes={} resident_evictions={} resident_invalidations={} resident_versions={}", self.hits-before.hits, self.publications_avoided-before.publications_avoided, self.bytes, self.evictions-before.evictions, self.invalidations-before.invalidations, self.versions-before.versions)
    }
}
// Counts native allocation requirements, private LOAD baselines and any private
// guest-layout conversions, across every context. Active draw scratch is separate.
const RESIDENT_BUDGET: u64 = 256 * 1024 * 1024;
type Spans = Vec<(u32, u64, usize)>;
struct Check {
    ctx: u32,
    va: u64,
    bytes: Vec<u8>,
    spans: Spans,
}
impl Check {
    fn new(maps: &Mappings, ctx: u32, va: u64, bytes: &[u8]) -> Result<Self, Fault> {
        Ok(Self {
            ctx,
            va,
            bytes: bytes.to_vec(),
            spans: maps.read_segments(ctx, va, bytes.len())?,
        })
    }
    fn unchanged(
        &self,
        maps: &Mappings,
        backing: &DrawBacking<'_, impl Backing>,
    ) -> Result<bool, Fault> {
        if maps.read_segments(self.ctx, self.va, self.bytes.len())? != self.spans {
            return Ok(false);
        }
        backing.baseline_unchanged(maps, self.ctx, self.va, &self.bytes)
    }
}
fn overlap(a: &[(u32, u64, usize)], b: &[(u32, u64, usize)]) -> bool {
    a.iter().any(|&(id, off, n)| {
        b.iter().any(|&(bid, boff, bn)| {
            id == bid && off < boff.saturating_add(bn as u64) && boff < off.saturating_add(n as u64)
        })
    })
}
// Every native LOAD plane counts, even if it cannot publish bytes. A write to
// an aliased colour/Z/S8/HTILE plane makes that LOAD snapshot stale without
// changing RAM, so freshness comparisons cannot resolve competing versions.
fn planes_overlap(planes: &[&Spans]) -> bool {
    planes.iter().enumerate().any(|(i, a)| {
        a.iter()
            .enumerate()
            .any(|(j, span)| overlap(std::slice::from_ref(span), &a[j + 1..]))
            || planes[i + 1..].iter().any(|b| overlap(a, b))
    })
}
// Colour and Z/S8 use byte provenance; HTILE interpretation changes as a word.
fn merge_cpu_bytes(output: &mut [u8], baseline: &[u8], current: &[u8], word: bool) {
    let unit = if word { 4 } else { 1 };
    for ((out, old), now) in output
        .chunks_mut(unit)
        .zip(baseline.chunks(unit))
        .zip(current.chunks(unit))
    {
        if now != old {
            out.copy_from_slice(now);
        }
    }
}
// Resolve every incoming LOAD plane before consulting retained versions. This
// uses physical backing spans, so changed views and cross-context aliases agree.
fn depth_attachment_spans(
    maps: &Mappings,
    ctx: u32,
    z: (u64, usize),
    stencil: Option<(u64, usize)>,
    htile: Option<(u64, usize)>,
) -> Result<Spans, Fault> {
    let mut spans = Vec::new();
    for (base, bytes) in Some(z).into_iter().chain(stencil).chain(htile) {
        spans.extend(maps.read_segments(ctx, base, bytes)?);
    }
    Ok(spans)
}
pub(super) fn attachment_loads_overlap(
    maps: &Mappings,
    ctx: u32,
    colour: Option<&opgpu_surface::resolve::Resolved>,
    depth: Option<&opgpu_surface::resolve::Resolved>,
    d: &DrawState,
    htile: Option<htile::Layout>,
) -> Result<bool, DrawError> {
    let mut planes = Vec::new();
    if let Some(c) = colour {
        planes.push(maps.read_segments(ctx, c.base, c.bytes as usize)?);
    }
    if let Some(z) = depth {
        let target = d.depth.target.unwrap();
        planes.push(maps.read_segments(
            ctx,
            u64::from(target.z_read_base) << 8,
            z.bytes as usize,
        )?);
        if stencil_used(d) {
            let s = resolve_stencil(d)?;
            planes.push(maps.read_segments(
                ctx,
                u64::from(target.stencil_read_base) << 8,
                s.bytes as usize,
            )?);
        }
        if let Some(h) = htile {
            planes.push(maps.read_segments(ctx, h.base, h.bytes)?);
        }
    }
    Ok(planes_overlap(&planes.iter().collect::<Vec<_>>()))
}
enum Image {
    Colour(Resident),
    Depth(ResidentDepth),
}
struct Entry {
    version: u64,
    image: Image,
    checks: Vec<Check>,
}
impl Entry {
    fn ctx(&self) -> u32 {
        match &self.image {
            Image::Colour(r) => r.ctx,
            Image::Depth(r) => r.ctx,
        }
    }
    fn token(&self) -> opgpu_vulkan::SurfaceResult {
        match &self.image {
            Image::Colour(r) => r.result.unwrap(),
            Image::Depth(r) => r.frame.result.unwrap(),
        }
    }
    fn overlaps(&self, spans: &Spans) -> bool {
        self.checks.iter().any(|c| overlap(&c.spans, spans))
    }
    fn byte_overlaps(&self, spans: &Spans) -> bool {
        self.byte_planes()
            .any(|(check, _)| overlap(&check.spans, spans))
    }
    fn byte_planes(&self) -> impl Iterator<Item = (&Check, usize)> {
        // Native attachment LOADs include logical clears even when a plane is
        // read-only. Only written planes are authoritative guest byte outputs.
        let writes = match &self.image {
            Image::Colour(_) => vec![true],
            Image::Depth(r) => r.frame.byte_plane_writes(),
        };
        let mut offset = 0;
        self.checks
            .iter()
            .zip(writes)
            .filter_map(move |(c, written)| {
                let at = offset;
                offset += c.bytes.len();
                written.then_some((c, at))
            })
    }
}
#[derive(Default)]
pub(super) struct Store {
    // Oldest validated version first; successful reuse becomes the newest version.
    entries: Vec<Entry>,
}
impl Store {
    // Publication destinations, not the LOAD addresses captured by Check.
    // Read-only native planes are not guest byte outputs.
    pub(super) fn add_pending(
        &self,
        maps: &Mappings,
        pending: &mut Vec<(u32, u64, u64)>,
    ) -> Result<(), Fault> {
        let mut add = |ctx, base, len| -> Result<(), Fault> {
            pending.extend(
                maps.write_segments(ctx, base, len)?
                    .into_iter()
                    .map(|(id, off, n)| (id, off, off + n as u64)),
            );
            Ok(())
        };
        for entry in &self.entries {
            match &entry.image {
                Image::Colour(r) => add(r.ctx, r.surface.base, r.surface.bytes as usize)?,
                Image::Depth(r) => {
                    if r.frame.write_depth {
                        add(r.ctx, r.frame.surface.base, r.frame.surface.bytes as usize)?;
                        if let Some(h) = &r.frame.htile {
                            add(r.ctx, h.layout.base, h.layout.bytes)?;
                        }
                    }
                    if let Some(s) = r.frame.stencil.as_ref().filter(|_| r.frame.write_stencil) {
                        add(r.ctx, s.surface.base, s.surface.bytes as usize)?;
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    fn conflicts(&self, incoming: &[Spans]) -> bool {
        let planes: Vec<_> = self
            .entries
            .iter()
            .flat_map(|e| e.checks.iter().map(|c| &c.spans))
            .chain(incoming)
            .collect();
        planes_overlap(&planes)
    }
    fn retire_context(&mut self, ctx: u32) -> Vec<Entry> {
        let (retired, retained) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.ctx() == ctx);
        self.entries = retained;
        retired
    }
}
pub(super) fn lazy_boundary(reason: &str) -> bool {
    matches!(
        reason,
        "resident_draw_boundary"
            | "attachment_switch"
            | "depth_switch_or_cpu_change"
            | "acquire_mem"
            | "surface_sync"
            | "pfp_sync_me"
            | "guest_label"
            | "eop_label"
            | "eop_without_label"
            | "submit_completion"
            | "pipeline_stats_control"
            | "increment_de_counter"
            | "wait_on_ce_counter"
            | "resource_budget"
            | "cpu_colour_change"
    )
}
impl DrawEngine {
    pub(super) fn forget_speculative_versions(&mut self, tokens: &[opgpu_vulkan::SurfaceResult]) {
        self.residency
            .entries
            .retain(|e| !tokens.contains(&e.token()));
    }
}
impl DrawEngine {
    pub(super) fn restore_cancelled_inputs(
        &mut self,
        interval: &DrawInterval,
        speculative: &[opgpu_vulkan::SurfaceResult],
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        if self.mode != GpuMode::Resident {
            return Ok(());
        }
        let committed = |token| !speculative.contains(&token);
        if interval.target.result.is_some_and(committed) {
            self.park_colour(interval.target.clone(), maps, backing)?;
        }
        if let Some(depth) = interval
            .depth
            .as_ref()
            .filter(|d| d.frame.result.is_some_and(committed))
        {
            self.park_depth(depth.clone(), maps, backing)?;
        }
        Ok(())
    }
    pub(super) fn attachment_versions_overlap(&self, maps: &Mappings) -> Result<bool, Fault> {
        let mut planes = Vec::new();
        if let Some(r) = self.resident.as_ref().filter(|r| r.colour) {
            planes.push(maps.read_segments(r.ctx, r.surface.base, r.surface.bytes as usize)?);
        }
        if let Some(r) = &self.depth_resident {
            planes.push(maps.read_segments(r.ctx, r.read_base, r.frame.surface.bytes as usize)?);
            if let Some(s) = &r.frame.stencil {
                planes.push(maps.read_segments(r.ctx, s.read_base, s.surface.bytes as usize)?);
            }
            if let Some(h) = &r.frame.htile {
                planes.push(maps.read_segments(r.ctx, h.layout.base, h.layout.bytes)?);
            }
        }
        Ok(self.residency.conflicts(&planes))
    }
    fn park_entry(
        &mut self,
        entry: Entry,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        let planes: Vec<_> = entry.checks.iter().map(|c| c.spans.clone()).collect();
        let conflict = self.residency.conflicts(&planes);
        if conflict {
            // Also covers restored versions returned after failed admission.
            // Publish older versions before this one, without treating those
            // publications as CPU writes that invalidate the new version.
            self.materialize_residents("attachment_overlap", maps, backing)?;
        }
        self.residency.entries.push(entry);
        if conflict {
            self.materialize_entry(0, "attachment_overlap", maps, backing, false)?;
        }
        self.update_resident_bytes();
        Ok(())
    }
    pub(super) fn park_colour(
        &mut self,
        mut target: Resident,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        // Native versions own their GPU baseline, not an imported guest view.
        target.imported = None;
        target.baseline_pixels.clear();
        let checks = vec![Check::new(
            maps,
            target.ctx,
            target.surface.base,
            &target.baseline,
        )?];
        self.resident_stats.versions += 1;
        self.park_entry(
            Entry {
                version: self.resident_stats.versions,
                image: Image::Colour(target),
                checks,
            },
            maps,
            backing,
        )
    }
    pub(super) fn park_depth(
        &mut self,
        mut depth: ResidentDepth,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        depth.frame.source = depth.frame.result.map(opgpu_vulkan::SurfaceSource::Native);
        depth.frame.pixels.clear();
        let mut checks = vec![Check::new(
            maps,
            depth.ctx,
            depth.read_base,
            &depth.frame.tiled,
        )?];
        if let Some(s) = &depth.frame.stencil {
            checks.push(Check::new(maps, depth.ctx, s.read_base, &s.tiled)?);
        }
        if let Some(h) = &depth.frame.htile {
            checks.push(Check::new(maps, depth.ctx, h.layout.base, &h.baseline)?);
        }
        self.resident_stats.versions += 1;
        self.park_entry(
            Entry {
                version: self.resident_stats.versions,
                image: Image::Depth(depth),
                checks,
            },
            maps,
            backing,
        )
    }
    pub(super) fn update_resident_bytes(&mut self) {
        self.resident_stats.bytes = self.gpu.as_ref().map_or(0, |g| g.native_surface_bytes())
            + self
                .residency
                .entries
                .iter()
                .map(|e| {
                    let checks: usize = e.checks.iter().map(|c| c.bytes.len()).sum();
                    let host = match &e.image {
                        Image::Colour(r) => r.baseline.len() + r.baseline_pixels.len(),
                        Image::Depth(r) => {
                            r.frame.tiled.len()
                                + r.frame.pixels.len()
                                + r.frame.stencil.as_ref().map_or(0, |s| s.tiled.len())
                                + r.frame.htile.as_ref().map_or(0, |h| h.baseline.len())
                        }
                    };
                    (checks + host) as u64
                })
                .sum::<u64>();
    }
    pub(super) fn invalidate_cpu_residents(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        // Freshness compares RAM against each LOAD baseline. If those bytes
        // have a sealed producer, resolve it before traversing/moving versions;
        // a blocked read must never orphan the entry being materialized.
        if !self.resolving_intervals
            && self.residency.entries.iter().any(|entry| {
                entry.checks.iter().any(|c| {
                    !c.bytes.is_empty()
                        && self.publication_overlap(maps, c.ctx, c.va, c.bytes.len() as u64)
                })
            })
        {
            let _scope = self.gpu.as_ref().map(|g| {
                g.wait_scope(
                    "resident_host_consumer",
                    "resident_freshness_read",
                    "none",
                    self.serial,
                )
            });
            self.flush_inner("resident_host_consumer", maps, backing, false, false)?;
        }
        let mut index = 0;
        while index < self.residency.entries.len() {
            let guarded = DrawBacking::new(
                backing,
                self.pending_physical(maps)?,
                self.in_flight_physical(),
            );
            let unchanged = self.residency.entries[index]
                .checks
                .iter()
                .try_fold(true, |unchanged, c| {
                    c.unchanged(maps, &guarded).map(|same| unchanged && same)
                })?;
            if unchanged {
                index += 1;
            } else {
                // A byte change supersedes only those bytes, not all rendered
                // pixels in this version. Publish the merged native output
                // before the next LOAD/consumer. Mapping replacement is a
                // different identity and must never receive the old output.
                let same_mapping =
                    self.residency.entries[index]
                        .checks
                        .iter()
                        .try_fold(true, |same, c| {
                            maps.read_segments(c.ctx, c.va, c.bytes.len())
                                .map(|spans| same && spans == c.spans)
                        })?;
                if same_mapping {
                    self.materialize_entry(index, "cpu_change", maps, backing, true)?;
                } else {
                    let entry = self.residency.entries.remove(index);
                    self.gpu.as_ref().unwrap().discard_surface(entry.token());
                }
                self.resident_stats.invalidations += 1;
            }
        }
        self.update_resident_bytes();
        Ok(())
    }
    fn materialize_entry(
        &mut self,
        index: usize,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
        cpu_changed: bool,
    ) -> Result<(), Fault> {
        // This is publication, like flush_inner: guest reads merge CPU stores
        // into GPU output, never provide input to an unfinished draw.
        let version = self.residency.entries[index].version;
        if !self.resolving_intervals && !self.intervals.is_empty() {
            // Resolve status without recursively materializing the store that
            // this call is already traversing. Recovery may retire this entry.
            let _scope = self.gpu.as_ref().map(|g| {
                g.wait_scope(
                    "resident_host_consumer",
                    "resident_materialization",
                    "none",
                    self.serial,
                )
            });
            self.flush_inner("resident_host_consumer", maps, backing, false, false)?;
        }
        let Some(index) = self
            .residency
            .entries
            .iter()
            .position(|e| e.version == version)
        else {
            return Ok(());
        };
        let _wait_scope = self.gpu.as_ref().map(|gpu| {
            gpu.wait_scope(
                reason,
                "resident_materialization",
                if cpu_changed { "cpu_change" } else { "none" },
                self.serial,
            )
        });
        let entry = self.residency.entries.remove(index);
        *self
            .resident_stats
            .materializations
            .entry(reason)
            .or_default() += 1;
        if self.profile_sync {
            opgpu_vulkan::profile_eprintln!(
                "opgpu: phase=resident_materialization reason={reason} version={} ctx={}",
                entry.version,
                entry.ctx()
            );
        }
        match entry.image {
            Image::Colour(target) => self.publish_target(maps, backing, target, Vec::new())?,
            Image::Depth(mut depth) => {
                // Ordinary DB publication preserves faithful whole-plane
                // stores. When RAM changed during native retention, merge the
                // changed bytes first, including independent Z/S8/HTILE planes.
                let mut output = Vec::new();
                if cpu_changed {
                    let gpu = self.gpu.as_ref().unwrap();
                    let result = depth.frame.result.take().unwrap();
                    let merged = (|| -> Result<(), Fault> {
                        let baseline = gpu
                            .read_surface_baseline(result)
                            .map_err(|e| Fault::packet(0, e))?;
                        output = gpu.read_surface(result).map_err(|e| Fault::packet(0, e))?;
                        for (check, offset) in entry.checks.iter().scan(0, |at, c| {
                            let offset = *at;
                            *at += c.bytes.len();
                            Some((c, offset))
                        }) {
                            let end = offset + check.bytes.len();
                            let mut current = vec![0; check.bytes.len()];
                            maps.read(backing, check.ctx, check.va, &mut current)?;
                            let word = depth
                                .frame
                                .htile
                                .as_ref()
                                .is_some_and(|h| check.va == h.layout.base);
                            merge_cpu_bytes(
                                &mut output[offset..end],
                                &baseline[offset..end],
                                &current,
                                word,
                            );
                        }
                        let size = depth.frame.tiled.len();
                        depth.frame.tiled.copy_from_slice(&baseline[..size]);
                        if let Some(s) = &mut depth.frame.stencil {
                            let end = size + s.tiled.len();
                            s.tiled.copy_from_slice(&baseline[size..end]);
                        }
                        if let Some(h) = &mut depth.frame.htile {
                            let at =
                                size + depth.frame.stencil.as_ref().map_or(0, |s| s.tiled.len());
                            h.baseline.copy_from_slice(&baseline[at..]);
                        }
                        depth.frame.gpu_tiled = true;
                        Ok(())
                    })();
                    gpu.discard_surface(result);
                    merged?;
                }
                depth
                    .frame
                    .store(
                        maps,
                        backing,
                        depth.ctx,
                        &output,
                        &mut self.host,
                        self.gpu.as_ref(),
                    )
                    .map_err(|e| match e {
                        DrawError::Fault(f) => f,
                        DrawError::Skip(s) => Fault::packet(0, s),
                    })?;
            }
        }
        self.update_resident_bytes();
        Ok(())
    }
    pub(super) fn materialize_residents(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        self.invalidate_cpu_residents(maps, backing)?;
        while !self.residency.entries.is_empty() {
            self.materialize_entry(0, reason, maps, backing, false)?;
        }
        Ok(())
    }
    pub(super) fn enforce_resident_budget(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        self.update_resident_bytes();
        let budget = self
            .resident_budget_bytes
            .unwrap_or(RESIDENT_BUDGET)
            .min(RESIDENT_BUDGET);
        if self.resident_stats.bytes > budget {
            self.invalidate_cpu_residents(maps, backing)?;
        }
        while self.resident_stats.bytes > budget && !self.residency.entries.is_empty() {
            self.materialize_entry(0, "eviction", maps, backing, false)?;
            self.resident_stats.evictions += 1;
        }
        Ok(())
    }
    pub(super) fn forget_resident_context(&mut self, ctx: u32) {
        for entry in self.residency.retire_context(ctx) {
            if let Some(gpu) = &self.gpu {
                gpu.discard_surface(entry.token());
            }
        }
        self.update_resident_bytes();
    }
    /// Physical identity makes CP dependencies exact across contexts and VA aliases.
    pub(crate) fn needs_memory_read(&self, maps: &Mappings, ctx: u32, va: u64, len: u64) -> bool {
        if !self.separate_dependency_intervals {
            // Immediate DB/HTILE already reached RAM, but a CP reader of
            // those planes is also the colour publication boundary. These VA
            // aliases belong to the producing context; other contexts use the
            // physical ledger below.
            let immediate = self.resident.as_ref().is_some_and(|r| {
                r.ctx == ctx
                    && !r.deferred
                    && r.dirty
                    && r.aliases
                        .iter()
                        .any(|&(lo, hi)| va < hi && lo < va.saturating_add(len))
            });
            return immediate
                || self
                    .pending_aliases(maps, ctx)
                    .iter()
                    .any(|&(lo, hi)| va < hi && lo < va.saturating_add(len));
        }
        if self.sealed_overlap(maps, ctx, va, len) {
            return true;
        }
        if self.mode == GpuMode::Faithful {
            return self.needs_host_read(va, len);
        }
        let Ok(size) = usize::try_from(len) else {
            return true;
        };
        let Ok(spans) = maps.read_segments(ctx, va, size) else {
            return true;
        };
        self.residency
            .entries
            .iter()
            .any(|r| r.byte_overlaps(&spans))
            || self.needs_host_read(va, len)
    }
    /// Called after completing pending draws, before an intercepted CP store.
    /// Use write permissions so write-only physical aliases are covered too.
    pub(crate) fn needs_memory_write(
        &self,
        maps: &Mappings,
        ctx: u32,
        va: u64,
        len: usize,
    ) -> bool {
        if self.mode != GpuMode::Resident {
            return false;
        }
        let Ok(spans) = maps.write_segments(ctx, va, len) else {
            return true;
        };
        self.residency.entries.iter().any(|r| r.overlaps(&spans))
    }
    #[cfg(test)]
    pub(super) fn resident_aliases(&self, maps: &Mappings, ctx: u32) -> Vec<(u64, u64)> {
        let mut aliases = Vec::new();
        if let Ok(entries) = maps.entries(ctx) {
            for m in entries.iter().filter(|m| m.attr & crate::GPU_READ != 0) {
                let span = vec![(m.backing, m.backing_offset, m.size as usize)];
                for check in self
                    .residency
                    .entries
                    .iter()
                    .flat_map(|e| e.byte_planes().map(|(check, _)| check))
                {
                    if overlap(&check.spans, &span) {
                        for &(id, off, n) in &check.spans {
                            if id == m.backing {
                                let lo = off.max(m.backing_offset);
                                let hi = (off + n as u64).min(m.backing_offset + m.size);
                                if lo < hi {
                                    aliases.push((
                                        m.va + lo - m.backing_offset,
                                        m.va + hi - m.backing_offset,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        aliases
    }
    pub(super) fn restore_colour(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        surface: &opgpu_surface::resolve::Resolved,
        swap: u32,
        colour: bool,
    ) -> Result<(), Fault> {
        if self.resident.is_some() || !colour {
            return Ok(());
        }
        self.invalidate_cpu_residents(maps, backing)?;
        if self.residency.conflicts(&[]) {
            self.materialize_residents("attachment_overlap", maps, backing)?;
        }
        let index = self.residency.entries.iter().position(
            |e| matches!(&e.image, Image::Colour(r) if r.reusable(ctx, surface, swap, true, true)),
        );
        if let Some(index) = index {
            let Image::Colour(r) = &self.residency.entries[index].image else {
                unreachable!()
            };
            // Keep the store's ownership until every fallible preparation and
            // LOAD succeeds. Failed admission must not orphan a native result.
            let level = &r.surface.levels[0];
            let mut plan =
                opgpu_vulkan::TransferPlan::new(level.layout, level.pitch, level.height, 1)
                    .map_err(|e| Fault::packet(0, e))?;
            plan.swap_rb = swap == 0;
            plan.source = r.result.map(opgpu_vulkan::SurfaceSource::Native);
            let aliases = maps.read_aliases(ctx, surface.base, surface.bytes as usize)?;
            let gpu = self.gpu.as_ref().unwrap();
            gpu.set_deferred(true);
            gpu.load_target_tiled(&plan, &[])
                .map_err(|e| Fault::packet(0, e))?;
            let Entry {
                image: Image::Colour(mut r),
                ..
            } = self.residency.entries.remove(index)
            else {
                unreachable!()
            };
            r.aliases = aliases;
            r.colour_alias_count = r.aliases.len();
            self.resident = Some(r);
            self.resident_stats.hits += 1;
        } else {
            let spans = maps.read_segments(ctx, surface.base, surface.bytes as usize)?;
            if self.residency.entries.iter().any(|e| e.overlaps(&spans)) {
                self.materialize_residents("attachment_view_change", maps, backing)?;
            }
        }
        Ok(())
    }
    pub(super) fn restore_depth(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
        ctx: u32,
        d: &DrawState,
        surface: &opgpu_surface::resolve::Resolved,
        htile: Option<htile::Layout>,
        width: u32,
        height: u32,
    ) -> Result<(), DrawError> {
        if self.depth_resident.is_some() {
            return Ok(());
        }
        self.invalidate_cpu_residents(maps, backing)?;
        if self.residency.conflicts(&[]) {
            self.materialize_residents("attachment_overlap", maps, backing)?;
        }
        let read_base = u64::from(d.depth.target.unwrap().z_read_base) << 8;
        let stencil = if stencil_used(d) {
            Some((
                resolve_stencil(d)?,
                u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
            ))
        } else {
            None
        };
        let index = self.residency.entries.iter().position(|e| match &e.image {
            Image::Depth(r) => {
                // A read-only fast-clear LOAD never expands guest metadata.
                // Reload its raw planes so this draw interprets a clear using
                // the current DB_DEPTH_CLEAR, rather than an older native value.
                !(r.frame.htile.is_some() && !r.frame.write_depth)
                    && r.ctx == ctx
                    && r.read_base == read_base
                    && r.frame.surface == *surface
                    && r.frame.width == width
                    && r.frame.height == height
                    && r.frame
                        .htile
                        .as_ref()
                        .map_or(htile.is_none(), |h| h.reusable(htile))
                    && r.frame
                        .stencil
                        .as_ref()
                        .map(|s| (s.surface.clone(), s.read_base))
                        == stencil
            }
            _ => false,
        });
        if let Some(index) = index {
            let Entry {
                image: Image::Depth(mut r),
                ..
            } = self.residency.entries.remove(index)
            else {
                unreachable!()
            };
            r.frame.source = r.frame.result.map(opgpu_vulkan::SurfaceSource::Native);
            if let Some(h) = &mut r.frame.htile {
                h.clear = None;
            }
            self.depth_resident = Some(r);
            self.resident_stats.hits += 1;
        } else {
            let spans = depth_attachment_spans(
                maps,
                ctx,
                (read_base, surface.bytes as usize),
                stencil.as_ref().map(|(s, base)| (*base, s.bytes as usize)),
                htile.map(|h| (h.base, h.bytes)),
            )?;
            if self.residency.entries.iter().any(|e| e.overlaps(&spans)) {
                self.materialize_residents("depth_view_change", maps, backing)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct TextureSource {
    spans: Spans,
    token: opgpu_vulkan::SurfaceResult,
    offset: usize,
    bytes: usize,
}
fn canonical(spans: Spans) -> Spans {
    let mut out: Spans = Vec::new();
    for (id, off, n) in spans {
        if let Some(last) = out
            .last_mut()
            .filter(|last| last.0 == id && last.1 + last.2 as u64 == off)
        {
            last.2 += n;
        } else {
            out.push((id, off, n));
        }
    }
    out
}
impl DrawEngine {
    /// Only physical image reads can request an active native snapshot. Unknown
    /// layouts and CPU-special float admission keep their named host fallback.
    pub(super) fn snapshot_texture_sources(
        &mut self,
        maps: &Mappings,
        backing: &DrawBacking<'_, impl Backing>,
        ctx: u32,
        bindings: &std::collections::BTreeMap<usize, opgpu_gcn_spirv::image::Bindings>,
    ) -> Result<Option<Vec<TextureSource>>, Fault> {
        let resources = bindings
            .values()
            .flat_map(|b| &b.resources)
            .map(|r| {
                let range = r.surface().range();
                Ok((
                    maps.read_segments(ctx, range.start, (range.end - range.start) as usize)?,
                    r.descriptor().num_format() == 7,
                ))
            })
            .collect::<Result<Vec<_>, Fault>>()?;
        let reads = |spans: &Spans| resources.iter().any(|(r, _)| overlap(spans, r));
        let special = |spans: &Spans| {
            resources
                .iter()
                .any(|(r, float)| *float && overlap(spans, r))
        };
        let mut sources = Vec::new();
        if let Some(target) = self.resident.as_ref().filter(|r| r.dirty && r.colour) {
            let spans = maps.read_segments(
                target.ctx,
                target.surface.base,
                target.surface.bytes as usize,
            )?;
            if reads(&spans) {
                if !target.deferred
                    || !target.gpu_tiled
                    || special(&spans)
                    || target.baseline.is_empty()
                {
                    return Ok(None);
                }
                if !backing.baseline_unchanged(
                    maps,
                    target.ctx,
                    target.surface.base,
                    &target.baseline,
                )? {
                    return Ok(None);
                }
                let level = &target.surface.levels[0];
                let mut plan =
                    opgpu_vulkan::TransferPlan::new(level.layout, level.pitch, level.height, 1)
                        .map_err(|e| Fault::packet(0, e))?;
                plan.swap_rb = target.comp_swap == 0;
                let gpu = self.gpu.as_ref().unwrap();
                let token = gpu
                    .snapshot_target_tiled(&plan, &target.baseline)
                    .map_err(|e| Fault::packet(0, e))?;
                gpu.pin_surface(token).map_err(|e| Fault::packet(0, e))?;
                self.planning_sources.push(token);
                gpu.discard_surface(token);
                sources.push(TextureSource {
                    spans: canonical(spans),
                    token,
                    offset: 0,
                    bytes: target.baseline.len(),
                });
            }
        }
        if let Some(depth) = self.depth_resident.as_ref().filter(|r| r.dirty) {
            let f = &depth.frame;
            let mut planes = vec![(depth.read_base, f.tiled.as_slice())];
            if let Some(stencil) = &f.stencil {
                planes.push((stencil.read_base, stencil.tiled.as_slice()));
            }
            if let Some(htile) = &f.htile {
                planes.push((htile.layout.base, htile.baseline.as_slice()));
            }
            let spans = planes
                .iter()
                .map(|(va, bytes)| maps.read_segments(depth.ctx, *va, bytes.len()))
                .collect::<Result<Vec<_>, Fault>>()?;
            let writes = f.byte_plane_writes();
            if spans
                .iter()
                .zip(&writes)
                .any(|(s, written)| *written && reads(s))
            {
                if !f.gpu_tiled
                    || spans.iter().any(special)
                    || planes_overlap(&spans.iter().collect::<Vec<_>>())
                {
                    return Ok(None);
                }
                let mut baseline = Vec::new();
                for (va, bytes) in &planes {
                    if !backing.baseline_unchanged(maps, depth.ctx, *va, bytes)? {
                        return Ok(None);
                    }
                    baseline.extend_from_slice(bytes);
                }
                let mut plan = opgpu_vulkan::TransferPlan::depth_planes(
                    f.surface.levels[0].layout,
                    f.stencil.as_ref().map(|s| s.surface.levels[0].layout),
                    f.width,
                    f.height,
                )
                .map_err(|e| Fault::packet(0, e))?;
                plan.depth_clear = f.htile.as_ref().and_then(|h| h.clear);
                plan.htile_bytes = f.htile.as_ref().map_or(0, |h| h.layout.bytes);
                let format = if f.surface.format.element.bytes == 2 {
                    opgpu_vulkan::DepthFormat::D16
                } else if f.stencil.is_some() {
                    opgpu_vulkan::DepthFormat::D32S8
                } else {
                    opgpu_vulkan::DepthFormat::D32
                };
                let gpu = self.gpu.as_ref().unwrap();
                let token = gpu
                    .snapshot_depth_tiled(&plan, &baseline, format)
                    .map_err(|e| Fault::packet(0, e))?;
                gpu.pin_surface(token).map_err(|e| Fault::packet(0, e))?;
                self.planning_sources.push(token);
                gpu.discard_surface(token);
                let mut offset = 0;
                for ((spans, (_, bytes)), written) in spans.into_iter().zip(planes).zip(writes) {
                    if written {
                        sources.push(TextureSource {
                            spans: canonical(spans),
                            token,
                            offset,
                            bytes: bytes.len(),
                        });
                    }
                    offset += bytes.len();
                }
            }
        }
        Ok(Some(sources))
    }
    pub(super) fn resident_texture_sources(&self) -> Vec<TextureSource> {
        self.residency
            .entries
            .iter()
            .filter(|e| !planes_overlap(&e.checks.iter().map(|c| &c.spans).collect::<Vec<_>>()))
            .flat_map(|e| {
                e.byte_planes()
                    .map(|(c, offset)| TextureSource {
                        spans: canonical(c.spans.clone()),
                        token: e.token(),
                        offset,
                        bytes: c.bytes.len(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}
// Return a logical byte offset only when every physical span of the view is
// an ordered subrange of one immutable version. Different MAP fragmentation is
// irrelevant; reordered or mixed-version aliases need ordinary materialization.
fn contained_offset(source: &Spans, view: &Spans) -> Option<usize> {
    let &(first_id, first_offset, _) = view.first()?;
    let length: usize = view.iter().map(|s| s.2).sum();
    let mut logical = 0;
    for &(id, offset, len) in source {
        if id == first_id && first_offset >= offset && first_offset < offset + len as u64 {
            let candidate = logical + (first_offset - offset) as usize;
            let (mut skip, mut remaining) = (candidate, length);
            let mut slice = Vec::new();
            for &(id, offset, len) in source {
                if skip >= len {
                    skip -= len;
                    continue;
                }
                let n = (len - skip).min(remaining);
                if n != 0 {
                    slice.push((id, offset + skip as u64, n));
                }
                remaining -= n;
                skip = 0;
                if remaining == 0 {
                    break;
                }
            }
            if remaining == 0 && canonical(slice) == *view {
                return Some(candidate);
            }
        }
        logical += len;
    }
    None
}
fn unique_source<'a>(
    sources: impl Iterator<Item = &'a Spans>,
    view: &Spans,
) -> Option<(usize, usize)> {
    let mut matching = sources
        .enumerate()
        .filter(|(_, source)| overlap(source, view));
    let (index, source) = matching.next()?;
    // Even a partial overlap with another source makes the physical byte
    // authority ambiguous. Let the existing feedback path publish and retry.
    if matching.next().is_some() || planes_overlap(&[source]) {
        return None;
    }
    Some((index, contained_offset(source, view)?))
}
pub(super) fn texture_data(
    sources: &[TextureSource],
    maps: &Mappings,
    ctx: u32,
    r: &opgpu_gcn_spirv::image::Resource,
    format: i32,
    gpu: &opgpu_vulkan::Vk,
) -> Option<std::sync::Arc<opgpu_vulkan::TextureData>> {
    let bytes = r.surface().levels[0].size as usize;
    let spans = canonical(maps.read_segments(ctx, r.surface().base, bytes).ok()?);
    let (index, relative) = unique_source(sources.iter().map(|s| &s.spans), &spans)?;
    let source = &sources[index];
    if relative.checked_add(bytes)? > source.bytes {
        return None;
    }
    let source_offset = source.offset + relative;
    // Float-special admission uses a private snapshot, never stale guest RAM.
    let raw = if r.descriptor().num_format() == 7 {
        let output = gpu.read_surface(source.token).ok()?;
        output[source_offset..source_offset + bytes].to_vec()
    } else {
        Vec::new()
    };
    let mut data = crate::native_textures::gpu_texture_data(r, format, &raw, None).ok()?;
    std::sync::Arc::get_mut(&mut data)?.tiled.as_mut()?.retained =
        Some((source.token, source_offset));
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, PageImages, GPU_READ, GPU_WRITE};
    #[test]
    fn colour_restore_preparation_fault_keeps_the_completed_entry_owned() {
        for bad_extent in [true, false] {
            let mut r = super::super::host_tests::resident_fixture(1);
            r.deferred = true;
            r.gpu_tiled = true;
            let mut maps = Mappings::default();
            let mut pages = PageImages::default();
            maps.create(r.ctx).unwrap();
            maps.map(
                r.ctx,
                Map {
                    va: r.surface.base,
                    size: r.baseline.len() as u64,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset: 0,
                },
            )
            .unwrap();
            pages.insert(3, 0, r.baseline.clone()).unwrap();
            let check = Check::new(&maps, r.ctx, r.surface.base, &r.baseline).unwrap();
            if bad_extent {
                r.surface.levels[0].pitch = 0;
            } else {
                // The baseline is still readable, but the complete alias view
                // cannot be resolved. Both failures precede any GPU LOAD.
                r.surface.bytes += 4096;
            }
            let ctx = r.ctx;
            let surface = r.surface.clone();
            let mut engine = DrawEngine::default();
            engine.residency.entries.push(Entry {
                version: 17,
                image: Image::Colour(r),
                checks: vec![check],
            });
            assert!(engine
                .restore_colour(&maps, &mut pages, ctx, &surface, 1, true)
                .is_err());
            assert!(engine.gpu.is_none());
            assert!(engine.resident.is_none());
            assert_eq!(engine.residency.entries.len(), 1);
            let entry = &engine.residency.entries[0];
            assert_eq!(entry.version, 17);
            assert!(entry.checks[0]
                .unchanged(&maps, &DrawBacking::new(&mut pages, vec![], vec![]))
                .unwrap());
            assert!(matches!(&entry.image, Image::Colour(r) if r.surface == surface));
        }
    }
    fn memory() -> (Mappings, PageImages) {
        let mut maps = Mappings::default();
        let mut pages = PageImages::default();
        for ctx in [1, 2] {
            maps.create(ctx).unwrap();
            maps.map(
                ctx,
                Map {
                    va: 0x4000 * u64::from(ctx),
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset: 0,
                },
            )
            .unwrap();
        }
        pages.insert(3, 0, vec![17; 4096]).unwrap();
        (maps, pages)
    }
    #[test]
    fn retained_plane_conflicts_use_physical_bytes_across_contexts_and_fragments() {
        let (mut maps, _) = memory();
        for (va, offset, size) in [(0xc000, 0, 64), (0xc040, 64, 192)] {
            maps.map(
                2,
                Map {
                    va,
                    size,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset: offset,
                },
            )
            .unwrap();
        }
        let original = maps.read_segments(1, 0x4000, 128).unwrap();
        let alias = maps.read_segments(2, 0xc040, 128).unwrap();
        assert!(planes_overlap(&[&original, &alias]));
        assert!(!planes_overlap(&[&original, &vec![(3, 128, 32)]]));
        assert!(!planes_overlap(&[&original, &vec![(4, 0, 128)]]));
        // Each position represents an attachment plane, including read-only Z,
        // S8 and HTILE. Check every pair, not just colour against primary Z.
        for a in 0..4 {
            for b in a + 1..4 {
                let mut planes: Vec<_> = (0..4).map(|i| vec![(3, 512 + i * 256, 128)]).collect();
                planes[a] = original.clone();
                planes[b] = alias.clone();
                assert!(planes_overlap(&planes.iter().collect::<Vec<_>>()));
                let mut store = Store::default();
                store.entries.push(Entry {
                    version: 1,
                    image: Image::Colour(super::super::host_tests::resident_fixture(1)),
                    checks: vec![Check::new(&maps, 1, 0x4000, &[17; 128]).unwrap()],
                });
                assert!(store.conflicts(&planes[b..=b]));
                assert!(!store.conflicts(&[vec![(3, 128, 64)]]));
                // An already-conflicting cache cannot become reusable just
                // because the incoming draw happens to be disjoint.
                store.entries.push(Entry {
                    version: 2,
                    image: Image::Colour(super::super::host_tests::resident_fixture(1)),
                    checks: vec![Check::new(&maps, 2, 0xc000, &[17; 256]).unwrap()],
                });
                assert!(store.conflicts(&[vec![(9, 0, 64)]]));
            }
        }
    }
    #[test]
    fn duplicate_spans_within_one_plane_cannot_be_retained_or_forwarded() {
        let (mut maps, _) = memory();
        maps.map(
            1,
            Map {
                va: 0x5000,
                size: 4096,
                attr: GPU_READ | GPU_WRITE,
                backing: 3,
                backing_offset: 2048,
            },
        )
        .unwrap();
        let spans = maps.read_segments(1, 0x4000, 8192).unwrap();
        assert!(planes_overlap(&[&spans]));
        assert!(Store::default().conflicts(std::slice::from_ref(&spans)));
        assert_eq!(
            unique_source([&spans].into_iter(), &vec![(3, 2048, 64)]),
            None
        );
        let mut engine = DrawEngine::default();
        engine.residency.entries.push(Entry {
            version: 1,
            image: Image::Colour(super::super::host_tests::resident_fixture(1)),
            checks: vec![Check::new(&maps, 1, 0x4000, &[17; 8192]).unwrap()],
        });
        assert!(engine.resident_texture_sources().is_empty());
        assert!(!planes_overlap(&[&vec![(3, 0, 4096), (3, 4096, 4096)]]));
    }
    #[test]
    fn cpu_byte_merge_preserves_other_native_bytes_and_whole_htile_words() {
        let baseline = [17; 8];
        let current = [17, 99, 17, 17, 17, 17, 17, 17];
        let mut output = [42; 8];
        merge_cpu_bytes(&mut output, &baseline, &current, false);
        assert_eq!(output, [42, 99, 42, 42, 42, 42, 42, 42]);
        merge_cpu_bytes(&mut output, &baseline, &current, true);
        assert_eq!(output, [17, 99, 17, 17, 42, 42, 42, 42]);
    }
    #[test]
    fn texture_forwarding_requires_one_physical_authority_for_the_whole_view() {
        let view = canonical(vec![(7, 64, 32), (7, 96, 32)]);
        let source = vec![(7, 0, 256)];
        let disjoint = vec![(7, 256, 64)];
        let partial = vec![(7, 112, 64)];
        assert_eq!(
            unique_source([&source, &disjoint].into_iter(), &view),
            Some((0, 64))
        );
        assert_eq!(unique_source([&source, &source].into_iter(), &view), None);
        assert_eq!(unique_source([&source, &partial].into_iter(), &view), None);
        assert_eq!(unique_source([&partial, &source].into_iter(), &view), None);
        assert_eq!(unique_source([&partial].into_iter(), &view), None);
    }
    #[test]
    fn incoming_and_active_overlap_guards_include_readonly_z_stencil_and_htile() {
        let (mut maps, _) = memory();
        let mut d = state::derive(
            &opgpu_pm4::ShadowRegs::new(),
            &PacketState::default(),
            DrawPacket {
                kind: DrawKind::Auto,
                count: 3,
                initiator: 2,
                predicate: false,
            },
        );
        d.depth.depth_control = 0x00700773;
        d.depth.target = Some(state::DepthTarget {
            z_info: 3 | (2 << 20) | (1 << 29),
            stencil_info: 1 | (5 << 20) | (1 << 29),
            depth_info: 0xc20,
            z_read_base: 0x40,
            z_write_base: 0x40,
            stencil_read_base: 0x100,
            stencil_write_base: 0x100,
            size: 7 | (7 << 11),
            slice: 63,
            view: 0,
            htile_base: 0x200,
        });
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::DB_HTILE_SURFACE, [0]).unwrap();
        regs.write(reg::DB_DEPTH_CLEAR, [0.75f32.to_bits()])
            .unwrap();
        let layout = htile::Layout::resolve(&regs, &d).ok().flatten().unwrap();
        let stencil = resolve_stencil(&d).ok().unwrap();
        for (va, bytes, backing) in [
            (stencil.base, stencil.bytes, 4),
            (layout.base, layout.bytes as u64, 5),
        ] {
            maps.map(
                1,
                Map {
                    va,
                    size: bytes,
                    backing,
                    backing_offset: 0,
                    attr: GPU_READ | GPU_WRITE,
                },
            )
            .unwrap();
        }
        let mut z = super::super::host_tests::resident_fixture(1).surface;
        z.bytes = 256;
        let mut colour = super::super::host_tests::resident_fixture(1);
        colour.ctx = 1;
        colour.surface.base = 0x30000;
        colour.surface.bytes = 64;
        let mut engine = DrawEngine::default();
        engine.resident = Some(colour);
        engine.depth_resident = Some(ResidentDepth {
            ctx: 1,
            read_base: 0x4000,
            versions: vec![],
            revision: None,
            aliases: vec![],
            dirty: true,
            frame: DepthFrame {
                surface: z.clone(),
                stencil: Some(StencilFrame {
                    read_base: stencil.base,
                    tiled: vec![7; stencil.bytes as usize],
                    surface: stencil,
                }),
                htile: Some(htile::Frame {
                    layout,
                    clear: None,
                    baseline: vec![0; layout.bytes],
                    expanded: true,
                }),
                write_depth: false,
                write_stencil: false,
                source: None,
                plane_sources: Vec::new(),
                result: None,
                gpu_tiled: true,
                tiled: vec![0; 256],
                pixels: vec![],
                width: 8,
                height: 8,
            },
        });
        for backing in [3, 4, 5, 6] {
            maps.map(
                1,
                Map {
                    va: 0x30000,
                    size: 64,
                    backing,
                    backing_offset: 0,
                    attr: GPU_READ | GPU_WRITE,
                },
            )
            .unwrap();
            assert_eq!(
                engine.attachment_versions_overlap(&maps).unwrap(),
                backing != 6
            );
            assert_eq!(
                attachment_loads_overlap(
                    &maps,
                    1,
                    engine.resident.as_ref().map(|r| &r.surface),
                    Some(&z),
                    &d,
                    Some(layout)
                )
                .ok()
                .unwrap(),
                backing != 6
            );
            maps.unmap(1, 0x30000, 64).unwrap();
        }
    }
    #[test]
    fn texture_byte_authority_masks_planes_without_shifting_stencil_offsets() {
        let (maps, _) = memory();
        for (z_write, stencil_write, expected) in [
            (false, false, vec![]),
            (false, true, vec![(0x4100, 256)]),
            (true, false, vec![(0x4000, 0)]),
            (true, true, vec![(0x4000, 0), (0x4100, 256)]),
        ] {
            let mut surface = super::super::host_tests::resident_fixture(1).surface;
            surface.bytes = 256;
            let mut stencil_surface = surface.clone();
            stencil_surface.bytes = 64;
            let entry = Entry {
                version: 1,
                image: Image::Depth(ResidentDepth {
                    ctx: 1,
                    read_base: 0x4000,
                    versions: vec![],
                    revision: None,
                    aliases: vec![],
                    dirty: true,
                    frame: DepthFrame {
                        htile: None,
                        stencil: Some(StencilFrame {
                            surface: stencil_surface,
                            read_base: 0x4100,
                            tiled: vec![7; 64],
                        }),
                        write_depth: z_write,
                        write_stencil: stencil_write,
                        source: None,
                        plane_sources: Vec::new(),
                        result: None,
                        gpu_tiled: true,
                        surface,
                        tiled: 0.25f32.to_le_bytes().repeat(64),
                        // Logical native input differs from raw Z, as with HTILE.
                        pixels: 0.75f32.to_le_bytes().repeat(64),
                        width: 8,
                        height: 8,
                    },
                }),
                checks: vec![
                    Check::new(&maps, 1, 0x4000, &[0; 256]).unwrap(),
                    Check::new(&maps, 1, 0x4100, &[7; 64]).unwrap(),
                ],
            };
            assert_eq!(
                entry
                    .byte_planes()
                    .map(|(c, at)| (c.va, at))
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                entry.byte_overlaps(&maps.read_segments(1, 0x4000, 4).unwrap()),
                z_write
            );
            assert_eq!(
                entry.byte_overlaps(&maps.read_segments(1, 0x4100, 4).unwrap()),
                stencil_write
            );
            let entry = if !z_write && !stencil_write {
                let mut engine = DrawEngine::default();
                engine.residency.entries.push(entry);
                // No native token is needed for unchanged guest bytes.
                assert!(engine.resident_texture_sources().is_empty());
                engine.residency.entries.pop().unwrap()
            } else {
                entry
            };
            let Image::Depth(depth) = entry.image else {
                unreachable!()
            };
            let mut engine = DrawEngine::default();
            engine.depth_resident = Some(depth);
            let mut colour = super::super::host_tests::resident_fixture(1);
            colour.ctx = 2;
            colour.surface.bytes = 64;
            colour.surface.base = 0x8080; // aliases read-only or writable Z
            engine.resident = Some(colour);
            assert!(engine.attachment_versions_overlap(&maps).unwrap());
            engine.resident.as_mut().unwrap().surface.base = 0x8100; // S8
            assert!(engine.attachment_versions_overlap(&maps).unwrap());
            engine.resident.as_mut().unwrap().surface.base = 0x8140; // adjacent
            assert!(!engine.attachment_versions_overlap(&maps).unwrap());
        }
    }
    #[test]
    fn resident_freshness_observes_cpu_stores_through_another_context() {
        let (maps, mut pages) = memory();
        let check = Check::new(&maps, 1, 0x4000, &[17; 4096]).unwrap();
        assert!(check
            .unchanged(&maps, &DrawBacking::new(&mut pages, vec![], vec![]))
            .unwrap());
        maps.write(&mut pages, 2, 0x8000 + 31, &[99]).unwrap();
        assert!(!check
            .unchanged(&maps, &DrawBacking::new(&mut pages, vec![], vec![]))
            .unwrap());
    }
    #[test]
    fn resident_baseline_comparison_is_boolean_only_under_pending_publication() {
        let (maps, mut pages) = memory();
        let check = Check::new(&maps, 1, 0x4000, &[17; 4096]).unwrap();
        let mut guarded = DrawBacking::new(&mut pages, vec![(3, 0, 4096)], vec![(3, 0, 4096)]);
        assert!(check.unchanged(&maps, &guarded).is_err());
        assert_eq!(guarded.blocked_consumer(), "baseline_in_flight");
        guarded.reset(vec![(3, 0, 4096)], vec![]);
        assert!(check.unchanged(&maps, &guarded).unwrap());
        assert!(!guarded.blocked());
        maps.write(guarded.inner, 2, 0x8000 + 31, &[99]).unwrap();
        assert!(!check.unchanged(&maps, &guarded).unwrap());
        assert!(!guarded.blocked(), "baseline checks must not publish");
        let mut bytes = [0x5a; 4];
        assert!(maps.read(&guarded, 2, 0x8000, &mut bytes).is_err());
        assert_eq!(bytes, [0x5a; 4]);
        assert!(guarded.blocked(), "draw inputs require publication");
    }
    #[test]
    fn resident_identity_rejects_same_bytes_at_a_replaced_mapping() {
        let (mut maps, mut pages) = memory();
        let check = Check::new(&maps, 1, 0x4000, &[17; 4096]).unwrap();
        maps.unmap(1, 0x4000, 4096).unwrap();
        maps.map(
            1,
            Map {
                va: 0x4000,
                size: 4096,
                attr: GPU_READ | GPU_WRITE,
                backing: 4,
                backing_offset: 0,
            },
        )
        .unwrap();
        pages.insert(4, 0, vec![17; 4096]).unwrap();
        assert!(!check
            .unchanged(&maps, &DrawBacking::new(&mut pages, vec![], vec![]))
            .unwrap());
    }
    #[test]
    fn resident_retirement_preserves_other_context_versions_and_order() {
        let a = super::super::host_tests::resident_fixture(1);
        let mut b = super::super::host_tests::resident_fixture(1);
        let c = super::super::host_tests::resident_fixture(1);
        b.ctx = 9;
        let mut store = Store {
            entries: vec![
                Entry {
                    version: 1,
                    image: Image::Colour(a),
                    checks: vec![],
                },
                Entry {
                    version: 2,
                    image: Image::Colour(b),
                    checks: vec![],
                },
                Entry {
                    version: 3,
                    image: Image::Colour(c),
                    checks: vec![],
                },
            ],
        };
        let retired = store.retire_context(2);
        assert_eq!(
            retired.iter().map(|e| e.version).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(
            store.entries.iter().map(|e| e.version).collect::<Vec<_>>(),
            [2]
        );
        assert!(store.retire_context(2).is_empty());
        assert_eq!(store.retire_context(9).len(), 1);
        assert!(store.entries.is_empty());
    }
    #[test]
    fn resident_aliases_cross_contexts_and_partial_mapping_fragments() {
        let (mut maps, _) = memory();
        maps.map(
            2,
            Map {
                va: 0xc000,
                size: 4096,
                attr: GPU_READ,
                backing: 3,
                backing_offset: 0,
            },
        )
        .unwrap();
        let mut target = super::super::host_tests::resident_fixture(1);
        // Check identifies the LOAD; pending ownership identifies the actual
        // publication destination. This fixture uses the same physical bytes.
        target.ctx = 1;
        target.surface.base = 0x4000 + 64;
        target.surface.bytes = 128;
        let check = Check::new(&maps, 1, 0x4000 + 64, &[17; 128]).unwrap();
        let mut engine = DrawEngine {
            mode: GpuMode::Resident,
            ..Default::default()
        };
        engine.residency.entries.push(Entry {
            version: 1,
            image: Image::Colour(target),
            checks: vec![check],
        });
        assert!(engine.needs_memory_read(&maps, 2, 0xc000 + 80, 4));
        assert!(!engine.needs_memory_read(&maps, 2, 0xc000 + 512, 4));
        maps.map(
            2,
            Map {
                va: 0xd000,
                size: 4096,
                attr: GPU_WRITE,
                backing: 3,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert!(engine.needs_memory_write(&maps, 2, 0xd000 + 80, 4));
        assert!(!engine.needs_memory_write(&maps, 2, 0xd000 + 512, 4));
        let aliases = engine.resident_aliases(&maps, 2);
        assert!(aliases.contains(&(0x8040, 0x80c0)));
        assert!(aliases.contains(&(0xc040, 0xc0c0)));
    }
    #[test]
    fn native_texture_subviews_preserve_physical_order_across_fragments() {
        let source = vec![(7, 4096, 4096), (9, 8192, 4096)];
        assert_eq!(
            contained_offset(&source, &vec![(7, 6144, 2048), (9, 8192, 1024)]),
            Some(2048)
        );
        assert_eq!(
            contained_offset(&source, &vec![(9, 8320, 32)]),
            Some(4096 + 128)
        );
        assert_eq!(
            contained_offset(&source, &vec![(7, 6144, 2048), (9, 8193, 1024)]),
            None
        );
        assert_eq!(
            contained_offset(&source, &vec![(9, 8192, 4096), (7, 4096, 4096)]),
            None
        );
    }
    #[test]
    fn incompatible_depth_load_checks_stencil_and_htile_aliases_in_every_context() {
        let (mut maps, _) = memory();
        // Incoming Z_B is disjoint from every retained plane.
        maps.map(
            2,
            Map {
                va: 0xc000,
                size: 4096,
                attr: GPU_READ | GPU_WRITE,
                backing: 4,
                backing_offset: 0,
            },
        )
        .unwrap();
        // The old version belongs to context 1; context 2 sees its stencil or
        // metadata through a different VA. Neither case overlaps incoming Z.
        for plane in ["stencil", "htile"] {
            let entry = Entry {
                version: 1,
                image: Image::Colour(super::super::host_tests::resident_fixture(1)),
                checks: vec![Check::new(&maps, 1, 0x4040, &[17; 128]).unwrap()],
            };
            let z = depth_attachment_spans(&maps, 2, (0xc000, 256), None, None).unwrap();
            assert!(!entry.overlaps(&z), "{plane}: Z must be disjoint");
            let planes = depth_attachment_spans(
                &maps,
                2,
                (0xc000, 256),
                (plane == "stencil").then_some((0x8040, 128)),
                (plane == "htile").then_some((0x8040, 128)),
            )
            .unwrap();
            assert!(
                entry.overlaps(&planes),
                "{plane}: must materialize before LOAD"
            );
            let adjacent = depth_attachment_spans(
                &maps,
                2,
                (0xc000, 256),
                (plane == "stencil").then_some((0x80c0, 128)),
                (plane == "htile").then_some((0x80c0, 128)),
            )
            .unwrap();
            assert!(
                !entry.overlaps(&adjacent),
                "{plane}: adjacent bytes do not alias"
            );
        }
        assert!(
            depth_attachment_spans(&maps, 2, (0xc000, 256), Some((0x10000, 128)), None).is_err()
        );
    }
    #[test]
    fn resident_policy_keeps_eager_consumers_and_faithful_default_explicit() {
        for reason in [
            "guest_label",
            "eop_label",
            "submit_completion",
            "attachment_switch",
            "acquire_mem",
        ] {
            assert!(lazy_boundary(reason));
        }
        for reason in [
            "flip_scanout",
            "byte_capture",
            "dma_data",
            "shader_feedback",
            "command_dependency",
            "mapping_change",
            "wait_reg_mem",
        ] {
            assert!(!lazy_boundary(reason));
        }
        let a = ResidentStats::default();
        let b = ResidentStats {
            hits: 3,
            publications_avoided: 2,
            materializations: BTreeMap::from([("dma_data", 1)]),
            ..Default::default()
        };
        let fields = b.fields_since(&a);
        assert!(fields.contains("resident_hits=3"));
        assert!(fields.contains("dma_data"));
    }
}
