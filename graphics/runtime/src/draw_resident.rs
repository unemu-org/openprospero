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
    pub cross_submit_reuses: u64,
    pub cross_submit_refusals: BTreeMap<&'static str, u64>,
    pub cross_submit_load_bytes_avoided: u64,
    pub native_depth_reattachments: u64,
    pub htile_joins_avoided: u64,
    pub htile_join_fallbacks: BTreeMap<&'static str, u64>,
    pub depth_retained: u64,
    pub depth_refused: BTreeMap<&'static str, u64>,
    pub depth_released: BTreeMap<&'static str, u64>,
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
        let htile_fallbacks: BTreeMap<_, _> = self
            .htile_join_fallbacks
            .iter()
            .filter_map(|(&reason, &count)| {
                let delta = count
                    - before
                        .htile_join_fallbacks
                        .get(reason)
                        .copied()
                        .unwrap_or(0);
                (delta != 0).then_some((reason, delta))
            })
            .collect();
        let delta = |now: &BTreeMap<&'static str, u64>,
                     old: &BTreeMap<&'static str, u64>|
         -> BTreeMap<_, _> {
            now.iter()
                .filter_map(|(&r, &n)| {
                    let n = n - old.get(r).copied().unwrap_or(0);
                    (n != 0).then_some((r, n))
                })
                .collect()
        };
        let cross_refused = delta(&self.cross_submit_refusals, &before.cross_submit_refusals);
        let refused = delta(&self.depth_refused, &before.depth_refused);
        let released = delta(&self.depth_released, &before.depth_released);
        format!("cross_submit_reuses={} cross_submit_refusals={cross_refused:?} cross_submit_load_bytes_avoided={} resident_hits={} native_depth_reattachments={} htile_joins_avoided={} publications_avoided={} materializations={reasons:?} resident_bytes={} resident_evictions={} resident_invalidations={} resident_versions={} htile_join_fallbacks={htile_fallbacks:?} depth_retained={} depth_refused={refused:?} depth_released={released:?}", self.cross_submit_reuses-before.cross_submit_reuses, self.cross_submit_load_bytes_avoided-before.cross_submit_load_bytes_avoided, self.hits-before.hits, self.native_depth_reattachments-before.native_depth_reattachments, self.htile_joins_avoided-before.htile_joins_avoided, self.publications_avoided-before.publications_avoided, self.bytes, self.evictions-before.evictions, self.invalidations-before.invalidations, self.versions-before.versions, self.depth_retained-before.depth_retained)
    }
}
// Counts native allocation requirements, private LOAD baselines and any private
// guest-layout conversions, across every context. Active draw scratch is separate.
const RESIDENT_BUDGET: u64 = opgpu_vulkan::NATIVE_RESIDENCY_LIMIT;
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
    attachments_overlap(maps, ctx, colour.as_slice(), depth, d, htile)
}
/// Whether any two attachment planes (every colour target, Z, stencil and
/// HTILE) share physical bytes. Used for multiple render targets as well.
pub(super) fn attachments_overlap(
    maps: &Mappings,
    ctx: u32,
    colours: &[&opgpu_surface::resolve::Resolved],
    depth: Option<&opgpu_surface::resolve::Resolved>,
    d: &DrawState,
    htile: Option<htile::Layout>,
) -> Result<bool, DrawError> {
    let planes = attachment_spans(maps, ctx, colours, depth, d, htile)?;
    Ok(planes_overlap(&planes.iter().collect::<Vec<_>>()))
}
/// Whether a metadata range (`(va, bytes)`, e.g. a CMASK) shares physical
/// bytes with an attachment plane (colour, Z, stencil, HTILE), with another
/// metadata range, or with itself through aliased mappings.
pub(super) fn metadata_overlaps(
    maps: &Mappings,
    ctx: u32,
    colours: &[&opgpu_surface::resolve::Resolved],
    depth: Option<&opgpu_surface::resolve::Resolved>,
    d: &DrawState,
    htile: Option<htile::Layout>,
    metadata: &[(u64, usize)],
) -> Result<bool, DrawError> {
    let planes = attachment_spans(maps, ctx, colours, depth, d, htile)?;
    let mut ranges = Vec::with_capacity(metadata.len());
    for &(va, bytes) in metadata {
        ranges.push(maps.read_segments(ctx, va, bytes)?);
    }
    Ok(ranges.iter().enumerate().any(|(i, m)| {
        planes_overlap(&[m])
            || planes.iter().any(|p| overlap(m, p))
            || ranges[i + 1..].iter().any(|n| overlap(m, n))
    }))
}
fn attachment_spans(
    maps: &Mappings,
    ctx: u32,
    colours: &[&opgpu_surface::resolve::Resolved],
    depth: Option<&opgpu_surface::resolve::Resolved>,
    d: &DrawState,
    htile: Option<htile::Layout>,
) -> Result<Vec<Spans>, DrawError> {
    let mut planes = Vec::new();
    for c in colours {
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
    Ok(planes)
}
enum Image {
    Colour(Resident),
    Depth(ResidentDepth),
}
struct Entry {
    version: u64,
    image: Image,
    checks: Vec<Check>,
    host_charge: Option<opgpu_vulkan::ResidencyReservation>,
}
impl Entry {
    fn private_bytes(&self) -> u64 {
        let checks: usize = self.checks.iter().map(|c| c.bytes.capacity()).sum();
        checks as u64
            + match &self.image {
                Image::Colour(r) => (r.baseline.capacity() + r.baseline_pixels.capacity()) as u64,
                Image::Depth(r) => depth_private_bytes(&r.frame),
            }
    }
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
    published_colour: Vec<PublishedColour>,
    depths: Vec<PlannedDepth>,
    depth_rejections: Vec<(DepthKey, &'static str)>,
    // Completed eager publications, oldest use first. Each owns one native pin.
    cross_submit: Vec<PublishedGeneration>,
}
// An eager producer. Intervals own speculative versions; cross_submit pins only
// versions whose status and publication have completed successfully.
#[derive(Clone)]
struct PublishedColour {
    input: ColourInput,
    output: opgpu_vulkan::SurfaceResult,
}
#[derive(Clone)]
struct ColourInput {
    target: Resident,
    table: std::sync::Arc<Vec<crate::Map>>,
    spans: Spans,
}

pub(super) fn colour_input_unchanged(
    target: &Resident,
    maps: &Mappings,
    backing: &impl Backing,
) -> Result<bool, Fault> {
    let spans = maps.read_segments(
        target.ctx,
        target.surface.base,
        target.surface.bytes as usize,
    )?;
    Ok(target
        .input_epoch
        .is_some_and(|epoch| backing.gpu_input_unchanged(epoch, &spans) == Some(true)))
}
// Attachment switches can sample the old target. Completion boundaries also
// offer an eager native version; every offer still requires the input proof.
pub(super) fn colour_retention_boundary(
    reason: &str,
    target: &Resident,
    depth_writes: &Spans,
    maps: &Mappings,
    backing: &impl Backing,
) -> Result<bool, Fault> {
    if matches!(
        reason,
        "acquire_mem"
            | "surface_sync"
            | "pfp_sync_me"
            | "eop_without_label"
            | "depth_switch_or_cpu_change"
            | "attachment_switch"
            | "eop_label"
            | "guest_label"
            | "submit_completion"
    ) {
        colour_output_retainable(target, depth_writes, maps, backing)
    } else {
        Ok(false)
    }
}

pub(super) fn colour_output_retainable(
    target: &Resident,
    depth_writes: &Spans,
    maps: &Mappings,
    backing: &impl Backing,
) -> Result<bool, Fault> {
    let colour = maps.read_segments(
        target.ctx,
        target.surface.base,
        target.surface.bytes as usize,
    )?;
    // DB publishes first. Colour's CPU-wins merge preserves aliased DB bytes,
    // so the published RAM may differ from the native colour output even when
    // this runtime's GPU writes leave the external-writer epoch unchanged.
    Ok(!overlap(&colour, depth_writes) && colour_input_unchanged(target, maps, backing)?)
}
impl ColourInput {
    fn sampleable(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        view: &Spans,
    ) -> Option<bool> {
        Some(
            self.target.ctx == ctx
                && self.table == maps.shared_entries(ctx).ok()?
                && contained_offset(&self.spans, view) == Some(0)
                && !planes_overlap(&[&self.spans])
                && colour_input_unchanged(&self.target, maps, backing).ok()?,
        )
    }

    fn reusable(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        surface: &opgpu_surface::resolve::Resolved,
        swap: u32,
    ) -> Result<bool, Fault> {
        Ok(self.target.reusable(ctx, surface, swap, true, true)
            && self.table == maps.shared_entries(ctx)?
            && self.spans == maps.read_segments(ctx, surface.base, surface.bytes as usize)?
            && colour_input_unchanged(&self.target, maps, backing)?)
    }
}
impl Store {
    pub(super) fn published_texture_data(
        &self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &opgpu_gcn_spirv::image::Resource,
        format: i32,
        gpu: &opgpu_vulkan::Vk,
    ) -> Option<std::sync::Arc<opgpu_vulkan::TextureData>> {
        let spans = canonical(
            maps.read_segments(ctx, r.surface().base, r.surface().levels[0].size as usize)
                .ok()?,
        );
        let (index, offset) =
            unique_source(self.published_colour.iter().map(|c| &c.input.spans), &spans)?;
        let source = &self.published_colour[index];
        // Cross-submit retention only accelerates attachment LOADs. Sampling
        // keeps the existing submit-local producer policy and epoch proof.
        if self.cross_submit.iter().any(|p| p.token == source.output) {
            return None;
        }
        if offset != 0 || source.input.sampleable(maps, backing, ctx, &spans) != Some(true) {
            return None;
        }
        // Float-special validation is deliberately left to the upload path.
        if r.descriptor().num_format() == 7 {
            return None;
        }
        let mut data = crate::native_textures::gpu_texture_data(r, format, &[], None).ok()?;
        let tiled = std::sync::Arc::get_mut(&mut data)?.tiled.as_mut()?;
        if !gpu.native_texture_compatible(source.output, &tiled.plan, format) {
            return None;
        }
        tiled.native = true;
        tiled.retained = Some((source.output, 0));
        Some(data)
    }
}
impl Store {
    pub(super) fn clear_published_colour(&mut self) {
        self.published_colour.clear();
    }
    pub(super) fn index_published_colour(
        &mut self,
        target: &Resident,
        output: Option<opgpu_vulkan::SurfaceResult>,
        writes: &Spans,
        depth_writes: &Spans,
        maps: &Mappings,
        backing: &impl Backing,
    ) -> Result<(), Fault> {
        self.published_colour
            .retain(|c| !overlap(&c.input.spans, writes));
        if let Some(output) = output.filter(|_| target.colour && target.imported.is_some()) {
            if self.published_colour.len() < 64
                && colour_output_retainable(target, depth_writes, maps, backing)?
            {
                self.published_colour.push(PublishedColour {
                    input: ColourInput {
                        target: target.clone(),
                        table: maps.shared_entries(target.ctx)?,
                        spans: maps.read_segments(
                            target.ctx,
                            target.surface.base,
                            target.surface.bytes as usize,
                        )?,
                    },
                    output,
                });
            }
        }
        Ok(())
    }
}
// RAM generations include every producer, unlike submit-local input epochs.
// Capture only after publication/status resolution and after all GPU leases end.
struct PublishedGeneration {
    token: opgpu_vulkan::SurfaceResult,
    proof: RamGeneration,
}
struct RamGeneration {
    spans: Spans,
    generations: Vec<u64>,
}
impl RamGeneration {
    fn capture(spans: Spans, backing: &impl Backing) -> Option<Self> {
        if spans.is_empty() {
            return None;
        }
        let generations = spans
            .iter()
            .map(|&(id, off, len)| backing.generation(id, off, len).ok().flatten())
            .collect::<Option<Vec<_>>>()?;
        Some(Self { spans, generations })
    }
    fn capture_published(
        spans: Spans,
        backing: &impl Backing,
        producer_unchanged: impl FnOnce() -> bool,
    ) -> Option<Self> {
        // The producer check must follow generation capture: a host write
        // between them cannot certify pre-write pixels with post-write tokens.
        Self::capture(spans, backing).filter(|_| producer_unchanged())
    }
    fn refusal(&self, backing: &impl Backing) -> Option<&'static str> {
        for (&(id, off, len), &generation) in self.spans.iter().zip(&self.generations) {
            match backing.generation(id, off, len).ok().flatten() {
                None => return Some("unknown_generation"),
                Some(current) if current != generation => return Some("generation_changed"),
                _ => {}
            }
        }
        None
    }
    fn restore_epoch(&self, backing: &impl Backing) -> Result<(u64, u64), &'static str> {
        // Generation queries harvest pending CPU writes; epoch capture alone
        // deliberately does not. Validate once to make that capture available.
        if let Some(reason) = self.refusal(backing) {
            return Err(reason);
        }
        // Anchor the new producer before validation. A host write after a
        // generation was checked must revoke this epoch, not be acknowledged
        // by a later epoch capture for the unchanged native image/baseline.
        let epoch = backing
            .gpu_input_epoch(&self.spans)
            .ok_or("unknown_generation")?;
        match self.refusal(backing) {
            Some(reason) => Err(reason),
            None => Ok(epoch),
        }
    }
}
impl DrawEngine {
    fn cross_refused(&mut self, reason: &'static str) {
        *self
            .resident_stats
            .cross_submit_refusals
            .entry(reason)
            .or_default() += 1;
    }
    fn discard_cross_submit(&mut self, token: opgpu_vulkan::SurfaceResult, reason: &'static str) {
        self.cross_refused(reason);
        self.residency
            .published_colour
            .retain(|c| c.output != token);
        self.residency
            .depths
            .retain(|d| d.depth.frame.attachment != Some(token));
        self.prune_cross_submit();
    }
    fn cross_hit(&mut self, token: opgpu_vulkan::SurfaceResult) {
        let index = self
            .residency
            .cross_submit
            .iter()
            .position(|p| p.token == token)
            .unwrap();
        let proof = self.residency.cross_submit.remove(index);
        self.resident_stats.cross_submit_reuses += 1;
        self.resident_stats.cross_submit_load_bytes_avoided +=
            proof.proof.spans.iter().map(|s| s.2 as u64).sum::<u64>();
        self.residency.cross_submit.push(proof);
    }
    pub(super) fn prune_cross_submit(&mut self) {
        let mut removed = Vec::new();
        self.residency.cross_submit.retain(|p| {
            let live = self
                .residency
                .published_colour
                .iter()
                .any(|c| c.output == p.token)
                || self
                    .residency
                    .depths
                    .iter()
                    .any(|d| d.depth.frame.attachment == Some(p.token));
            if !live {
                removed.push(p.token);
            }
            live
        });
        if let Some(gpu) = &self.gpu {
            for token in removed {
                gpu.unpin_surface(token);
            }
        }
    }
    pub(super) fn evict_cross_submit(&mut self) -> bool {
        if self.residency.cross_submit.is_empty() {
            return false;
        }
        let proof = self.residency.cross_submit.remove(0);
        self.residency
            .published_colour
            .retain(|c| c.output != proof.token);
        self.residency
            .depths
            .retain(|d| d.depth.frame.attachment != Some(proof.token));
        if let Some(gpu) = &self.gpu {
            gpu.unpin_surface(proof.token);
        }
        self.resident_stats.evictions += 1;
        true
    }
    // A native image is byte-identical to eager publication only when no CPU
    // merge modified its output and no later attachment producer overlapped it.
    // The seal-time indices remove all overlapping runtime GPU producers.
    pub(super) fn retain_completed_attachments(&mut self, maps: &Mappings, backing: &impl Backing) {
        let colours = std::mem::take(&mut self.residency.published_colour);
        for colour in colours {
            if self
                .residency
                .cross_submit
                .iter()
                .any(|p| p.token == colour.output)
            {
                self.residency.published_colour.push(colour);
                continue;
            }
            let proof =
                RamGeneration::capture_published(colour.input.spans.clone(), backing, || {
                    colour_input_unchanged(&colour.input.target, maps, backing).unwrap_or(false)
                })
                .map(|proof| PublishedGeneration {
                    token: colour.output,
                    proof,
                });
            if let Some(proof) = proof {
                if self.gpu.as_ref().unwrap().pin_surface(proof.token).is_ok() {
                    self.residency.cross_submit.push(proof);
                    self.residency.published_colour.push(colour);
                    continue;
                }
            }
            self.cross_refused("publication_not_identical_or_unknown");
        }
        let depths = std::mem::take(&mut self.residency.depths);
        for depth in depths {
            // Retained LOAD uses the completed raw output. Native LOAD instead
            // copies the producer's original pre-draw baseline, so substituting
            // Native for HTILE/clear would change recovery and CPU-wins bytes.
            // Keep the ordinary RAM LOAD until that combination is supported.
            if depth.depth.frame.htile.is_some() {
                self.cross_refused("htile");
                continue;
            }
            let token = depth.depth.frame.attachment.unwrap();
            if self.residency.cross_submit.iter().any(|p| p.token == token) {
                self.residency.depths.push(depth);
                continue;
            }
            // Off/check mode cannot supply an input epoch. A generation sampled
            // after publication alone cannot certify the CPU-wins merge.
            let spans: Spans = depth.key.planes.iter().flatten().copied().collect();
            let proof = RamGeneration::capture_published(spans.clone(), backing, || {
                depth
                    .depth
                    .input_epoch
                    .is_some_and(|epoch| backing.gpu_input_unchanged(epoch, &spans) == Some(true))
            })
            .map(|proof| PublishedGeneration { token, proof });
            if let Some(proof) = proof {
                if self.gpu.as_ref().unwrap().pin_surface(token).is_ok() {
                    self.residency.cross_submit.push(proof);
                    self.residency.depths.push(depth);
                    continue;
                }
            }
            self.cross_refused("publication_not_identical_or_unknown");
        }
        self.prune_cross_submit();
    }
}
impl DrawEngine {
    pub(super) fn restore_published_colour(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        surface: &opgpu_surface::resolve::Resolved,
        swap: Option<u32>,
    ) -> Result<(), Fault> {
        let Some(swap) = swap.filter(|_| self.resident.is_none()) else {
            return Ok(());
        };
        let Some(cached) = self
            .residency
            .published_colour
            .iter()
            .find(|c| c.input.target.reusable(ctx, surface, swap, true, true))
            .cloned()
        else {
            return Ok(());
        };
        let cross = self
            .residency
            .cross_submit
            .iter()
            .find(|p| p.token == cached.output);
        let cross_submit = cross.is_some();
        let mut input_epoch = cached.input.target.input_epoch;
        if let Some(proof) = cross {
            let reason = if !std::sync::Arc::ptr_eq(&cached.input.table, &maps.shared_entries(ctx)?)
                || cached.input.spans
                    != maps.read_segments(ctx, surface.base, surface.bytes as usize)?
            {
                Some("surface_changed")
            } else {
                match proof.proof.restore_epoch(backing) {
                    Ok(epoch) => {
                        input_epoch = Some(epoch);
                        None
                    }
                    Err(reason) => Some(reason),
                }
            };
            if let Some(reason) = reason {
                self.cross_refused(reason);
                self.residency
                    .published_colour
                    .retain(|c| c.output != cached.output);
                self.prune_cross_submit();
                return Ok(());
            }
        } else if !cached.input.reusable(maps, backing, ctx, surface, swap)? {
            return Ok(());
        }
        let level = &surface.levels[0];
        let mut plan =
            match opgpu_vulkan::TransferPlan::new(level.layout, level.pitch, level.height, 1) {
                Ok(plan) => plan,
                Err(_) if cross_submit => {
                    self.discard_cross_submit(cached.output, "plan_validation");
                    return Ok(());
                }
                Err(e) => return Err(Fault::packet(0, e)),
            };
        // Pixels come from the immutable native image. The raw CPU-wins and
        // recovery baseline is the completed output, or an ordered RAM snapshot
        // when the predecessor is still speculative within this submit.
        plan.source = if cross_submit {
            // Completed publication already owns the exact raw output. Use it
            // as the new recovery/CPU-wins baseline without reading guest RAM.
            Some(opgpu_vulkan::SurfaceSource::Retained(cached.output))
        } else {
            cached
                .input
                .target
                .imported
                .map(opgpu_vulkan::SurfaceSource::Imported)
        };
        plan.attachment = Some(cached.output);
        if let Err(e) = super::colour::plan_colour(&mut plan, surface, swap) {
            if cross_submit {
                self.discard_cross_submit(cached.output, "plan_validation");
                return Ok(());
            }
            return Err(Fault::packet(0, e));
        }
        let aliases = maps.read_aliases(ctx, surface.base, surface.bytes as usize)?;
        let gpu = self.gpu.as_ref().unwrap();
        gpu.set_deferred(true);
        // load_target_tiled appends its LOAD only on success. A rejected
        // optional version must leave the caller free to do its ordinary LOAD.
        if let Err(e) = gpu.load_target_tiled(&plan, &[]) {
            if cross_submit {
                self.discard_cross_submit(cached.output, "plan_validation");
                return Ok(());
            }
            return Err(Fault::packet(0, e));
        }
        let mut target = cached.input.target.clone();
        if cross_submit {
            target.input_epoch = input_epoch;
            self.cross_hit(cached.output);
        }
        target.aliases = aliases;
        target.colour_alias_count = target.aliases.len();
        target.dirty = false;
        target.result = None;
        self.resident = Some(target);
        self.resident_stats.hits += 1;
        Ok(())
    }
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
        self.published_colour.retain(|c| c.input.target.ctx != ctx);
        self.depths.retain(|entry| entry.depth.ctx != ctx);
        self.depth_rejections.retain(|(key, _)| key.ctx != ctx);
        let (retired, retained) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.ctx() == ctx);
        self.entries = retained;
        retired
    }
}
// Submit-local native depth versions use the same physical namespace as the
// completed content store. Their publication obligations remain in intervals;
// this index never supersedes, delays, or owns a guest publication.
#[derive(Clone)]
struct DepthKey {
    table: std::sync::Arc<Vec<crate::memory::Map>>,
    ctx: u32,
    planes: Vec<Spans>,
    z: opgpu_surface::resolve::Resolved,
    stencil: Option<opgpu_surface::resolve::Resolved>,
    htile_bytes: usize,
    width: u32,
    height: u32,
}
impl std::fmt::Debug for DepthKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Table contents alone cannot distinguish replacement context epochs.
        f.debug_struct("SurfaceKey")
            .field("table_identity", &std::sync::Arc::as_ptr(&self.table))
            .field("ctx", &self.ctx)
            .field("planes", &self.planes)
            .field("z", &self.z)
            .field("stencil", &self.stencil)
            .field("htile_bytes", &self.htile_bytes)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish()
    }
}
impl PartialEq for DepthKey {
    fn eq(&self, other: &Self) -> bool {
        self.same_surface(other) && (self.width, self.height) == (other.width, other.height)
    }
}
impl DepthKey {
    fn same_surface(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.table, &other.table)
            && self.ctx == other.ctx
            && self.planes == other.planes
            && self.z == other.z
            && self.stencil == other.stencil
            && self.htile_bytes == other.htile_bytes
    }
    fn can_project_z_to(&self, requested: &Self) -> bool {
        requested.stencil.is_none()
            && self.stencil.is_some()
            && std::sync::Arc::ptr_eq(&self.table, &requested.table)
            && self.ctx == requested.ctx
            && self.z == requested.z
            && self.planes.first() == requested.planes.first()
            && self.htile_bytes == requested.htile_bytes
            && (self.htile_bytes == 0 || self.planes.last() == requested.planes.last())
            && self.width >= requested.width
            && self.height >= requested.height
    }
    fn can_reattach_to(&self, requested: &Self) -> bool {
        // A depth-only pass can cover the padded DB extent, followed by a
        // smaller CB extent. Copy its top-left native region; the ordered raw
        // LOAD still supplies the complete publication/recovery baseline.
        // Dropping S8 keeps the same D32 aspect. The backend bridges formats
        // through a linear GPU workspace; it never reads or publishes S8 here.
        (self.same_surface(requested) || self.can_project_z_to(requested))
            && self.width >= requested.width
            && self.height >= requested.height
    }
}
fn depth_private_bytes(f: &DepthFrame) -> u64 {
    (f.tiled.capacity()
        + f.pixels.capacity()
        + f.stencil.as_ref().map_or(0, |s| s.tiled.capacity())
        + f.htile.as_ref().map_or(0, |h| h.baseline.capacity())) as u64
}
struct PlannedDepth {
    key: DepthKey,
    depth: ResidentDepth,
    freshness: DepthFreshness,
    host_charge: Option<opgpu_vulkan::ResidencyReservation>,
}
// Anchor freshness before queued publication can run. Never rebase this proof
// to a later raw LOAD snapshot: that snapshot may already contain a guest clear
// which the retained native image has not interpreted.
#[derive(Clone)]
struct DepthFreshness {
    input_epoch: Option<(u64, u64)>,
    revision: Option<u64>,
    generations: Vec<u64>,
}
// Keep the metadata proof on an active raw D32 LOAD as well as native
// reattachments. A RAM baseline cannot validate speculative GPU publication.
#[derive(Clone)]
pub(super) struct DepthProvenance {
    key: DepthKey,
    freshness: DepthFreshness,
}
impl DepthProvenance {
    pub(super) fn unchanged(
        &self,
        maps: &Mappings,
        depth: &ResidentDepth,
        backing: &impl Backing,
    ) -> Result<bool, Fault> {
        let Some(key) = depth_key(maps, depth)? else {
            return Ok(false);
        };
        Ok(key == self.key && self.freshness.restore_refusal(&key, backing)?.is_none())
    }
}
impl DepthFreshness {
    fn for_view(&self, source: &DepthKey, view: &DepthKey) -> Self {
        let mut freshness = self.clone();
        if !source.same_surface(view) && self.input_epoch.is_none() {
            // Only S8 is dropped; preserve the corresponding Z/HTILE tokens.
            let z = source.planes[0].len();
            let stencil = source.planes[1].len();
            freshness.generations.drain(z..z + stencil);
        }
        freshness
    }

    fn capture(key: &DepthKey, backing: &impl Backing) -> Result<Option<Self>, Fault> {
        let revision = backing.revision();
        let mut generations = Vec::new();
        for &(id, off, len) in key.planes.iter().flatten() {
            let Some(generation) = backing
                .generation(id, off, len)
                .map_err(|e| Fault::address(off, len as u64, e))?
            else {
                // Includes off/check tracking and outstanding GPU write leases.
                return Ok(None);
            };
            generations.push(generation);
        }
        Ok(Some(Self {
            input_epoch: None,
            revision,
            generations,
        }))
    }
    fn producer(
        key: &DepthKey,
        depth: &ResidentDepth,
        backing: &impl Backing,
    ) -> Result<Option<Self>, Fault> {
        if let Some(epoch) = depth.input_epoch {
            let spans: Vec<_> = key.planes.iter().flatten().copied().collect();
            return Ok(
                (backing.gpu_input_unchanged(epoch, &spans) == Some(true)).then_some(Self {
                    input_epoch: Some(epoch),
                    revision: None,
                    generations: Vec::new(),
                }),
            );
        }
        Self::capture(key, backing)
    }
    fn restore_refusal(
        &self,
        key: &DepthKey,
        backing: &impl Backing,
    ) -> Result<Option<&'static str>, Fault> {
        if let Some(epoch) = self.input_epoch {
            let spans: Vec<_> = key.planes.iter().flatten().copied().collect();
            return Ok(match backing.gpu_input_unchanged(epoch, &spans) {
                Some(true) => None,
                Some(false) => Some("generation_changed"),
                None => Some("unknown_generation_at_restore"),
            });
        }
        let Some(current) = Self::capture(key, backing)? else {
            return Ok(Some("unknown_generation_at_restore"));
        };
        if self.generations == current.generations {
            return Ok(None);
        }
        // Per-range generations may cover a larger granule. A complete change
        // history can still prove that only disjoint physical bytes changed.
        let clean = self
            .revision
            .and_then(|revision| backing.changes_since(revision))
            .is_some_and(|changes| {
                !changes.iter().any(|&(id, lo, hi)| {
                    key.planes
                        .iter()
                        .flatten()
                        .any(|&(p, off, len)| p == id && off < hi && lo < off + len as u64)
                })
            });
        Ok((!clean).then_some("generation_changed"))
    }
    #[cfg(test)]
    fn unchanged(&self, key: &DepthKey, backing: &impl Backing) -> Result<bool, Fault> {
        Ok(self.restore_refusal(key, backing)?.is_none())
    }
}
pub(super) fn retainable_depth(depth: &ResidentDepth) -> bool {
    // A read-only fast clear expands only the native extent. Reattaching it
    // with writes would mark all HTILE expanded without expanding uncovered Z
    // and padding. Reload through the ordinary full-plane expansion instead.
    depth.frame.write_depth || depth.frame.htile.is_none()
}
fn depth_key(maps: &Mappings, depth: &ResidentDepth) -> Result<Option<DepthKey>, Fault> {
    let f = &depth.frame;
    let mut planes = vec![canonical(maps.read_segments(
        depth.ctx,
        depth.read_base,
        f.surface.bytes as usize,
    )?)];
    if let Some(s) = &f.stencil {
        planes.push(canonical(maps.read_segments(
            depth.ctx,
            s.read_base,
            s.surface.bytes as usize,
        )?));
    }
    if let Some(h) = &f.htile {
        planes.push(canonical(maps.read_segments(
            depth.ctx,
            h.layout.base,
            h.layout.bytes,
        )?));
    }
    if planes_overlap(&planes.iter().collect::<Vec<_>>()) {
        return Ok(None);
    }
    // Distinct read/write bases are legal, but a produced image is not the next
    // read image in that case. Preserve the ordinary ordered LOAD fallback.
    if f.write_depth
        && canonical(maps.write_segments(depth.ctx, f.surface.base, f.surface.bytes as usize)?)
            != planes[0]
    {
        return Ok(None);
    }
    if let Some(s) = f.stencil.as_ref().filter(|_| f.write_stencil) {
        if canonical(maps.write_segments(depth.ctx, s.surface.base, s.surface.bytes as usize)?)
            != planes[1]
        {
            return Ok(None);
        }
    }
    let mut z = f.surface.clone();
    z.base = 0;
    let stencil = f.stencil.as_ref().map(|s| {
        let mut layout = s.surface.clone();
        layout.base = 0;
        layout
    });
    Ok(Some(DepthKey {
        table: maps.shared_entries(depth.ctx)?,
        ctx: depth.ctx,
        planes,
        z,
        stencil,
        htile_bytes: f.htile.as_ref().map_or(0, |h| h.layout.bytes),
        width: f.width,
        height: f.height,
    }))
}
// Use exactly the live reattachment identity without importing or reading planes.
fn incoming_depth(
    ctx: u32,
    d: &DrawState,
    surface: &opgpu_surface::resolve::Resolved,
    htile: Option<htile::Layout>,
    width: u32,
    height: u32,
    revision: Option<u64>,
) -> Result<ResidentDepth, DrawError> {
    let stencil = if stencil_used(d) {
        Some(StencilFrame {
            surface: resolve_stencil(d)?,
            read_base: u64::from(d.depth.target.unwrap().stencil_read_base) << 8,
            tiled: Vec::new(),
        })
    } else {
        None
    };
    // Construct identity and permissions from this use, never the saved VA.
    Ok(ResidentDepth {
        input_epoch: None,
        htile_provenance: None,
        frame: DepthFrame {
            attachment: None,
            htile: htile.map(|layout| htile::Frame {
                layout,
                clear: None,
                baseline: Vec::new(),
                state: htile::State::Unknown,
            }),
            stencil,
            write_depth: z_test(d) && z_write(d),
            write_stencil: stencil_writes(d),
            source: None,
            plane_sources: Vec::new(),
            result: None,
            gpu_tiled: true,
            surface: surface.clone(),
            tiled: Vec::new(),
            pixels: Vec::new(),
            width,
            height,
        },
        ctx,
        read_base: u64::from(d.depth.target.unwrap().z_read_base) << 8,
        versions: Vec::new(),
        revision,
        aliases: Vec::new(),
        dirty: false,
    })
}
impl Store {
    fn reject_depth(&mut self, key: DepthKey, reason: &'static str) {
        self.depth_rejections.retain(|(old, _)| *old != key);
        if self.depth_rejections.len() == 64 {
            self.depth_rejections.remove(0);
        }
        self.depth_rejections.push((key, reason));
    }
    pub(super) fn planned_depth_bytes(&self) -> u64 {
        self.depths
            .iter()
            .filter(|entry| entry.host_charge.is_none())
            .map(|entry| depth_private_bytes(&entry.depth.frame))
            .sum()
    }
}
pub(super) fn active_depth_metadata_unchanged(
    maps: &Mappings,
    backing: &DrawBacking<'_, impl Backing>,
    depth: &ResidentDepth,
) -> Result<bool, DrawError> {
    match depth.htile_provenance.as_ref() {
        Some(proof) => Ok(proof.unchanged(maps, depth, backing)?),
        None => depth
            .frame
            .htile
            .as_ref()
            .map_or(Ok(true), |h| h.unchanged(maps, backing, depth.ctx)),
    }
}
fn trace_depth_retention() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OPGPU_TRACE_DEPTH_RETENTION").as_deref() == Ok("1"))
}
impl DrawEngine {
    pub(super) fn depth_input_epoch(
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
        surface: &opgpu_surface::resolve::Resolved,
        htile: Option<htile::Layout>,
        width: u32,
        height: u32,
    ) -> Option<(u64, u64)> {
        let incoming = incoming_depth(ctx, d, surface, htile, width, height, None).ok()?;
        let key = depth_key(maps, &incoming).ok().flatten()?;
        let spans: Vec<_> = key.planes.into_iter().flatten().collect();
        backing.gpu_input_epoch(&spans)
    }
    pub(super) fn depth_retention_refused(&mut self, maps: &Mappings, reason: &'static str) {
        if let Some(depth) = &self.depth_resident {
            let key = depth_key(maps, depth).ok().flatten();
            self.depth_outcome("refused", reason, key.as_ref());
            if let Some(key) = key {
                self.residency.reject_depth(key, reason);
            }
        }
    }
    fn depth_outcome(
        &mut self,
        outcome: &'static str,
        reason: &'static str,
        key: Option<&DepthKey>,
    ) {
        match outcome {
            "retained" => self.resident_stats.depth_retained += 1,
            "refused" => *self.resident_stats.depth_refused.entry(reason).or_default() += 1,
            "released" => {
                *self
                    .resident_stats
                    .depth_released
                    .entry(reason)
                    .or_default() += 1
            }
            _ => unreachable!(),
        }
        if self.profile_sync {
            opgpu_vulkan::profile_eprintln!("opgpu: phase=depth_retention outcome={outcome} reason={reason} serial={} boundary={:?} surface={:?}", self.serial, self.intervals.last().map(|i| i.reason), key.map(|k| (k.ctx, k.width, k.height, k.stencil.is_some(), k.htile_bytes)));
            if trace_depth_retention() {
                opgpu_vulkan::profile_eprintln!(
                    "opgpu: phase=depth_retention_key serial={} surface_key={key:?}",
                    self.serial
                );
            }
        }
    }
    fn retain_planned_depth(&mut self, entry: PlannedDepth) {
        self.depth_outcome("retained", "producer", Some(&entry.key));
        self.residency.depths.push(entry);
    }
    pub(super) fn clear_planned_depths(&mut self, reason: &'static str) {
        for entry in std::mem::take(&mut self.residency.depths) {
            self.depth_outcome("released", reason, Some(&entry.key));
            self.residency.reject_depth(entry.key, reason);
        }
    }
    pub(super) fn depth_key_diagnostic(
        &self,
        maps: &Mappings,
        ctx: u32,
        d: &DrawState,
        surface: &opgpu_surface::resolve::Resolved,
        htile: Option<htile::Layout>,
        width: u32,
        height: u32,
    ) -> String {
        // Diagnostics never introduce an extra LOAD permission fault.
        let requested = incoming_depth(ctx, d, surface, htile, width, height, None)
            .ok()
            .and_then(|depth| depth_key(maps, &depth).ok().flatten());
        let retained: Vec<_> = self.residency.depths.iter().map(|d| &d.key).collect();
        format!("requested_surface_key={requested:?} retained_surface_keys={retained:?} rejected_surface_keys={:?}", self.residency.depth_rejections)
    }
    pub(super) fn index_depth_output(
        &mut self,
        mut depth: Option<ResidentDepth>,
        output: Option<opgpu_vulkan::SurfaceResult>,
        retention_refusal: Option<&'static str>,
        writes: &Spans,
        colour: &Spans,
        maps: &Mappings,
        backing: &impl Backing,
    ) -> Result<(), Fault> {
        // Every intervening physical write invalidates overlapping input views,
        // including colour/HTILE aliases. Equal extents confer no identity.
        let mut invalidated = Vec::new();
        self.residency.depths.retain(|entry| {
            let changed = entry.key.planes.iter().any(|p| overlap(p, writes));
            if changed {
                invalidated.push(entry.key.clone());
            }
            !changed
        });
        for key in invalidated {
            self.depth_outcome("released", "overlapping_write", Some(&key));
            self.residency.reject_depth(key, "overlapping_write");
        }
        let Some(depth) = depth.as_mut() else {
            return Ok(());
        };
        let can_retain = output.is_some()
            && retainable_depth(depth)
            && self.residency.depths.len() + self.residency.entries.len() < 64;
        let key = if can_retain {
            depth_key(maps, depth)?
        } else {
            // Refusal diagnostics must not add a fault to ordinary sealing.
            depth_key(maps, depth).ok().flatten()
        };
        if let Some(key) = key {
            let rejection = if !retainable_depth(depth) {
                Some("readonly_htile")
            } else if output.is_none() {
                Some(retention_refusal.unwrap_or("native_retention_unavailable"))
            } else if self.residency.depths.len() + self.residency.entries.len() >= 64 {
                Some("entry_limit")
            } else if key.planes.iter().any(|plane| overlap(plane, colour)) {
                Some("colour_alias")
            } else {
                None
            };
            if let Some(reason) = rejection {
                self.depth_outcome("refused", reason, Some(&key));
                self.residency.reject_depth(key, reason);
                return Ok(());
            }
            let Some(freshness) = DepthFreshness::producer(&key, depth, backing)? else {
                let spans: Vec<_> = key.planes.iter().flatten().copied().collect();
                let reason = if depth
                    .input_epoch
                    .is_some_and(|epoch| backing.gpu_input_unchanged(epoch, &spans) == Some(false))
                {
                    "producer_input_changed"
                } else {
                    "unknown_generation_at_seal"
                };
                self.depth_outcome("refused", reason, Some(&key));
                self.residency.reject_depth(key, reason);
                return Ok(());
            };
            let output = output.unwrap();
            self.residency
                .depth_rejections
                .retain(|(old, _)| *old != key);
            depth.frame.attachment = Some(output);
            depth.frame.result = None;
            depth.frame.pixels = Vec::new();
            // Retain distinct immutable versions in the intervals for recovery;
            // the lookup points only to the most recent producer for this key.
            if self.residency.depths.iter().any(|entry| entry.key == key) {
                self.depth_outcome("released", "superseded", Some(&key));
            }
            self.residency.depths.retain(|entry| entry.key != key);
            let private_bytes = depth_private_bytes(&depth.frame);
            let host_charge = if let Some(gpu) = &self.gpu {
                match gpu.reserve_residency_bytes(private_bytes) {
                    Ok(charge) => Some(charge),
                    Err(_) => {
                        self.depth_outcome("refused", "host_residency_pressure", Some(&key));
                        self.residency.reject_depth(key, "host_residency_pressure");
                        return Ok(());
                    }
                }
            } else {
                None
            };
            if self.profile_sync && trace_depth_retention() {
                opgpu_vulkan::profile_eprintln!(
                    "opgpu: phase=retained_depth_version serial={} native={output:?} surface_key={key:?}",
                    self.serial
                );
            }
            self.retain_planned_depth(PlannedDepth {
                host_charge,
                key,
                depth: depth.clone(),
                freshness,
            });
        } else {
            self.depth_outcome("refused", "incompatible_planes", None);
        }
        Ok(())
    }
    fn accept_depth_reattachment(&mut self, incoming: ResidentDepth) {
        // Every successful HTILE reattachment skips Frame::load's CPU metadata
        // interpretation, even after the producer left the sealed-write list.
        self.resident_stats.htile_joins_avoided += u64::from(incoming.frame.htile.is_some());
        self.resident_stats.hits += 1;
        self.resident_stats.native_depth_reattachments += u64::from(
            incoming.frame.attachment.is_some()
                || matches!(
                    incoming.frame.source,
                    Some(opgpu_vulkan::SurfaceSource::Native(_))
                ),
        );
        self.depth_resident = Some(incoming);
    }
    fn planned_depth_for(&self, key: &DepthKey) -> Option<&PlannedDepth> {
        self.residency
            .depths
            .iter()
            .find(|entry| entry.key.can_reattach_to(key))
    }
    /// Refusals explain a subsequent CPU metadata join; None means reattached.
    pub(super) fn restore_planned_depth(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        d: &DrawState,
        surface: &opgpu_surface::resolve::Resolved,
        htile: Option<htile::Layout>,
        width: u32,
        height: u32,
    ) -> Result<Option<&'static str>, DrawError> {
        if self.depth_resident.is_some()
            || self.mode != GpuMode::Faithful
            || self.resolving_intervals
        {
            return Ok(Some("mode_or_active_depth"));
        }
        if self.residency.depths.is_empty() && self.residency.depth_rejections.is_empty() {
            return Ok(Some("no_matching_version"));
        }
        let mut incoming =
            incoming_depth(ctx, d, surface, htile, width, height, backing.revision())?;
        let key = if self.residency.depths.is_empty() {
            // Rejection history is diagnostic only; keep the original LOAD's
            // permission/fault and publication order when no version exists.
            depth_key(maps, &incoming).ok().flatten()
        } else {
            depth_key(maps, &incoming)?
        };
        let Some(key) = key else {
            return Ok(Some("incompatible_planes"));
        };
        let Some(entry) = self.planned_depth_for(&key) else {
            let reason = self
                .residency
                .depth_rejections
                .iter()
                .rev()
                .find(|(old, _)| old.can_reattach_to(&key))
                .map_or("no_matching_version", |(_, reason)| *reason);
            return Ok(Some(reason));
        };
        if !retainable_depth(&entry.depth) {
            return Ok(Some("readonly_htile"));
        }
        if entry
            .depth
            .frame
            .htile
            .as_ref()
            .is_some_and(|h| !h.planned_reusable(htile))
        {
            return Ok(Some("htile_state_or_clear_changed"));
        }
        let token = entry.depth.frame.attachment;
        let cross = self
            .residency
            .cross_submit
            .iter()
            .find(|p| Some(p.token) == token);
        let cross_submit = cross.is_some();
        if cross_submit && (incoming.frame.htile.is_some() || entry.depth.frame.htile.is_some()) {
            self.discard_cross_submit(token.unwrap(), "htile");
            return Ok(Some("htile"));
        }
        // Capture every replacement proof before the final generation check;
        // later host writes must invalidate both the producer and HTILE proof.
        let freshness = if cross_submit {
            match DepthFreshness::capture(&key, backing) {
                Ok(Some(freshness)) => freshness,
                _ => {
                    self.cross_refused("unknown_generation");
                    return Ok(Some("unknown_generation"));
                }
            }
        } else {
            entry.freshness.for_view(&entry.key, &key)
        };
        let mut input_epoch = entry.freshness.input_epoch;
        if let Some(proof) = cross {
            let reason = if entry.key != key
                || entry.depth.read_base != incoming.read_base
                || entry.depth.frame.surface.base != incoming.frame.surface.base
                || entry
                    .depth
                    .frame
                    .stencil
                    .as_ref()
                    .map(|s| (s.read_base, s.surface.base))
                    != incoming
                        .frame
                        .stencil
                        .as_ref()
                        .map(|s| (s.read_base, s.surface.base))
                || entry.depth.frame.htile.as_ref().map(|h| h.layout.base)
                    != incoming.frame.htile.as_ref().map(|h| h.layout.base)
            {
                Some("surface_changed")
            } else {
                match proof.proof.restore_epoch(backing) {
                    Ok(epoch) => {
                        input_epoch = Some(epoch);
                        None
                    }
                    Err(reason) => Some(reason),
                }
            };
            if let Some(reason) = reason {
                self.cross_refused(reason);
                self.residency
                    .depths
                    .retain(|d| d.depth.frame.attachment != token);
                self.prune_cross_submit();
                return Ok(Some(reason));
            }
        } else if let Some(reason) = entry.freshness.restore_refusal(&entry.key, backing)? {
            return Ok(Some(reason));
        }
        if let Some(target) = d.targets.first() {
            let colour =
                opgpu_surface::resolve::color_target(&Tables::liverpool(RowSize::Kib2), target)
                    .map_err(|_| DrawError::Skip("skipped_target_layout"))?;
            if attachment_loads_overlap(maps, ctx, Some(&colour), Some(surface), d, htile)? {
                return Ok(Some("colour_alias"));
            }
        }
        let gpu = self.gpu.as_ref().unwrap();
        // Raw baselines are captured AFTER predecessor publication, on the GPU.
        // They are independent of the logical native image and of ledger tokens
        // made unknown by outstanding publication leases.
        let mut ranges = vec![(0, incoming.read_base, surface.bytes as usize)];
        let mut offset = surface.bytes as usize;
        if let Some(s) = &incoming.frame.stencil {
            ranges.push((offset, s.read_base, s.surface.bytes as usize));
            offset += s.surface.bytes as usize;
        }
        if let Some(h) = htile {
            ranges.push((offset, h.base, h.bytes));
        }
        for (offset, base, size) in ranges {
            if !cross_submit {
                let Some(range) = import_range(maps, backing, gpu, ctx, base, size, false)? else {
                    return Ok(Some("import_unavailable"));
                };
                incoming.frame.plane_sources.push((offset, range));
            }
            incoming.aliases.extend(maps.read_aliases(ctx, base, size)?);
        }
        incoming.frame.attachment = entry
            .key
            .can_reattach_to(&key)
            .then_some(entry.depth.frame.attachment)
            .flatten();
        incoming.input_epoch = input_epoch;
        incoming.htile_provenance = Some(DepthProvenance {
            key: key.clone(),
            freshness,
        });
        if self.profile_sync && trace_depth_retention() {
            opgpu_vulkan::profile_eprintln!(
                "opgpu: phase=depth_reattachment serial={} native={:?} retained_surface_key={:?} requested_surface_key={key:?} route={}",
                self.serial,
                incoming.frame.attachment,
                entry.key,
                if incoming.frame.attachment.is_some() { "native" } else { "expanded_htile_raw_load" }
            );
        }
        if self.profile_sync {
            opgpu_vulkan::profile_eprintln!(
                "opgpu: phase=depth_reattachment_route serial={} route={}",
                self.serial,
                if incoming.frame.attachment.is_some() {
                    "native"
                } else {
                    "expanded_htile_raw_load"
                }
            );
        }
        incoming.frame.htile = entry.depth.frame.htile.clone();
        if let (Some(h), Some(layout)) = (&mut incoming.frame.htile, htile) {
            h.layout = layout;
            h.clear = None;
        }
        if cross_submit {
            incoming.frame.source = Some(opgpu_vulkan::SurfaceSource::Retained(token.unwrap()));
            incoming.frame.plane_sources.clear();
            // Use the same plan builder as draw recording. Reject tiling,
            // native identity and source-capability mismatches before installing
            // the resident, so the caller takes its ordinary RAM LOAD once.
            if incoming
                .frame
                .transfer_plan(width, height, true)
                .and_then(|plan| gpu.validate_attachment_load(&plan, Some(depth_format(d))))
                .is_err()
            {
                self.discard_cross_submit(token.unwrap(), "plan_validation");
                return Ok(Some("plan_validation"));
            }
            self.cross_hit(token.unwrap());
        }
        self.accept_depth_reattachment(incoming);
        Ok(None)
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
    pub(super) fn retry_native_admission(
        &mut self,
        reason: &'static str,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<(), Fault> {
        // Admission enforces the hard byte/owner ceilings, so post-admission
        // enforcement can never discover excess usage. Reclaim a completed
        // version on refusal, then retry with the untouched active commands.
        // Pending intervals still own status/recovery obligations; use the
        // existing ordinary completion path when there is no safe cache entry.
        if self.reclaim_native_admission(maps, backing)? {
            self.flush_inner(reason, maps, backing, false, true)
        } else {
            self.flush_inner("native_allocation_fallback", maps, backing, false, false)
        }
    }
    fn reclaim_native_admission(
        &mut self,
        maps: &Mappings,
        backing: &mut impl Backing,
    ) -> Result<bool, Fault> {
        if !self.intervals.is_empty() || self.residency.entries.is_empty() {
            return Ok(false);
        }
        self.invalidate_cpu_residents(maps, backing)?;
        if !self.residency.entries.is_empty() {
            self.materialize_entry(0, "admission_eviction", maps, backing, false)?;
            self.resident_stats.evictions += 1;
        }
        Ok(true)
    }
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
        mut entry: Entry,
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
        if self.gpu.is_some() && entry.private_bytes() != 0 {
            loop {
                match self
                    .gpu
                    .as_ref()
                    .unwrap()
                    .reserve_residency_bytes(entry.private_bytes())
                {
                    Ok(charge) => {
                        entry.host_charge = Some(charge);
                        break;
                    }
                    Err(_) if !self.residency.entries.is_empty() => {
                        // Prefer the oldest safe materialization before a drain.
                        // Its conversion capacity was reserved with its native owner.
                        self.invalidate_cpu_residents(maps, backing)?;
                        if !self.residency.entries.is_empty() {
                            self.materialize_entry(0, "residency_pressure", maps, backing, false)?;
                            self.resident_stats.evictions += 1;
                        }
                    }
                    Err(_) => {
                        // Do not retain an uncharged host preimage. Its ordinary
                        // publication/recovery path still owns the original data.
                        self.residency.entries.push(entry);
                        return self.materialize_entry(
                            0,
                            "residency_pressure",
                            maps,
                            backing,
                            false,
                        );
                    }
                }
            }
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
        target.baseline_pixels = Vec::new();
        let checks = vec![Check::new(
            maps,
            target.ctx,
            target.surface.base,
            &target.baseline,
        )?];
        self.resident_stats.versions += 1;
        self.park_entry(
            Entry {
                host_charge: None,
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
        depth.frame.pixels = Vec::new();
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
                host_charge: None,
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
            + self.residency.planned_depth_bytes()
            + self
                .residency
                .entries
                .iter()
                .filter(|e| e.host_charge.is_none())
                .map(Entry::private_bytes)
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
        while self.resident_stats.bytes > budget && self.evict_cross_submit() {
            self.update_resident_bytes();
        }
        while (self.resident_stats.bytes > budget || self.residency.entries.len() > 64)
            && !self.residency.entries.is_empty()
        {
            self.materialize_entry(0, "eviction", maps, backing, false)?;
            self.resident_stats.evictions += 1;
        }
        if self.resident_stats.bytes > budget
            && !self.intervals.is_empty()
            && !self.resolving_intervals
        {
            self.complete_intervals("residency_budget", maps, backing)?;
            self.update_resident_bytes();
        }
        Ok(())
    }
    pub(super) fn forget_resident_context(&mut self, ctx: u32) {
        let keys: Vec<_> = self
            .residency
            .depths
            .iter()
            .filter(|e| e.key.ctx == ctx)
            .map(|e| e.key.clone())
            .collect();
        for key in keys {
            self.depth_outcome("released", "context_retired", Some(&key));
        }
        for entry in self.residency.retire_context(ctx) {
            if let Some(gpu) = &self.gpu {
                gpu.discard_surface(entry.token());
            }
        }
        self.prune_cross_submit();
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
            super::colour::plan_colour(&mut plan, &r.surface, swap)
                .map_err(|e| Fault::packet(0, e))?;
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
            self.accept_depth_reattachment(r);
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
                super::colour::plan_colour(&mut plan, &target.surface, target.comp_swap)
                    .map_err(|e| Fault::packet(0, e))?;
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
    fn completed_cache_reclaims_before_admission_at_the_hard_entry_limit() {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        maps.map(
            1,
            Map {
                va: 0x4000,
                size: 64 * 4096,
                backing: 3,
                backing_offset: 0,
                attr: GPU_READ | GPU_WRITE,
            },
        )
        .unwrap();
        let mut pages = PageImages::default();
        pages.insert(3, 0, vec![17; 64 * 4096]).unwrap();
        let mut engine = DrawEngine::default();
        for version in 1..=64 {
            let mut target = super::super::host_tests::resident_fixture(1);
            target.ctx = 1;
            target.surface.base = 0x4000 + (version - 1) * 4096;
            target.baseline = vec![17; 4096];
            target.baseline_pixels.clear();
            engine.residency.entries.push(Entry {
                checks: vec![Check::new(&maps, 1, target.surface.base, &target.baseline).unwrap()],
                version,
                image: Image::Colour(target),
                host_charge: None,
            });
        }
        engine.enforce_resident_budget(&maps, &mut pages).unwrap();
        assert_eq!(
            engine.residency.entries.len(),
            64,
            "usage never exceeds the hard limit"
        );
        for oldest in 1..=3 {
            assert!(engine.reclaim_native_admission(&maps, &mut pages).unwrap());
            assert_eq!(engine.residency.entries[0].version, oldest + 1);
            assert_eq!(engine.resident_stats.evictions, oldest);
            assert_eq!(
                engine.resident_stats.materializations["admission_eviction"],
                oldest
            );
        }
        assert_eq!(engine.sync_points, 0, "no active draw completion fallback");
    }
    fn keyed_depth(base: u64) -> ResidentDepth {
        let mut surface = super::super::host_tests::resident_fixture(1).surface;
        surface.source = opgpu_surface::resolve::Source::Depth;
        surface.base = base;
        surface.bytes = 4096;
        ResidentDepth {
            input_epoch: None,
            htile_provenance: None,
            ctx: 1,
            read_base: base,
            versions: vec![],
            revision: None,
            aliases: vec![],
            dirty: false,
            frame: DepthFrame {
                attachment: None,
                htile: None,
                stencil: None,
                write_depth: true,
                write_stencil: false,
                source: None,
                plane_sources: vec![],
                result: None,
                gpu_tiled: true,
                surface,
                tiled: vec![],
                pixels: vec![],
                width: 8,
                height: 8,
            },
        }
    }
    // Authored register/layout statements and physical spans from res3, not
    // guest shader code or a captured binary. The producer's S8 is enabled;
    // the returning request disables it while leaving its base programmed.
    fn res3_depth_sequence() -> (
        Mappings,
        PageImages,
        DrawState,
        ResidentDepth,
        htile::Layout,
    ) {
        let (_, _, mut draw, _, _) = planned_htile_depth();
        let tables = Tables::liverpool(RowSize::Kib2);
        let layout = opgpu_tiling::Layout::new(
            &tables,
            opgpu_tiling::Surface {
                tile_index: 0,
                element_bytes: 4,
                pitch: 2048,
                height: 1152,
            },
        )
        .unwrap();
        let banks = layout.macro_geometry().unwrap().banks;
        draw.depth.depth_control |= 1;
        draw.depth.target = Some(state::DepthTarget {
            z_info: 0xa0000003,
            stencil_info: 0x20000001,
            depth_info: 0xc40
                | banks.bank_width.trailing_zeros() << 13
                | banks.bank_height.trailing_zeros() << 15
                | banks.macro_aspect.trailing_zeros() << 17
                | (banks.banks.trailing_zeros() - 1) << 19,
            z_read_base: 0x8056b00,
            z_write_base: 0x8056b00,
            stencil_read_base: 0x8054700,
            stencil_write_base: 0x8054700,
            htile_base: 0x8054400,
            size: 0x478ff,
            slice: 0x8fff,
            view: 0,
        });
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::DB_HTILE_SURFACE, [8]).unwrap();
        regs.write(reg::DB_DEPTH_CLEAR, [0.75f32.to_bits()])
            .unwrap();
        let h = htile::Layout::resolve(&regs, &draw).ok().flatten().unwrap();
        let z = resolve_depth(&draw).ok().flatten().unwrap();
        let stencil = resolve_stencil(&draw).ok().unwrap();
        assert_eq!(
            (z.bytes, stencil.bytes, h.bytes),
            (9_437_184, 2_359_296, 196_608)
        );
        let mut maps = Mappings::default();
        maps.create(3).unwrap();
        let mut pages = PageImages::default();
        for (va, physical, size, metadata) in [
            (z.base, 4_350_214_144, 7_667_712, false),
            (z.base + 7_667_712, 1_071_644_672, 1_769_472, false),
            (stencil.base, 4_465_295_360, 1_638_400, false),
            (stencil.base + 1_638_400, 4_349_493_248, 720_896, false),
            (h.base, 4_465_098_752, 196_608, true),
        ] {
            maps.map(
                3,
                Map {
                    va,
                    size: size as u64,
                    backing: 0,
                    backing_offset: physical,
                    attr: GPU_READ | GPU_WRITE,
                },
            )
            .unwrap();
            pages
                .insert(
                    0,
                    physical,
                    if metadata {
                        htile::EXPANDED.to_le_bytes().repeat(size / 4)
                    } else {
                        vec![0; size]
                    },
                )
                .unwrap();
        }
        let frame = DepthFrame::load(
            &maps,
            &pages,
            3,
            &draw,
            z.clone(),
            Some(h),
            1920,
            1088,
            &mut HostStats::default(),
            true,
            None,
        )
        .ok()
        .unwrap();
        let producer = ResidentDepth {
            input_epoch: None,
            htile_provenance: None,
            frame,
            ctx: 3,
            read_base: z.base,
            versions: Vec::new(),
            revision: pages.revision(),
            aliases: Vec::new(),
            dirty: true,
        };
        draw.depth.depth_control &= !1;
        assert_eq!(depth_format(&draw), opgpu_vulkan::DepthFormat::D32);
        (maps, pages, draw, producer, h)
    }
    #[test]
    fn cross_submit_profile_reports_deltas_and_refusal_reasons() {
        let before = ResidentStats {
            cross_submit_reuses: 2,
            cross_submit_load_bytes_avoided: 64,
            ..Default::default()
        };
        let after = ResidentStats {
            cross_submit_reuses: 5,
            cross_submit_load_bytes_avoided: 1088,
            cross_submit_refusals: BTreeMap::from([
                ("generation_changed", 2),
                ("unknown_generation", 1),
            ]),
            ..Default::default()
        };
        let fields = after.fields_since(&before);
        assert!(fields.contains("cross_submit_reuses=3"));
        assert!(fields.contains("cross_submit_load_bytes_avoided=1024"));
        assert!(fields.contains(
            "cross_submit_refusals={\"generation_changed\": 2, \"unknown_generation\": 1}"
        ));
    }

    #[test]
    fn published_generation_requires_every_unchanged_span_across_frames() {
        let maps = keyed_maps();
        let mut pages = keyed_pages();
        let spans = maps.read_segments(1, 0x4000, 4096).unwrap();
        let proof = RamGeneration::capture(spans, &pages).unwrap();
        // Multiple intervening frames reading the two alternating targets do
        // not expire a completed version. No RAM read is used for validation.
        for _ in 0..4 {
            assert_eq!(proof.refusal(&pages), None);
        }
        maps.write(&mut pages, 1, 0x4000 + 31, &[0]).unwrap();
        assert_eq!(proof.refusal(&pages), Some("generation_changed"));
    }

    #[test]
    fn published_generation_rejects_other_context_and_equal_value_gpu_writes() {
        let (maps, mut pages) = memory();
        let spans = maps.read_segments(1, 0x4000, 4096).unwrap();
        let proof = RamGeneration::capture(spans.clone(), &pages).unwrap();
        // Context 2 sees the same physical bytes at a different VA. Equal
        // values still change the generation and must force an ordinary LOAD.
        maps.write(&mut pages, 2, 0x8000, &[17]).unwrap();
        assert_eq!(proof.refusal(&pages), Some("generation_changed"));
        let proof = RamGeneration::capture(spans, &pages).unwrap();
        pages.write(3, 0, &[17]).unwrap(); // another GPU producer's publication
        assert_eq!(proof.refusal(&pages), Some("generation_changed"));
    }

    #[test]
    fn published_generation_rejects_unknown_off_and_pending_writes() {
        let maps = keyed_maps();
        let backing = PendingEpoch {
            pages: keyed_pages(),
            epoch: std::cell::Cell::new(None),
            leased: std::cell::Cell::new(false),
        };
        let spans = maps.read_segments(1, 0x4000, 4096).unwrap();
        let proof = RamGeneration::capture(spans.clone(), &backing).unwrap();
        backing.leased.set(true);
        assert_eq!(proof.refusal(&backing), Some("unknown_generation"));
        assert!(RamGeneration::capture(spans.clone(), &backing).is_none());
        // Off/check backings provide neither producer epochs nor generations.
        assert!(RamGeneration::capture(vec![], &backing).is_none());
        let mut target = super::super::host_tests::resident_fixture(1);
        target.ctx = 1;
        target.surface.base = 0x4000;
        target.surface.bytes = 4096;
        assert!(!colour_input_unchanged(&target, &maps, &backing).unwrap());
    }

    #[test]
    fn published_depth_generations_cover_independent_d32_s8_and_metadata() {
        let maps = keyed_maps();
        for plane in [0x4000, 0xc000, 0x10000] {
            let mut pages = keyed_pages();
            let spans = [0x4000, 0xc000, 0x10000]
                .into_iter()
                .flat_map(|base| maps.read_segments(1, base, 64).unwrap())
                .collect();
            let proof = RamGeneration::capture(spans, &pages).unwrap();
            assert_eq!(proof.refusal(&pages), None);
            maps.write(&mut pages, 1, plane, &[0]).unwrap();
            assert_eq!(proof.refusal(&pages), Some("generation_changed"));
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum HostWriteAt {
        BeforeGeneration,
        AfterGeneration,
        BeforeEpoch,
        AfterEpoch,
    }
    // Reproduce separate tracker-lock acquisitions without thread scheduling.
    // The injected equal-value label write uses another context's physical alias.
    struct ConcurrentHostWrite<'a> {
        maps: &'a Mappings,
        backing: std::cell::RefCell<PendingEpoch>,
        alias: u64,
        at: std::cell::Cell<Option<HostWriteAt>>,
        skip: std::cell::Cell<usize>,
        harvest_pending: std::cell::Cell<bool>,
    }
    impl ConcurrentHostWrite<'_> {
        fn inject(&self, at: HostWriteAt) {
            if self.at.get() == Some(at) {
                if self.skip.get() != 0 {
                    self.skip.set(self.skip.get() - 1);
                    return;
                }
                self.at.set(None);
                self.maps
                    .write(&mut *self.backing.borrow_mut(), 2, self.alias, &[0; 4])
                    .unwrap();
            }
        }
    }
    impl Backing for ConcurrentHostWrite<'_> {
        fn gpu_input_epoch(&self, spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
            if self.harvest_pending.get() {
                return None;
            }
            self.inject(HostWriteAt::BeforeEpoch);
            let epoch = self.backing.borrow().gpu_input_epoch(spans);
            self.inject(HostWriteAt::AfterEpoch);
            epoch
        }
        fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
            self.harvest_pending.set(false);
            self.inject(HostWriteAt::BeforeGeneration);
            let generation = self.backing.borrow().generation(id, off, len);
            self.inject(HostWriteAt::AfterGeneration);
            generation
        }
        fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
            self.backing.borrow().check(id, off, len, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            self.backing.borrow().read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            self.backing.get_mut().write(id, off, bytes)
        }
    }
    fn concurrent_host_maps() -> Mappings {
        let mut maps = keyed_maps();
        maps.create(2).unwrap();
        for (va, backing) in [(0x20000, 3), (0x24000, 4), (0x28000, 5)] {
            maps.map(
                2,
                Map {
                    va,
                    size: 4096,
                    backing,
                    backing_offset: 0,
                    attr: GPU_READ | GPU_WRITE,
                },
            )
            .unwrap();
        }
        maps
    }
    fn concurrent_host_backing(maps: &Mappings, alias: u64) -> ConcurrentHostWrite<'_> {
        ConcurrentHostWrite {
            maps,
            backing: std::cell::RefCell::new(PendingEpoch {
                pages: keyed_pages(),
                epoch: std::cell::Cell::new(Some((7, 0))),
                leased: std::cell::Cell::new(false),
            }),
            alias,
            at: std::cell::Cell::new(None),
            skip: std::cell::Cell::new(0),
            harvest_pending: std::cell::Cell::new(false),
        }
    }

    #[test]
    fn published_generation_cannot_certify_a_host_write_during_capture() {
        let maps = concurrent_host_maps();
        for alias in [0x20000, 0x24000, 0x28000] {
            let backing = concurrent_host_backing(&maps, alias);
            let spans = vec![(3, 0, 64), (4, 0, 64), (5, 0, 64)];
            let epoch = backing.gpu_input_epoch(&spans).unwrap();
            assert!(
                RamGeneration::capture_published(spans.clone(), &backing, || {
                    backing.gpu_input_unchanged(epoch, &spans) == Some(true)
                })
                .is_some()
            );
            backing.at.set(Some(HostWriteAt::BeforeGeneration));
            // Both colour and depth use this gate. Checking the producer first
            // would pair its pre-write native output with post-write tokens.
            assert!(
                RamGeneration::capture_published(spans.clone(), &backing, || {
                    backing.gpu_input_unchanged(epoch, &spans) == Some(true)
                })
                .is_none()
            );
            assert!(backing.at.get().is_none(), "the alias write ran");
        }
    }

    #[test]
    fn published_restore_rejects_host_writes_between_epoch_and_generation() {
        let maps = concurrent_host_maps();
        for (alias, id) in [(0x20000, 3), (0x24000, 4), (0x28000, 5)] {
            for at in [
                HostWriteAt::BeforeEpoch,
                HostWriteAt::AfterEpoch,
                HostWriteAt::BeforeGeneration,
            ] {
                let backing = concurrent_host_backing(&maps, alias);
                let proof = RamGeneration::capture(vec![(id, 0, 64)], &backing).unwrap();
                assert_eq!(proof.restore_epoch(&backing), Ok((7, 0)));
                backing.at.set(Some(at));
                backing
                    .skip
                    .set(usize::from(at == HostWriteAt::BeforeGeneration));
                assert_eq!(proof.restore_epoch(&backing), Err("generation_changed"));
                assert!(backing.at.get().is_none(), "the alias write ran");
            }
        }
    }

    #[test]
    fn published_restore_keeps_pre_write_epoch_for_a_write_after_validation() {
        let maps = concurrent_host_maps();
        for (alias, id) in [(0x20000, 3), (0x24000, 4), (0x28000, 5)] {
            let backing = concurrent_host_backing(&maps, alias);
            let spans = vec![(id, 0, 64)];
            let proof = RamGeneration::capture(spans.clone(), &backing).unwrap();
            backing.at.set(Some(HostWriteAt::AfterGeneration));
            backing.skip.set(1); // write after the final validation, not the harvest
            let epoch = proof.restore_epoch(&backing).unwrap();
            assert!(backing.at.get().is_none(), "the alias write ran");
            assert_eq!(epoch, (7, 0));
            assert_eq!(backing.gpu_input_unchanged(epoch, &spans), Some(false));
            assert_eq!(proof.refusal(&backing), Some("generation_changed"));
        }
    }

    #[test]
    fn published_restore_harvests_before_capturing_the_new_epoch() {
        let maps = concurrent_host_maps();
        let backing = concurrent_host_backing(&maps, 0x20000);
        let spans = vec![(3, 0, 64)];
        let proof = RamGeneration::capture(spans.clone(), &backing).unwrap();
        backing.harvest_pending.set(true); // next submit or completed CPU wait
        assert_eq!(backing.gpu_input_epoch(&spans), None);
        assert_eq!(proof.restore_epoch(&backing), Ok((7, 0)));
        backing.backing.borrow().epoch.set(None); // off/check/unknown tracker
        assert_eq!(proof.restore_epoch(&backing), Err("unknown_generation"));
    }

    struct PendingEpoch {
        pages: PageImages,
        epoch: std::cell::Cell<Option<(u64, u64)>>,
        leased: std::cell::Cell<bool>,
    }
    impl Backing for PendingEpoch {
        fn gpu_input_epoch(&self, spans: &[(u32, u64, usize)]) -> Option<(u64, u64)> {
            for &(id, off, len) in spans {
                self.pages.check(id, off, len, false).ok()?;
            }
            self.epoch.get()
        }
        fn generation(&self, id: u32, off: u64, len: usize) -> Result<Option<u64>, String> {
            if self.leased.get() {
                Ok(None)
            } else {
                self.pages.generation(id, off, len)
            }
        }
        fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
            self.pages.check(id, off, len, write)
        }
        fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
            assert!(
                !self.leased.get(),
                "pending producer must never supply host RAM input"
            );
            self.pages.read(id, off, out)
        }
        fn write(&mut self, id: u32, off: u64, bytes: &[u8]) -> Result<(), String> {
            if let Some((sync, host)) = self.epoch.get() {
                self.epoch.set(Some((sync, host + 1)));
            }
            self.pages.write(id, off, bytes)
        }
    }
    #[test]
    fn native_retains_reload_sampling_and_completion_boundaries_only_with_proof() {
        let maps = keyed_maps();
        let backing = PendingEpoch {
            pages: keyed_pages(),
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(true),
        };
        let mut target = super::super::host_tests::resident_fixture(1);
        target.ctx = 1;
        target.surface.base = 0x4000;
        target.surface.bytes = 4096;
        target.input_epoch = Some((7, 0));
        let boundaries = [
            "acquire_mem",
            "depth_switch_or_cpu_change",
            "attachment_switch",
            "acquire_mem",
            "attachment_switch",
            "acquire_mem",
            "attachment_switch",
            "acquire_mem",
            "eop_label",
            "guest_label",
            "submit_completion",
        ];
        let retained = || {
            boundaries
                .iter()
                .filter(|reason| {
                    colour_retention_boundary(reason, &target, &vec![], &maps, &backing).unwrap()
                })
                .count()
        };
        assert_eq!(
            retained(),
            11,
            "reloads, attachment switches and completed publications can keep native colour"
        );
        backing.epoch.set(None);
        assert_eq!(
            retained(),
            0,
            "stale or absent harvest cannot authorize retention"
        );
        backing.epoch.set(Some((7, 1)));
        assert_eq!(
            retained(),
            0,
            "a guest store after LOAD revokes every candidate"
        );
        for reason in ["submit_end", "context_destroy", "mapping_change"] {
            // No map lookup or provenance query for an unused version. Even
            // unavailable input mapping must leave ordinary publication alone.
            assert!(!colour_retention_boundary(
                reason,
                &target,
                &vec![],
                &Mappings::default(),
                &backing
            )
            .unwrap());
        }
    }

    #[test]
    fn published_colour_reuse_requires_exact_identity_and_unchanged_tracker() {
        let mut maps = keyed_maps();
        let mut backing = PendingEpoch {
            pages: keyed_pages(),
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(false),
        };
        let mut target = super::super::host_tests::resident_fixture(1);
        target.ctx = 1;
        target.surface.base = 0x4000;
        target.surface.bytes = 4096;
        target.deferred = true;
        target.input_epoch = backing.gpu_input_epoch(&[(3, 0, 4096)]);
        let input = ColourInput {
            table: maps.shared_entries(1).unwrap(),
            spans: maps.read_segments(1, 0x4000, 4096).unwrap(),
            target,
        };
        let surface = input.target.surface.clone();
        let hit = |maps: &Mappings, backing: &PendingEpoch, ctx, surface: &_, swap| {
            input.reusable(maps, backing, ctx, surface, swap).unwrap()
        };
        assert!(hit(&maps, &backing, 1, &surface, 1));
        // Outstanding eager publication makes byte generations unknown; the
        // submit-local external-writer proof still permits ordered native reuse.
        backing.leased.set(true);
        assert!(hit(&maps, &backing, 1, &surface, 1));
        assert!(!hit(&maps, &backing, 1, &surface, 0));
        assert!(!hit(&maps, &backing, 2, &surface, 1));
        let mut changed = surface.clone();
        changed.levels[0].height += 1;
        assert!(!hit(&maps, &backing, 1, &changed, 1));
        // An equal-value guest store is still a mutation, including via aliases.
        maps.write(&mut backing, 1, 0x8000, &[0]).unwrap();
        assert!(!hit(&maps, &backing, 1, &surface, 1));
        backing.epoch.set(Some((8, 0))); // CPU acquire revokes the old input epoch.
        assert!(!hit(&maps, &backing, 1, &surface, 1));
        backing.epoch.set(None); // off/check/incomplete tracking
        assert!(!hit(&maps, &backing, 1, &surface, 1));
        backing.epoch.set(Some((7, 0)));
        maps.attr(1, 0x4000, 4096, GPU_READ).unwrap();
        assert!(!hit(&maps, &backing, 1, &surface, 1));
        maps.attr(1, 0x4000, 4096, GPU_READ | GPU_WRITE).unwrap();
        assert!(hit(&maps, &backing, 1, &surface, 1));
        let mut unknown_input = input.target.clone();
        unknown_input.input_epoch = None;
        assert!(!colour_input_unchanged(&unknown_input, &maps, &backing).unwrap());
        maps.unmap(1, 0x4000, 4096).unwrap();
        maps.map(
            1,
            Map {
                va: 0x4000,
                size: 4096,
                backing: 4,
                backing_offset: 0,
                attr: GPU_READ | GPU_WRITE,
            },
        )
        .unwrap();
        assert!(!hit(&maps, &backing, 1, &surface, 1));
    }
    #[test]
    fn published_colour_rejects_producer_db_write_aliases_despite_unchanged_epoch() {
        let maps = keyed_maps();
        let backing = PendingEpoch {
            pages: keyed_pages(),
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(true),
        };
        let mut target = super::super::host_tests::resident_fixture(1);
        target.ctx = 1;
        target.surface.base = 0x4000;
        target.surface.bytes = 256;
        target.input_epoch = backing.gpu_input_epoch(&[(3, 0, 256)]);
        for z_alias in [false, true] {
            for stencil_alias in [false, true] {
                // Distinct VAs can partially overlap the colour's physical
                // storage. No HTILE is needed to reproduce the DB/CB hazard.
                let mut depth = keyed_depth(if z_alias { 0x8080 } else { 0xc000 });
                depth.frame.surface.bytes = 128;
                let mut stencil = depth.frame.surface.clone();
                stencil.base = if stencil_alias { 0x8080 } else { 0x10000 };
                stencil.bytes = 64;
                depth.frame.stencil = Some(StencilFrame {
                    read_base: stencil.base,
                    surface: stencil,
                    tiled: Vec::new(),
                });
                // LOAD flags may be read-only even when later pending draws
                // write. Use the interval's effective writes, as sealing does.
                depth.frame.write_depth = false;
                depth.frame.write_stencil = false;
                for (z_write, stencil_write) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let writes = depth_write_spans(&maps, &depth, z_write, stencil_write).unwrap();
                    assert!(colour_input_unchanged(&target, &maps, &backing).unwrap());
                    assert_eq!(
                        colour_output_retainable(&target, &writes, &maps, &backing).unwrap(),
                        !(z_alias && z_write || stencil_alias && stencil_write),
                        "Z alias={z_alias} write={z_write}; S8 alias={stencil_alias} write={stencil_write}"
                    );
                }
            }
        }
    }
    #[test]
    fn raw_d32_following_draws_validate_metadata_provenance_without_host_alias_join() {
        let (maps, pages, draw, mut producer, h) = res3_depth_sequence();
        let mut backing = PendingEpoch {
            pages,
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(false),
        };
        let key = depth_key(&maps, &producer).unwrap().unwrap();
        producer.input_epoch = Some((7, 0));
        let freshness = DepthFreshness::producer(&key, &producer, &backing)
            .unwrap()
            .unwrap();
        backing.leased.set(true); // eager GPU publication; no RAM snapshot is readable
        let mut active =
            incoming_depth(3, &draw, &producer.frame.surface, Some(h), 1920, 1088, None)
                .ok()
                .unwrap();
        active.frame.htile = producer.frame.htile.clone();
        active.input_epoch = producer.input_epoch;
        let requested = depth_key(&maps, &active).unwrap().unwrap();
        active.htile_provenance = Some(DepthProvenance {
            key: requested.clone(),
            freshness,
        });
        assert!(active.frame.attachment.is_none());
        let in_flight = requested
            .planes
            .iter()
            .flatten()
            .map(|&(id, off, len)| (id, off, off + len as u64))
            .collect();
        let guarded = DrawBacking::new(&mut backing, vec![], in_flight);
        for _ in 0..6 {
            // returning Celeste D32 pass keeps all following draws batched
            assert!(active_depth_metadata_unchanged(&maps, &guarded, &active)
                .ok()
                .unwrap());
            assert!(!guarded.blocked());
        }
        // The old RAM comparison turns the avoided HTILE join into host_read_alias.
        assert!(active
            .frame
            .htile
            .as_ref()
            .unwrap()
            .unchanged(&maps, &guarded, 3)
            .is_err());
        assert!(guarded.blocked());
        drop(guarded);
        for epoch in [None, Some((8, 0)), Some((7, 1))] {
            backing.epoch.set(epoch);
            let guarded = DrawBacking::new(&mut backing, vec![], vec![]);
            assert!(!active_depth_metadata_unchanged(&maps, &guarded, &active)
                .ok()
                .unwrap());
            assert!(!guarded.blocked());
        }
        backing.epoch.set(Some((7, 0)));
        let mut remapped = Mappings::default();
        remapped.create(3).unwrap();
        for m in maps.entries(3).unwrap().iter() {
            remapped.map(3, m.clone()).unwrap();
        }
        let guarded = DrawBacking::new(&mut backing, vec![], vec![]);
        assert!(
            !active_depth_metadata_unchanged(&remapped, &guarded, &active)
                .ok()
                .unwrap()
        );
        assert!(!guarded.blocked());
    }
    #[test]
    fn res3_acquire_switches_preserve_producer_provenance_and_s8_disabled_htile() {
        let (maps, pages, draw, mut producer, h) = res3_depth_sequence();
        let mut backing = PendingEpoch {
            pages,
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(false),
        };
        let key = depth_key(&maps, &producer).unwrap().unwrap();
        let spans: Vec<_> = key.planes.iter().flatten().copied().collect();
        producer.input_epoch = backing.gpu_input_epoch(&spans);
        backing.leased.set(true); // begin_gpu_write happens BEFORE index_depth_output.
        assert!(
            DepthFreshness::capture(&key, &backing).unwrap().is_none(),
            "res3 seal-time RAM generation refusal reproduced"
        );
        let freshness = DepthFreshness::producer(&key, &producer, &backing)
            .unwrap()
            .unwrap();
        let incoming = incoming_depth(3, &draw, &producer.frame.surface, Some(h), 1920, 1088, None)
            .ok()
            .unwrap();
        let requested = depth_key(&maps, &incoming).unwrap().unwrap();
        assert_ne!(key, requested);
        assert!(key.stencil.is_some());
        assert!(requested.stencil.is_none());
        assert!(key.can_reattach_to(&requested));
        assert!(key.can_project_z_to(&requested));
        for (index, mut incompatible) in [
            requested.clone(),
            requested.clone(),
            requested.clone(),
            requested.clone(),
            requested.clone(),
        ]
        .into_iter()
        .enumerate()
        {
            match index {
                0 => incompatible.ctx += 1,
                1 => incompatible.table = std::sync::Arc::new((*requested.table).clone()),
                2 => incompatible.planes[0][0].1 += 4,
                3 => incompatible.planes.last_mut().unwrap()[0].1 += 4,
                _ => incompatible.width += 1,
            }
            assert!(!key.can_project_z_to(&incompatible));
        }
        let mut engine = DrawEngine::default();
        engine.retain_planned_depth(PlannedDepth {
            key: key.clone(),
            depth: producer,
            freshness,
            host_charge: None,
        });
        engine.residency.depths[0]
            .depth
            .frame
            .htile
            .as_mut()
            .unwrap()
            .state = htile::State::UniformClear(0.75f32.to_bits());
        assert!(
            engine.planned_depth_for(&requested).is_some(),
            "native Z projection also preserves a logical clear"
        );
        engine.residency.depths[0]
            .depth
            .frame
            .htile
            .as_mut()
            .unwrap()
            .state = htile::State::Expanded;
        assert_eq!(engine.resident_stats.depth_retained, 1);
        assert!(engine
            .resident_stats
            .fields_since(&ResidentStats::default())
            .contains("depth_retained=1"));
        // res3's four acquire_mem / three attachment_switch boundaries precede
        // the D32 reattachment; none is a CPU acquire or a completion cut.
        for reason in [
            "acquire_mem",
            "attachment_switch",
            "acquire_mem",
            "attachment_switch",
            "acquire_mem",
            "attachment_switch",
            "acquire_mem",
        ] {
            assert!(lazy_boundary(reason));
            engine
                .index_depth_output(None, None, None, &vec![(0, 1, 4)], &vec![], &maps, &backing)
                .unwrap();
            let saved = engine
                .planned_depth_for(&requested)
                .expect("producer survives GPU-only boundaries");
            assert!(saved.freshness.unchanged(&requested, &backing).unwrap());
        }
        // Read barriers remain armed independently of native provenance.
        let guarded = DrawBacking::new(
            &mut backing,
            spans
                .iter()
                .map(|&(id, off, len)| (id, off, off + len as u64))
                .collect(),
            vec![],
        );
        assert!(guarded.generation(0, spans[0].1, 4).unwrap().is_none());
        assert!(guarded.guard(0, spans[0].1, 4).is_err());
        assert_eq!(guarded.gpu_input_epoch(&spans), Some((7, 0)));
        drop(guarded);
        let saved = engine.planned_depth_for(&requested).unwrap();
        backing.epoch.set(None); // unknown, off/check or revoked tracker
        assert_eq!(
            saved
                .freshness
                .restore_refusal(&requested, &backing)
                .unwrap(),
            Some("unknown_generation_at_restore")
        );
        backing.epoch.set(Some((8, 0))); // real CPU memory acquire, even with no byte difference
        assert_eq!(
            saved
                .freshness
                .restore_refusal(&requested, &backing)
                .unwrap(),
            Some("generation_changed")
        );
        backing.epoch.set(Some((7, 0)));
        backing.write(0, spans[0].1, &[0; 4]).unwrap(); // equal-value physical alias write
        assert_eq!(
            saved
                .freshness
                .restore_refusal(&requested, &backing)
                .unwrap(),
            Some("generation_changed")
        );
        // A refused candidate reports its reason without losing another
        // disjoint producer. This goes through the actual admission path.
        let refused = engine.residency.depths[0].depth.clone();
        engine
            .index_depth_output(
                Some(refused),
                None,
                Some("native_residency_pressure"),
                &vec![],
                &vec![],
                &maps,
                &backing,
            )
            .unwrap();
        assert_eq!(
            engine
                .resident_stats
                .depth_refused
                .get("native_residency_pressure"),
            Some(&1)
        );
        assert_eq!(engine.residency.depths.len(), 1);
        engine.clear_planned_depths("eop_label"); // EOP publication/recovery cut
        assert!(engine.planned_depth_for(&requested).is_none());
        assert_eq!(
            engine.resident_stats.depth_released.get("eop_label"),
            Some(&1)
        );
        let fields = engine
            .resident_stats
            .fields_since(&ResidentStats::default());
        assert!(fields.contains("depth_released={\"eop_label\": 1}"));
        assert!(engine
            .resident_stats
            .fields_since(&engine.resident_stats)
            .contains("depth_released={}"));
    }
    #[test]
    fn depth_lifecycle_counts_overlap_cancellation_and_context_retirement() {
        let (maps, pages, _, depth, _) = planned_htile_depth();
        let mut engine = DrawEngine::default();
        engine.retain_planned_depth(saved_depth(&maps, &pages, depth.clone()));
        let write = vec![engine.residency.depths[0].key.planes[0][0]];
        engine
            .index_depth_output(None, None, None, &write, &vec![], &maps, &pages)
            .unwrap();
        assert!(engine.residency.depths.is_empty());
        engine.retain_planned_depth(saved_depth(&maps, &pages, depth.clone()));
        engine.discard_pending();
        assert!(engine.residency.depths.is_empty());
        engine.retain_planned_depth(saved_depth(&maps, &pages, depth.clone()));
        engine.forget_resident_context(depth.ctx);
        assert!(engine.residency.depths.is_empty());
        assert_eq!(engine.resident_stats.depth_retained, 3);
        for reason in ["overlapping_write", "cancelled", "context_retired"] {
            assert_eq!(engine.resident_stats.depth_released.get(reason), Some(&1));
        }
    }

    #[test]
    fn live_celeste_d32_htile_d32s8_d32_reattaches_a_smaller_colour_extent() {
        let (_, _, mut a, _, _) = planned_htile_depth();
        let tables = Tables::liverpool(RowSize::Kib2);
        let layout = opgpu_tiling::Layout::new(
            &tables,
            opgpu_tiling::Surface {
                tile_index: 0,
                element_bytes: 4,
                pitch: 2048,
                height: 1152,
            },
        )
        .unwrap();
        let banks = layout.macro_geometry().unwrap().banks;
        a.depth.target = Some(state::DepthTarget {
            z_info: 0xa0000003,
            stencil_info: 0x20000001, // Declared S8 is inactive for D32.
            depth_info: 0xc40
                | banks.bank_width.trailing_zeros() << 13
                | banks.bank_height.trailing_zeros() << 15
                | banks.macro_aspect.trailing_zeros() << 17
                | (banks.banks.trailing_zeros() - 1) << 19,
            z_read_base: 0x8056b00,
            z_write_base: 0x8056b00,
            stencil_read_base: 0xdead0001,
            stencil_write_base: 0xbeef0001,
            size: 0x478ff,
            slice: 0x8fff,
            view: 0,
            htile_base: 0x8054400,
        });
        let mut b = a.clone();
        b.depth.depth_control |= 1;
        b.depth.target = Some(state::DepthTarget {
            z_info: 3 | (5 << 20),
            stencil_info: 1 | (5 << 20),
            depth_info: 0xc20,
            z_read_base: 0x8100000,
            z_write_base: 0x8100000,
            stencil_read_base: 0x8054700,
            stencil_write_base: 0x8054700,
            size: (1920 / 8 - 1) | ((1088 / 8 - 1) << 11),
            slice: 1920 * 1088 / 64 - 1,
            ..a.depth.target.unwrap()
        });
        assert_eq!(depth_format(&a), opgpu_vulkan::DepthFormat::D32);
        assert_eq!(depth_format(&b), opgpu_vulkan::DepthFormat::D32S8);
        let mut regs = opgpu_pm4::ShadowRegs::new();
        regs.write(reg::DB_HTILE_SURFACE, [8]).unwrap();
        regs.write(reg::DB_DEPTH_CLEAR, [0.75f32.to_bits()])
            .unwrap();
        let h = htile::Layout::resolve(&regs, &a).ok().flatten().unwrap();
        let az = resolve_depth(&a).ok().flatten().unwrap();
        let bz = resolve_depth(&b).ok().flatten().unwrap();
        let bs = resolve_stencil(&b).ok().unwrap();
        assert_eq!((az.levels[0].pitch, az.levels[0].height), (2048, 1152));
        assert_eq!(az.bytes, 9_437_184);
        assert_eq!(h.bytes, 196_608);
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        let mut pages = PageImages::default();
        for (id, va, bytes) in [
            (3, az.base, az.bytes),
            (4, h.base, h.bytes as u64),
            (5, bz.base, bz.bytes),
            (6, bs.base, bs.bytes),
            (3, 0x830000000, az.bytes),
            (4, 0x840000000, h.bytes as u64),
        ] {
            maps.map(
                1,
                Map {
                    va,
                    size: bytes,
                    backing: id,
                    backing_offset: 0,
                    attr: GPU_READ | GPU_WRITE,
                },
            )
            .unwrap();
        }
        for (id, bytes) in [
            (3, az.bytes),
            (4, h.bytes as u64),
            (5, bz.bytes),
            (6, bs.bytes),
        ] {
            pages
                .insert(
                    id,
                    0,
                    if id == 4 {
                        htile::EXPANDED.to_le_bytes().repeat(bytes as usize / 4)
                    } else {
                        vec![0; bytes as usize]
                    },
                )
                .unwrap();
        }
        let load =
            |d: &DrawState, surface: &opgpu_surface::resolve::Resolved, htile| ResidentDepth {
                input_epoch: None,
                htile_provenance: None,
                frame: DepthFrame::load(
                    &maps,
                    &pages,
                    1,
                    d,
                    surface.clone(),
                    htile,
                    surface.levels[0].pitch,
                    surface.levels[0].height,
                    &mut HostStats::default(),
                    true,
                    None,
                )
                .ok()
                .unwrap(),
                ctx: 1,
                read_base: u64::from(d.depth.target.unwrap().z_read_base) << 8,
                versions: vec![],
                revision: pages.revision(),
                aliases: vec![],
                dirty: true,
            };
        let mut engine = DrawEngine::default();
        engine
            .residency
            .depths
            .push(saved_depth(&maps, &pages, load(&a, &az, Some(h))));
        engine
            .residency
            .depths
            .push(saved_depth(&maps, &pages, load(&b, &bz, None)));
        // The intermediate S8 registers remain programmed, but its test is off.
        let mut again = a.clone();
        again.targets.push(state::ColorTarget {
            slot: 0,
            base: 0x8500000,
            pitch: 1920 / 8 - 1,
            slice: 1920 * 1088 / 64 - 1,
            view: 0,
            info: 10 << 2,
            attrib: 5,
            blend: 0,
            write_mask: 15,
        });
        // Live preparation chooses the CB level for a colour pass, while the
        // depth-only producer above used its DB level. Resolve both statements
        // instead of supplying an independently authored key or native extent.
        let colour = opgpu_surface::resolve::color_target(&tables, &again.targets[0]).unwrap();
        let (width, height) = (colour.levels[0].pitch, colour.levels[0].height);
        assert_eq!((width, height), (1920, 1088));
        again.depth.target.as_mut().unwrap().stencil_read_base =
            b.depth.target.unwrap().stencil_read_base;
        again.depth.target.as_mut().unwrap().stencil_write_base =
            b.depth.target.unwrap().stencil_write_base;
        for alias in [false, true] {
            let mut draw = again.clone();
            if alias {
                let target = draw.depth.target.as_mut().unwrap();
                target.z_read_base = 0x8300000;
                target.z_write_base = 0x8300000;
                target.htile_base = 0x8400000;
            }
            let surface = resolve_depth(&draw).ok().flatten().unwrap();
            let h = htile::Layout::resolve(&regs, &draw).ok().flatten().unwrap();
            let incoming =
                incoming_depth(1, &draw, &surface, Some(h), width, height, pages.revision())
                    .ok()
                    .unwrap();
            let key = depth_key(&maps, &incoming).unwrap().unwrap();
            // Only the native extent differs. The complete physical DB/HTILE
            // identity, layout and freshness remain mandatory.
            let producer = &engine.residency.depths[0].key;
            assert_ne!(key, *producer);
            assert!(producer.same_surface(&key));
            assert_eq!((producer.width, producer.height), (2048, 1152));
            assert_eq!((key.width, key.height), (1920, 1088));
            assert!(producer.can_reattach_to(&key));
            assert!(
                !key.can_reattach_to(producer),
                "a crop cannot supply missing pixels"
            );
            assert_eq!(
                engine
                    .residency
                    .depths
                    .iter()
                    .position(|e| e.key.can_reattach_to(&key)),
                Some(0),
                "the D32S8 switch must preserve the larger D32 producer"
            );
            assert_ne!(key, engine.residency.depths[1].key);
            assert!(!engine.residency.depths[1].key.can_reattach_to(&key));
            assert!(engine.residency.depths[0]
                .freshness
                .unchanged(&key, &pages)
                .unwrap());
            let diagnostic =
                engine.depth_key_diagnostic(&maps, 1, &draw, &surface, Some(h), width, height);
            assert!(diagnostic.contains("requested_surface_key=Some(SurfaceKey"));
            assert!(diagnostic.contains("retained_surface_keys=[SurfaceKey"));
            assert!(diagnostic.contains("table_identity:"));
            assert!(diagnostic.contains("htile_bytes:"));
            assert!(diagnostic.contains("width: 2048, height: 1152"));
            assert!(diagnostic.contains("width: 1920, height: 1088"));
        }
        // Equal-value stores through an alias still make the retained version stale.
        maps.write(&mut pages, 1, 0x830000000, &[0; 4]).unwrap();
        let saved = &engine.residency.depths[0];
        assert!(!saved.freshness.unchanged(&saved.key, &pages).unwrap());
        // Exercise the live lookup as well: after finding the larger A image,
        // freshness must reject it before any GPU import. Exact-extent lookup
        // incorrectly reports no_matching_version instead.
        assert_eq!(
            engine
                .restore_planned_depth(&maps, &pages, 1, &again, &az, Some(h), width, height)
                .ok()
                .unwrap(),
            Some("generation_changed")
        );
        // Refused or invalidated larger producers must retain their specific
        // reason for a smaller request, even after the native owner is gone.
        let rejected = engine.residency.depths.remove(0).key;
        engine
            .residency
            .reject_depth(rejected, "unknown_generation_at_seal");
        assert_eq!(
            engine
                .restore_planned_depth(&maps, &pages, 1, &again, &az, Some(h), width, height)
                .ok()
                .unwrap(),
            Some("unknown_generation_at_seal")
        );
        let diagnostic = engine.depth_key_diagnostic(&maps, 1, &again, &az, Some(h), width, height);
        assert!(diagnostic.contains("rejected_surface_keys=[(SurfaceKey"));
        assert!(diagnostic.contains("unknown_generation_at_seal"));
        assert!(diagnostic.contains("width: 2048, height: 1152"));
        assert!(diagnostic.contains("width: 1920, height: 1088"));
    }
    fn keyed_maps() -> Mappings {
        let mut maps = Mappings::default();
        maps.create(1).unwrap();
        for (va, backing) in [(0x4000, 3), (0x8000, 3), (0xc000, 4), (0x10000, 5)] {
            maps.map(
                1,
                Map {
                    va,
                    size: 4096,
                    attr: GPU_READ | GPU_WRITE,
                    backing,
                    backing_offset: 0,
                },
            )
            .unwrap();
        }
        for (va, backing_offset) in [(0x14000, 0), (0x14800, 2048)] {
            maps.map(
                1,
                Map {
                    va,
                    size: 2048,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 3,
                    backing_offset,
                },
            )
            .unwrap();
        }
        maps
    }
    fn keyed_pages() -> PageImages {
        let mut pages = PageImages::default();
        for id in [3, 4, 5, 6] {
            pages.insert(id, 0, vec![0; 16384]).unwrap();
        }
        pages
    }
    #[test]
    fn depth_keys_retain_a_b_a_and_canonical_aliases_without_extent_identity() {
        let maps = keyed_maps();
        let a = keyed_depth(0x4000);
        let b = keyed_depth(0xc000);
        let alias = keyed_depth(0x8000);
        let key = |d: &ResidentDepth| depth_key(&maps, d).unwrap().unwrap();
        assert!(key(&a) == key(&alias), "VA aliases share physical identity");
        assert!(
            key(&a) == key(&keyed_depth(0x14000)),
            "MAP fragment boundaries do not change physical identity"
        );
        assert!(
            key(&a) != key(&b),
            "identical extents have independent authority"
        );
        let mut store = Store::default();
        let pages = keyed_pages();
        store.depths.push(PlannedDepth {
            host_charge: None,
            key: key(&a),
            depth: a.clone(),
            freshness: DepthFreshness::capture(&key(&a), &pages).unwrap().unwrap(),
        });
        store.depths.push(PlannedDepth {
            host_charge: None,
            key: key(&b),
            freshness: DepthFreshness::capture(&key(&b), &pages).unwrap().unwrap(),
            depth: b,
        });
        assert_eq!(
            store.depths.iter().filter(|e| e.key == key(&alias)).count(),
            1
        );
        assert_eq!(store.depths.len(), 2);
        // An incompatible overlapping colour/HTILE write removes only its
        // transitive input owner; disjoint B still has a usable version.
        let mut engine = DrawEngine::default();
        engine.residency = store;
        engine
            .index_depth_output(None, None, None, &vec![(3, 32, 4)], &vec![], &maps, &pages)
            .unwrap();
        assert_eq!(engine.residency.depths.len(), 1);
        assert_eq!(engine.residency.depths[0].depth.read_base, 0xc000);
    }
    fn planned_htile_depth() -> (
        Mappings,
        PageImages,
        DrawState,
        ResidentDepth,
        htile::Layout,
    ) {
        let mut maps = keyed_maps();
        for va in [0x20000, 0x24000] {
            maps.map(
                1,
                Map {
                    va,
                    size: 16384,
                    attr: GPU_READ | GPU_WRITE,
                    backing: 6,
                    backing_offset: 0,
                },
            )
            .unwrap();
        }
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
        d.targets.clear();
        d.depth.depth_control = 0x76;
        d.depth.target = Some(state::DepthTarget {
            z_info: 3 | (2 << 20) | (1 << 29),
            stencil_info: 1 << 29,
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
        let mut depth = keyed_depth(0x4000);
        depth.frame.htile = Some(htile::Frame {
            layout,
            clear: None,
            baseline: htile::EXPANDED.to_le_bytes().repeat(layout.bytes / 4),
            state: htile::State::Expanded,
        });
        let mut pages = keyed_pages();
        pages
            .write(6, 0, &depth.frame.htile.as_ref().unwrap().baseline)
            .unwrap();
        (maps, pages, d, depth, layout)
    }
    fn completed_htile_load_refuses_without_fault(clear: bool) {
        // Authored D32S8 geometry with independent Z, S8 and HTILE spans,
        // including the 196608-byte metadata extent from the cf1 failure.
        let (maps, mut pages, mut draw, mut producer, layout) = res3_depth_sequence();
        draw.depth.depth_control |= 1; // keep the producer's S8 plane enabled
        if clear {
            maps.write(
                &mut pages,
                producer.ctx,
                layout.base,
                &vec![0; layout.bytes],
            )
            .unwrap();
            producer.frame = DepthFrame::load(
                &maps,
                &pages,
                producer.ctx,
                &draw,
                producer.frame.surface.clone(),
                Some(layout),
                producer.frame.width,
                producer.frame.height,
                &mut HostStats::default(),
                true,
                None,
            )
            .ok()
            .unwrap();
            assert!(producer.frame.htile.as_ref().unwrap().clear.is_some());
        }
        let frame = producer.frame.clone();
        let backing = PendingEpoch {
            pages,
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(false),
        };
        let key = depth_key(&maps, &producer).unwrap().unwrap();
        let spans: Spans = key.planes.iter().flatten().copied().collect();
        producer.input_epoch = backing.gpu_input_epoch(&spans);
        let saved = saved_depth(&maps, &backing, producer);
        let completed = RamGeneration::capture_published(spans.clone(), &backing, || {
            backing.gpu_input_unchanged(saved.depth.input_epoch.unwrap(), &spans) == Some(true)
        })
        .unwrap();
        let mut engine = DrawEngine {
            mode: GpuMode::Faithful,
            ..Default::default()
        };
        engine.residency.depths.push(saved);
        // The real completion-promotion path refuses before requiring a native
        // token or GPU. No command recorder is needed for this regression.
        engine.retain_completed_attachments(&maps, &backing);
        assert!(engine.residency.depths.is_empty());
        assert!(engine.residency.cross_submit.is_empty());
        assert_eq!(
            engine.resident_stats.cross_submit_refusals.get("htile"),
            Some(&1)
        );
        assert_eq!(completed.refusal(&backing), None);
        // A subsequent submit with exactly the same surface and generations
        // takes the ordinary LOAD, including metadata clear interpretation.
        assert_eq!(
            engine
                .restore_planned_depth(
                    &maps,
                    &backing,
                    3,
                    &draw,
                    &frame.surface,
                    Some(layout),
                    frame.width,
                    frame.height,
                )
                .ok()
                .unwrap(),
            Some("no_matching_version")
        );
        assert!(engine.depth_resident.is_none());
        let loaded = DepthFrame::load(
            &maps,
            &backing,
            3,
            &draw,
            frame.surface,
            Some(layout),
            frame.width,
            frame.height,
            &mut HostStats::default(),
            true,
            None,
        )
        .ok()
        .unwrap();
        let plan = loaded
            .transfer_plan(loaded.width, loaded.height, true)
            .unwrap();
        plan.validate_depth(depth_format(&draw), loaded.width, loaded.height)
            .unwrap();
        assert_eq!(plan.depth_clear.is_some(), clear);
        assert_eq!(plan.htile_bytes, layout.bytes);
        assert_eq!(completed.refusal(&backing), None);
        assert_eq!(engine.resident_stats.cross_submit_reuses, 0);
        assert_eq!(engine.resident_stats.cross_submit_load_bytes_avoided, 0);
    }
    #[test]
    fn cross_submit_completed_htile_depth_load_falls_back_without_fault() {
        completed_htile_load_refuses_without_fault(false);
    }
    #[test]
    fn cross_submit_completed_depth_clear_load_falls_back_without_fault() {
        completed_htile_load_refuses_without_fault(true);
    }

    fn saved_depth(maps: &Mappings, backing: &impl Backing, depth: ResidentDepth) -> PlannedDepth {
        let key = depth_key(maps, &depth).unwrap().unwrap();
        let freshness = DepthFreshness::capture(&key, backing).unwrap().unwrap();
        PlannedDepth {
            host_charge: None,
            key,
            depth,
            freshness,
        }
    }
    fn assert_planned_reload(
        maps: &Mappings,
        backing: &impl Backing,
        d: &DrawState,
        saved: PlannedDepth,
        layout: htile::Layout,
    ) {
        let frame = saved.depth.frame.clone();
        let mut engine = DrawEngine {
            mode: GpuMode::Faithful,
            ..Default::default()
        };
        engine.residency.depths.push(saved);
        // No GPU is installed: accepting this candidate would reach the import
        // path and panic, so this exercises the actual restore admission guard.
        engine
            .restore_planned_depth(
                maps,
                backing,
                1,
                d,
                &frame.surface,
                Some(layout),
                frame.width,
                frame.height,
            )
            .unwrap_or_else(|_| panic!("restore"));
        assert!(engine.depth_resident.is_none());
        assert_eq!(engine.resident_stats.hits, 0);
    }
    #[test]
    fn accepted_htile_reattachments_count_without_sealed_metadata_overlap() {
        let (maps, _, _, depth, layout) = planned_htile_depth();
        let mut engine = DrawEngine::default();
        let before = engine.resident_stats.clone();
        assert!(!engine.sealed_overlap(&maps, depth.ctx, layout.base, layout.bytes as u64));
        for _ in 0..3 {
            engine.accept_depth_reattachment(depth.clone());
        }
        assert_eq!(engine.resident_stats.htile_joins_avoided, 3);
        assert_eq!(engine.resident_stats.hits, 3);
        let mut plain = depth;
        plain.frame.htile = None;
        engine.accept_depth_reattachment(plain);
        assert_eq!(engine.resident_stats.htile_joins_avoided, 3);
        assert_eq!(engine.resident_stats.hits, 4);
        assert!(engine
            .resident_stats
            .fields_since(&before)
            .contains("htile_joins_avoided=3"));
        let after = engine.resident_stats.clone();
        assert!(engine
            .resident_stats
            .fields_since(&after)
            .contains("htile_joins_avoided=0"));
    }
    #[test]
    fn htile_reload_explains_rejected_producer_and_current_freshness() {
        let (maps, mut pages, d, depth, layout) = planned_htile_depth();
        let frame = depth.frame.clone();
        let mut engine = DrawEngine::default();
        let key = depth_key(&maps, &depth).unwrap().unwrap();
        engine
            .residency
            .reject_depth(key, "unknown_generation_at_seal");
        let reason = engine
            .restore_planned_depth(
                &maps,
                &pages,
                1,
                &d,
                &frame.surface,
                Some(layout),
                frame.width,
                frame.height,
            )
            .unwrap_or_else(|_| panic!("restore"));
        assert_eq!(reason, Some("unknown_generation_at_seal"));
        engine
            .residency
            .depths
            .push(saved_depth(&maps, &pages, depth));
        pages.write(6, 0, &[0; 4]).unwrap();
        let reason = engine
            .restore_planned_depth(
                &maps,
                &pages,
                1,
                &d,
                &frame.surface,
                Some(layout),
                frame.width,
                frame.height,
            )
            .unwrap_or_else(|_| panic!("restore"));
        assert_eq!(reason, Some("generation_changed"));
        assert_eq!(
            engine.resident_stats.htile_joins_avoided, 0,
            "misses never count as avoided work"
        );
        let before = engine.resident_stats.clone();
        engine
            .resident_stats
            .htile_join_fallbacks
            .insert("generation_changed", 2);
        assert!(engine
            .resident_stats
            .fields_since(&before)
            .contains("htile_join_fallbacks={\"generation_changed\": 2}"));
    }
    #[test]
    fn cropped_readonly_fast_clear_cannot_reattach_for_depth_writes() {
        let (maps, pages, d, mut depth, layout) = planned_htile_depth();
        assert!(z_write(&d));
        assert!(depth.frame.width < depth.frame.surface.levels[0].pitch);
        depth.frame.write_depth = false;
        let h = depth.frame.htile.as_mut().unwrap();
        h.clear = Some(0.75f32.to_bits());
        h.state = htile::State::UniformClear(0.75f32.to_bits());
        assert!(
            h.planned_reusable(Some(layout)),
            "same clear bits alone are insufficient"
        );
        assert!(
            !retainable_depth(&depth),
            "do not reserve a partial expansion"
        );
        assert_planned_reload(&maps, &pages, &d, saved_depth(&maps, &pages, depth), layout);
    }
    #[test]
    fn planned_depth_guest_reclear_or_equal_write_through_alias_requires_reload() {
        for (va, data) in [
            (0x24000, vec![0; 16384]), // Guest re-clears A's HTILE after publication.
            (0x24000, htile::EXPANDED.to_le_bytes().to_vec()), // Equal-value CP write.
            (0x8000, vec![0; 4]),      // Equal-value Z write through another VA.
        ] {
            let (maps, mut pages, d, depth, layout) = planned_htile_depth();
            let saved = saved_depth(&maps, &pages, depth);
            assert!(saved.freshness.unchanged(&saved.key, &pages).unwrap());
            maps.write(&mut pages, 1, va, &data).unwrap();
            assert!(!saved.freshness.unchanged(&saved.key, &pages).unwrap());
            assert_planned_reload(&maps, &pages, &d, saved, layout);
        }
    }
    #[test]
    fn planned_depth_freshness_includes_readonly_stencil_and_all_htile_bytes() {
        let (maps, mut pages, _, mut depth, _) = planned_htile_depth();
        let mut stencil = depth.frame.surface.clone();
        stencil.base = 0x10000;
        depth.frame.stencil = Some(StencilFrame {
            surface: stencil,
            read_base: 0x10000,
            tiled: vec![],
        });
        depth.frame.write_stencil = false;
        for (id, off) in [(3, 4092), (5, 4092), (6, 16380)] {
            let saved = saved_depth(&maps, &pages, depth.clone());
            pages.write(id, off, &[0; 4]).unwrap();
            assert!(!saved.freshness.unchanged(&saved.key, &pages).unwrap());
        }
    }
    #[test]
    fn planned_depth_unknown_publication_generations_require_reload() {
        let (maps, mut pages, d, depth, layout) = planned_htile_depth();
        for id in [3, 6] {
            let saved = saved_depth(&maps, &pages, depth.clone());
            let guarded = DrawBacking::new(&mut pages, vec![(id, 0, 16384)], vec![]);
            assert!(DepthFreshness::capture(&saved.key, &guarded)
                .unwrap()
                .is_none());
            assert!(!saved.freshness.unchanged(&saved.key, &guarded).unwrap());
            assert_planned_reload(&maps, &guarded, &d, saved, layout);
        }
    }
    #[test]
    fn planned_depth_off_or_check_tracking_requires_reload_even_with_equal_bytes() {
        struct Untracked<'a>(&'a PageImages);
        impl Backing for Untracked<'_> {
            // Same unknown freshness contract as off/check transport tracking.
            fn check(&self, id: u32, off: u64, len: usize, write: bool) -> Result<(), String> {
                self.0.check(id, off, len, write)
            }
            fn read(&self, id: u32, off: u64, out: &mut [u8]) -> Result<(), String> {
                self.0.read(id, off, out)
            }
            fn write(&mut self, _: u32, _: u64, _: &[u8]) -> Result<(), String> {
                unreachable!()
            }
        }
        let (maps, pages, d, depth, layout) = planned_htile_depth();
        let saved = saved_depth(&maps, &pages, depth);
        let untracked = Untracked(&pages);
        assert!(DepthFreshness::capture(&saved.key, &untracked)
            .unwrap()
            .is_none());
        assert_planned_reload(&maps, &untracked, &d, saved, layout);
    }
    #[test]
    fn planned_depth_changes_since_proves_only_disjoint_granule_writes_clean() {
        let (maps, mut pages, _, depth, _) = planned_htile_depth();
        let mut saved = saved_depth(&maps, &pages, depth);
        pages.write(3, 8192, &[1; 4]).unwrap();
        assert!(saved.freshness.unchanged(&saved.key, &pages).unwrap());
        saved.freshness.revision = None;
        assert!(
            !saved.freshness.unchanged(&saved.key, &pages).unwrap(),
            "unknown history must reload"
        );
    }
    #[test]
    fn depth_keys_separate_d32s8_permissions_remaps_and_independent_write_planes() {
        let mut maps = keyed_maps();
        let a = keyed_depth(0x4000);
        let original = depth_key(&maps, &a).unwrap().unwrap();
        let mut combined = a.clone();
        let mut stencil = a.frame.surface.clone();
        stencil.base = 0x10000;
        stencil.source = opgpu_surface::resolve::Source::Stencil;
        combined.frame.stencil = Some(StencilFrame {
            surface: stencil,
            read_base: 0x10000,
            tiled: vec![],
        });
        assert!(original != depth_key(&maps, &combined).unwrap().unwrap());
        let mut distinct_write = a.clone();
        distinct_write.frame.surface.base = 0xc000;
        assert!(depth_key(&maps, &distinct_write).unwrap().is_none());
        // A read-only plane never needs writable MAP authority.
        distinct_write.frame.write_depth = false;
        assert!(original == depth_key(&maps, &distinct_write).unwrap().unwrap());
        maps.unmap(1, 0x4000, 4096).unwrap();
        maps.map(
            1,
            Map {
                va: 0x4000,
                size: 4096,
                attr: GPU_READ,
                backing: 3,
                backing_offset: 0,
            },
        )
        .unwrap();
        assert!(
            depth_key(&maps, &a).is_err(),
            "write permission revalidated on every use"
        );
        let mut readonly = a.clone();
        readonly.frame.write_depth = false;
        assert!(
            original != depth_key(&maps, &readonly).unwrap().unwrap(),
            "table replacement invalidates the epoch"
        );
    }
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
                host_charge: None,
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
                    host_charge: None,
                    version: 1,
                    image: Image::Colour(super::super::host_tests::resident_fixture(1)),
                    checks: vec![Check::new(&maps, 1, 0x4000, &[17; 128]).unwrap()],
                });
                assert!(store.conflicts(&planes[b..=b]));
                assert!(!store.conflicts(&[vec![(3, 128, 64)]]));
                // An already-conflicting cache cannot become reusable just
                // because the incoming draw happens to be disjoint.
                store.entries.push(Entry {
                    host_charge: None,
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
            host_charge: None,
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
            input_epoch: None,
            htile_provenance: None,
            ctx: 1,
            read_base: 0x4000,
            versions: vec![],
            revision: None,
            aliases: vec![],
            dirty: true,
            frame: DepthFrame {
                attachment: None,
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
                    state: htile::State::Expanded,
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
                host_charge: None,
                version: 1,
                image: Image::Depth(ResidentDepth {
                    input_epoch: None,
                    htile_provenance: None,
                    ctx: 1,
                    read_base: 0x4000,
                    versions: vec![],
                    revision: None,
                    aliases: vec![],
                    dirty: true,
                    frame: DepthFrame {
                        attachment: None,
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
            cross_submit: Vec::new(),
            published_colour: Vec::new(),
            depths: Vec::new(),
            depth_rejections: Vec::new(),
            entries: vec![
                Entry {
                    host_charge: None,
                    version: 1,
                    image: Image::Colour(a),
                    checks: vec![],
                },
                Entry {
                    host_charge: None,
                    version: 2,
                    image: Image::Colour(b),
                    checks: vec![],
                },
                Entry {
                    host_charge: None,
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
            host_charge: None,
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
                host_charge: None,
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
    #[test]
    fn native_sample_input_uses_tracker_without_reading_leased_ram_and_rejects_mutations() {
        let mut maps = keyed_maps();
        let mut backing = PendingEpoch {
            pages: keyed_pages(),
            epoch: std::cell::Cell::new(Some((7, 0))),
            leased: std::cell::Cell::new(true),
        };
        let mut target = super::super::host_tests::resident_fixture(1);
        target.ctx = 1;
        target.surface.base = 0x4000;
        target.surface.bytes = 4096;
        target.input_epoch = Some((7, 0));
        let input = ColourInput {
            target,
            table: maps.shared_entries(1).unwrap(),
            spans: maps.read_segments(1, 0x4000, 4096).unwrap(),
        };
        let alias = maps.read_segments(1, 0x8000, 1024).unwrap();
        assert_eq!(input.sampleable(&maps, &backing, 1, &alias), Some(true));
        assert_eq!(input.sampleable(&maps, &backing, 2, &alias), Some(false));
        assert_eq!(
            input.sampleable(&maps, &backing, 1, &vec![(3, 4, 1024)]),
            Some(false)
        );
        assert_eq!(
            input.sampleable(&maps, &backing, 1, &vec![(3, 0, 8192)]),
            Some(false)
        );
        assert_eq!(
            input.sampleable(&maps, &backing, 1, &vec![(4, 0, 1024)]),
            Some(false)
        );
        for epoch in [None, Some((8, 0)), Some((7, 1))] {
            backing.epoch.set(epoch);
            assert_eq!(input.sampleable(&maps, &backing, 1, &alias), Some(false));
        }
        backing.epoch.set(Some((7, 0)));
        // Equal-value guest write through another VA also revokes native reuse.
        maps.write(&mut backing, 1, 0x8000, &[0]).unwrap();
        assert_eq!(input.sampleable(&maps, &backing, 1, &alias), Some(false));
        backing.epoch.set(Some((7, 0)));
        maps.unmap(1, 0x4000, 4096).unwrap();
        maps.map(
            1,
            Map {
                va: 0x4000,
                size: 4096,
                backing: 4,
                backing_offset: 0,
                attr: GPU_READ | GPU_WRITE,
            },
        )
        .unwrap();
        assert_eq!(input.sampleable(&maps, &backing, 1, &alias), Some(false));
    }

    #[test]
    fn native_depth_projection_proves_all_producer_planes_and_falls_back_on_writes() {
        let maps = keyed_maps();
        let mut pages = keyed_pages();
        let mut producer = keyed_depth(0x4000);
        let mut stencil = producer.frame.surface.clone();
        stencil.base = 0xc000;
        producer.frame.stencil = Some(StencilFrame {
            read_base: stencil.base,
            surface: stencil,
            tiled: vec![],
        });
        producer.frame.write_stencil = true;
        let key = depth_key(&maps, &producer).unwrap().unwrap();
        let mut consumer = producer.clone();
        consumer.frame.stencil = None;
        consumer.frame.write_stencil = false;
        consumer.frame.width -= 1;
        let view = depth_key(&maps, &consumer).unwrap().unwrap();
        assert!(key.can_reattach_to(&view));
        assert!(!view.can_reattach_to(&key));
        for field in 0..6 {
            let mut changed = view.clone();
            match field {
                0 => changed.ctx += 1,
                1 => changed.table = std::sync::Arc::new((*view.table).clone()),
                2 => changed.planes[0][0].1 += 4,
                3 => changed.z.levels[0].pitch += 1,
                4 => changed.width = key.width + 1,
                _ => changed.htile_bytes = 4,
            }
            assert!(!key.can_reattach_to(&changed), "field={field}");
        }
        let fresh = DepthFreshness::producer(&key, &producer, &pages)
            .unwrap()
            .unwrap();
        assert_eq!(fresh.restore_refusal(&key, &pages).unwrap(), None);
        let mut crop = key.clone();
        crop.width -= 1;
        let crop_fresh = fresh.for_view(&key, &crop);
        assert_eq!(crop_fresh.restore_refusal(&crop, &pages).unwrap(), None);
        assert_eq!(crop_fresh.generations, fresh.generations);
        let projected = fresh.for_view(&key, &view);
        assert_eq!(projected.restore_refusal(&view, &pages).unwrap(), None);
        assert_eq!(
            projected.generations.len(),
            view.planes.iter().map(Vec::len).sum::<usize>()
        );
        // Even a write to the dropped S8 plane invalidates the producer proof.
        maps.write(&mut pages, 1, 0xc000, &[0]).unwrap();
        assert_eq!(
            fresh.restore_refusal(&key, &pages).unwrap(),
            Some("generation_changed")
        );
    }
}
