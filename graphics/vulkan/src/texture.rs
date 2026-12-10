// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Immutable sampled-image versions. Prepared draws retain images, samplers,
//! descriptor pools and upload buffers through the confirmed submission fence.
use super::*;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// Bound each admitted image and snapshot; shared with runtime admission.
pub const MAX_NATIVE_TEXTURE_BYTES: usize = 64 * 1024 * 1024;
/// New image bytes (image plus staging) one submit may create before the idle
/// trim runs inside the submit (S35 ln27, docs/research/s35-ln27-oom.md).
/// The submit-end trim alone let a long submit keep every superseded version.
pub(super) const WITHIN_SUBMIT_TRIM_BYTES: usize = 4 * MAX_NATIVE_TEXTURE_BYTES;

#[derive(Clone, Debug)]
/// An immutable image version. IDs must be unique across versions and devices;
/// neither its metadata nor pixels may change while an ID is reused.
pub struct TextureData {
    pub id: u64,
    /// Stable logical surface identity, shared by immutable content versions.
    pub allocation: u64,
    /// All converted components are zero or have magnitude in [2^-30, 2^30].
    pub bounded: bool,
    pub width: u32,
    pub height: u32,
    pub format: i32,
    /// Mip levels in `pixels`. Only host-decoded formats ([`host_texture_format`])
    /// carry more than one: tightly packed rows of texel blocks, level after level.
    pub levels: u32,
    pub pixels: Arc<[u8]>,
    pub tiled: Option<TiledData>,
    /// View type, layers and volume depth. Every non-plain shape is packed
    /// ([`packed_layout`]): level after level, layer (or volume slice) after
    /// layer, tightly packed rows.
    pub shape: TextureShape,
}
/// Vulkan view type of a sampled image (S35 port batch 5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureView {
    #[default]
    D2,
    D2Array,
    Cube,
    CubeArray,
    D3,
}
/// Layers and depth of a sampled image's view; [`TextureShape::PLAIN`] is the
/// single-layer 2D image every pre-batch-5 texture uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureShape {
    pub view: TextureView,
    /// Array layers or cube faces (six per cube); one otherwise.
    pub layers: u32,
    /// Level-0 volume depth; one otherwise.
    pub depth: u32,
}
impl TextureShape {
    pub const PLAIN: Self = Self {
        view: TextureView::D2,
        layers: 1,
        depth: 1,
    };
    /// Volume slices of `level`; one for every other view.
    pub fn level_depth(&self, level: u32) -> u32 {
        if self.view == TextureView::D3 {
            (self.depth >> level).max(1)
        } else {
            1
        }
    }
    fn valid(&self, width: u32, height: u32) -> bool {
        match self.view {
            TextureView::D2 => self.layers == 1 && self.depth == 1,
            TextureView::D2Array => self.layers >= 1 && self.depth == 1,
            TextureView::Cube => self.layers == 6 && self.depth == 1 && width == height,
            TextureView::CubeArray => {
                self.layers >= 6 && self.layers.is_multiple_of(6) && self.depth == 1 && width == height
            }
            TextureView::D3 => self.layers == 1 && self.depth >= 1,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureSampler {
    /// Zero disables anisotropy; otherwise the exact GFX7 1/2/4/8/16 ratio.
    pub max_anisotropy: u32,
    /// Minification filter; false selects nearest.
    pub linear: bool,
    /// GCN comparison function (0..7), only with depth storage (D32_SFLOAT, or
    /// D16_UNORM for 16-bit depth cubes, ADR-019 amendment 2026-12-10).
    pub compare: Option<u32>,
    /// Magnification filter, independent of minification.
    pub mag_linear: bool,
    /// U, V and W address modes (W: CLAMP_Z, used by volumes only).
    pub address: [u32; 3],
    pub border: u32,
    pub integer: bool,
    /// Highest selectable level (Vulkan maxLod). Zero keeps level zero only.
    pub max_level: u32,
    /// Hardware level blending (anisotropic host routes); otherwise NEAREST.
    pub mip_linear: bool,
}
#[derive(Clone, Debug)]
pub struct TextureBinding {
    pub data: Arc<TextureData>,
    pub sampler: TextureSampler,
}
impl TextureBinding {
    fn validate(&self) -> Result<(), String> {
        let d = &self.data;
        if self
            .sampler
            .compare
            .is_some_and(|f| f > 7 || !depth_format(d.format))
            || (depth_format(d.format) && self.sampler.compare.is_none())
        {
            return Err("native depth comparison sampler/format mismatch".into());
        }
        if !d.shape.valid(d.width, d.height) {
            return Err("texture shape".into());
        }
        if let Some(block) = packed_layout(d.format, d.shape, d.levels) {
            if d.tiled.is_some()
                || d.width == 0
                || d.height == 0
                || d.levels == 0
                || d.levels > 16
                || packed_bytes(block, d.width, d.height, d.shape, d.levels)
                    != Some(d.pixels.len())
            {
                return Err("host-decoded texture extent mismatch".into());
            }
            let integer = native_layout(d.format).is_some_and(|(_, integer)| integer);
            if self.sampler.integer != integer
                || (integer
                    && (self.sampler.linear
                        || self.sampler.mag_linear
                        || self.sampler.max_anisotropy != 0))
                || self.sampler.max_level >= d.levels
                || !matches!(self.sampler.max_anisotropy, 0 | 1 | 2 | 4 | 8 | 16)
                || self.sampler.border > 2
                || self
                    .sampler
                    .address
                    .iter()
                    .any(|m| !matches!(m, 0 | 1 | 2 | 6))
            {
                return Err("unsupported host-decoded texture sampler".into());
            }
            return Ok(());
        }
        if d.levels != 1 || self.sampler.max_level != 0 || self.sampler.mip_linear {
            return Err("multilevel native texture of an expanded format".into());
        }
        let Some((element, integer)) = native_layout(d.format) else {
            return Err("unsupported native texture format".into());
        };
        if let Some(t) = &d.tiled {
            if t.imported
                .is_some_and(|r| !r.is_word_aligned() || !r.len().is_multiple_of(4))
            {
                return Err("native import alignment".into());
            }
            t.plan
                .key(if t.plan.conversion.is_some() { 2 } else { 0 })?;
        }
        let size = (d.width as usize)
            .checked_mul(d.height as usize)
            .and_then(|n| n.checked_mul(element as usize));
        if d.width == 0
            || d.height == 0
            || size
                != Some(
                    d.tiled
                        .as_ref()
                        .map_or(d.pixels.len(), |t| t.plan.output_bytes()),
                )
        {
            return Err("native texture pixel extent mismatch".into());
        }
        if let Some(t) = &d.tiled {
            t.plan
                .key(if t.plan.conversion.is_some() { 2 } else { 0 })?;
            if t.retained.map_or_else(
                || t.imported.map_or(t.bytes.len(), |r| r.len()),
                |_| t.plan.tiled_bytes(),
            ) != t.plan.tiled_bytes()
                || t.plan.width != d.width
                || t.plan.height != d.height
                || t.plan.slices != 1
                || !Arc::ptr_eq(&t.bytes, &d.pixels)
            {
                return Err("native tiled source extent".into());
            }
            if (t.plan.conversion.is_none() && !t.lookup.is_empty())
                || t.plan
                    .conversion
                    .is_some_and(|c| c.lookup && t.lookup.len() != 1usize << c.bits)
            {
                return Err("native tiled conversion lookup".into());
            }
        }
        if integer != self.sampler.integer
            || (integer
                && (self.sampler.linear
                    || self.sampler.mag_linear
                    || self.sampler.max_anisotropy != 0))
            || !matches!(self.sampler.max_anisotropy, 0 | 1 | 2 | 4 | 8 | 16)
            || self.sampler.border > 2
            || self
                .sampler
                .address
                .iter()
                .any(|m| !matches!(m, 0 | 1 | 2 | 6))
        {
            return Err("unsupported native texture sampler".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct TextureStats {
    pub images_created: u64,
    /// Prepared bindings sampling a native producer without RAM detile/expansion.
    pub native_samples: u64,
    pub images_updated: u64,
    pub image_evictions: u64,
    pub image_hits: u64,
    pub image_misses: u64,
    /// ID misses with a compatible allocation still in the cache.
    pub image_version_misses: u64,
    /// ID misses whose compatible versions are held by prepared draws.
    pub image_reuse_blocked_referenced: u64,
    pub image_reuse_blocked_unready: u64,
    pub image_evicted_bytes: u64,
    /// Texel gauges at the last cache trim, rather than cumulative counters.
    pub image_cached_bytes: u64,
    pub image_referenced_bytes: u64,
    /// Budget and working set include all requested retained image storage.
    pub image_idle_budget_bytes: u64,
    pub image_working_set_bytes: u64,
    /// Requested storage retained by images, transfer buffers and snapshots;
    /// excludes driver allocation padding and opaque driver metadata.
    pub image_retained_bytes: u64,
    pub image_idle_retained_bytes: u64,
    pub image_evicted_retained_bytes: u64,
    /// Completed, exclusively cached conversion work returned to the buffer pool.
    pub image_released_conversion_bytes: u64,
    pub image_full_overwrites: u64,
    pub image_trims: u64,
    /// Trims run inside a submit by `WITHIN_SUBMIT_TRIM_BYTES` of new images,
    /// and the evictions among `image_evictions` that they made.
    pub image_within_submit_trims: u64,
    pub image_within_submit_evictions: u64,
    pub descriptor_sets: u64,
    pub descriptor_updates: u64,
    pub uploaded_bytes: u64,
}

pub fn texture_format(bits: u32, components: u32, number: u32) -> Option<i32> {
    use vk::Format as F;
    let f = match (bits, number) {
        (8, 0) => [F::R8_UNORM, F::R8G8_UNORM, F::R8G8B8A8_UNORM],
        (8, 1) => [F::R8_SNORM, F::R8G8_SNORM, F::R8G8B8A8_SNORM],
        (8, 4) => [F::R8_UINT, F::R8G8_UINT, F::R8G8B8A8_UINT],
        (8, 5) => [F::R8_SINT, F::R8G8_SINT, F::R8G8B8A8_SINT],
        (16, 0) => [F::R16_UNORM, F::R16G16_UNORM, F::R16G16B16A16_UNORM],
        (16, 1) => [F::R16_SNORM, F::R16G16_SNORM, F::R16G16B16A16_SNORM],
        (16, 4) => [F::R16_UINT, F::R16G16_UINT, F::R16G16B16A16_UINT],
        (16, 5) => [F::R16_SINT, F::R16G16_SINT, F::R16G16B16A16_SINT],
        (16, 7) => [F::R16_SFLOAT, F::R16G16_SFLOAT, F::R16G16B16A16_SFLOAT],
        (32, 4) => [F::R32_UINT, F::R32G32_UINT, F::R32G32B32A32_UINT],
        (32, 5) => [F::R32_SINT, F::R32G32_SINT, F::R32G32B32A32_SINT],
        (32, 7) => [F::R32_SFLOAT, F::R32G32_SFLOAT, F::R32G32B32A32_SFLOAT],
        _ => return None,
    };
    Some(
        f[match components {
            1 => 0,
            2 => 1,
            4 => 2,
            _ => return None,
        }]
        .as_raw(),
    )
}
/// Native Vulkan format of a host-decoded T# format: `(IMG_DATA_FORMAT,
/// IMG_NUM_FORMAT)` pairs of Mesa's ac_formats.c translation read backwards
/// (see gcn-spirv image/host.rs). GCN BC1 always decodes punch-through alpha,
/// hence the RGBA block format. RGBA8 sRGB uses the native sRGB view;
/// 10_11_11 FLOAT uses B10G11R11. 2_10_10_10 keeps X in bits 9:0, which is
/// A2B10G10R10's R (Vulkan "Packed Formats": first-named component is the MSB).
pub fn host_texture_format(data_format: u32, num_format: u32) -> Option<i32> {
    use vk::Format as F;
    Some(
        match (data_format, num_format) {
            (35, 0) => F::BC1_RGBA_UNORM_BLOCK,
            (35, 9) => F::BC1_RGBA_SRGB_BLOCK,
            (36, 0) => F::BC2_UNORM_BLOCK,
            (36, 9) => F::BC2_SRGB_BLOCK,
            (37, 0) => F::BC3_UNORM_BLOCK,
            (37, 9) => F::BC3_SRGB_BLOCK,
            (38, 0) => F::BC4_UNORM_BLOCK,
            (38, 1) => F::BC4_SNORM_BLOCK,
            (39, 0) => F::BC5_UNORM_BLOCK,
            (39, 1) => F::BC5_SNORM_BLOCK,
            (40, 0) => F::BC6H_UFLOAT_BLOCK,
            (40, 1) => F::BC6H_SFLOAT_BLOCK,
            (41, 0) => F::BC7_UNORM_BLOCK,
            (41, 9) => F::BC7_SRGB_BLOCK,
            (9, 0) => F::A2B10G10R10_UNORM_PACK32,
            // GFX7 names packed components from most to least significant.
            (6, 7) => F::B10G11R11_UFLOAT_PACK32,
            (10, 9) => F::R8G8B8A8_SRGB,
            _ => return None,
        }
        .as_raw(),
    )
}
/// All host-decoded formats; the block formats need `textureCompressionBC`.
pub(super) fn host_formats() -> impl Iterator<Item = i32> {
    [(35, 0), (35, 9), (36, 0), (36, 9), (37, 0), (37, 9), (38, 0), (38, 1)]
        .into_iter()
        .chain([(39, 0), (39, 1), (40, 0), (40, 1), (41, 0), (41, 9), (9, 0)])
        .chain([(6, 7), (10, 9)])
        .filter_map(|(d, n)| host_texture_format(d, n))
}
/// Texel block edge and bytes per block of a host-decoded format.
pub fn host_layout(format: i32) -> Option<(u32, u32)> {
    use vk::Format as F;
    Some(match vk::Format::from_raw(format) {
        F::BC1_RGBA_UNORM_BLOCK
        | F::BC1_RGBA_SRGB_BLOCK
        | F::BC4_UNORM_BLOCK
        | F::BC4_SNORM_BLOCK => (4, 8),
        F::BC2_UNORM_BLOCK
        | F::BC2_SRGB_BLOCK
        | F::BC3_UNORM_BLOCK
        | F::BC3_SRGB_BLOCK
        | F::BC5_UNORM_BLOCK
        | F::BC5_SNORM_BLOCK
        | F::BC6H_UFLOAT_BLOCK
        | F::BC6H_SFLOAT_BLOCK
        | F::BC7_UNORM_BLOCK
        | F::BC7_SRGB_BLOCK => (4, 16),
        F::A2B10G10R10_UNORM_PACK32 | F::B10G11R11_UFLOAT_PACK32 | F::R8G8B8A8_SRGB => (1, 4),
        _ => return None,
    })
}
/// Bytes per element and integer-ness of an unpacked native format.
fn native_layout(format: i32) -> Option<(u32, bool)> {
    if format == vk::Format::D32_SFLOAT.as_raw() {
        return Some((4, false));
    }
    if format == vk::Format::D16_UNORM.as_raw() {
        return Some((2, false));
    }
    let mut layout = None;
    for bits in [8, 16, 32] {
        for components in [1, 2, 4] {
            for number in [0, 1, 4, 5, 7] {
                if texture_format(bits, components, number) == Some(format) {
                    layout = Some((bits / 8 * components, matches!(number, 4 | 5)));
                }
            }
        }
    }
    layout
}
/// Texel block edge and bytes per block, independent of the upload route.
/// A plain single-level native view has this layout even when it uses row uploads.
pub fn texture_layout(format: i32) -> Option<(u32, u32)> {
    host_layout(format).or_else(|| native_layout(format).map(|(element, _)| (1, element)))
}
/// Block layout of a texture uploaded packed, level after level: host-decoded
/// formats, and native formats with several levels or a non-plain shape (S35
/// batch 5). None keeps the single-level row upload of the other native images.
pub fn packed_layout(format: i32, shape: TextureShape, levels: u32) -> Option<(u32, u32)> {
    if format == vk::Format::D32_SFLOAT.as_raw() {
        return Some((1, 4));
    }
    if format == vk::Format::D16_UNORM.as_raw() {
        return Some((1, 2));
    }
    host_layout(format).or_else(|| {
        (shape != TextureShape::PLAIN || levels > 1)
            .then(|| texture_layout(format))
            .flatten()
    })
}
/// Packed bytes of `level` over every layer and volume slice of `shape`.
pub fn packed_level_bytes(
    block: (u32, u32),
    width: u32,
    height: u32,
    shape: TextureShape,
    level: u32,
) -> usize {
    host_level_bytes(block, width, height, level)
        * shape.layers as usize
        * shape.level_depth(level) as usize
}
fn packed_bytes(
    block: (u32, u32),
    width: u32,
    height: u32,
    shape: TextureShape,
    levels: u32,
) -> Option<usize> {
    (0..levels).try_fold(0usize, |n, l| {
        n.checked_add(packed_level_bytes(block, width, height, shape, l))
    })
}
/// Packed bytes of `level` (blocks per row x block rows x block bytes).
pub fn host_level_bytes((block, bytes): (u32, u32), width: u32, height: u32, level: u32) -> usize {
    let w = (width >> level).max(1).div_ceil(block) as usize;
    let h = (height >> level).max(1).div_ceil(block) as usize;
    w * h * bytes as usize
}
/// One copy per level covering every layer and volume slice; Vulkan rounds
/// each level's extent up to whole blocks. Layers and slices are tightly packed
/// (bufferRowLength and bufferImageHeight zero).
fn packed_regions(data: &TextureData) -> Vec<vk::BufferImageCopy> {
    let block = packed_layout(data.format, data.shape, data.levels).expect("packed texture");
    let mut offset = 0;
    (0..data.levels)
        .map(|level| {
            let mut r = copy_region((data.width >> level).max(1), (data.height >> level).max(1))[0];
            r.buffer_offset = offset as u64;
            r.image_subresource.aspect_mask = texture_aspect(data.format);
            r.image_subresource.mip_level = level;
            r.image_subresource.layer_count = data.shape.layers;
            r.image_extent.depth = data.shape.level_depth(level);
            offset += packed_level_bytes(block, data.width, data.height, data.shape, level);
            r
        })
        .collect()
}
pub(super) fn formats() -> Vec<i32> {
    let mut v = Vec::new();
    for b in [8, 16, 32] {
        for c in [1, 2, 4] {
            for n in [0, 1, 4, 5, 7] {
                if let Some(f) = texture_format(b, c, n) {
                    v.push(f);
                }
            }
        }
    }
    v.extend(host_formats());
    v.push(vk::Format::D32_SFLOAT.as_raw());
    v.push(vk::Format::D16_UNORM.as_raw());
    v
}

/// Depth storage sampled with a comparison sampler (`TextureSampler::compare`).
fn depth_format(format: i32) -> bool {
    format == vk::Format::D32_SFLOAT.as_raw() || format == vk::Format::D16_UNORM.as_raw()
}
/// Idle texture ceiling for the creation-time device budget: the same
/// budget as recording admission, without its portable floor overriding a
/// known small heap. When no heap budget is available, retain recording
/// admission's bounded fallback. The live budget scale applies on top.
pub(super) fn texture_idle_base(heap_bytes: u64) -> usize {
    let allocation_budget = crate::batch::recording_limit(heap_bytes);
    if heap_bytes == 0 {
        allocation_budget
    } else {
        (heap_bytes / 4).min(allocation_budget as u64) as usize
    }
}
#[derive(Default)]
pub(super) struct Textures {
    images: HashMap<u64, Arc<Image>>,
    used: HashMap<u64, u64>,
    clock: u64,
    budget: ImageBudget,
    samplers: HashMap<TextureSampler, Arc<Sampler>>,
    descriptors: preparation::Cache<DescriptorKey, Arc<DescriptorAllocation>, 128>,
    /// Image and staging bytes created since the last trim of either kind.
    created_since_trim: usize,
    pub stats: TextureStats,
}
// Count each logical surface once per submit, even for untracked content
// versions. Retain the high-water mark so alternating contexts cannot shrink
// the budget just before a larger working set returns.
#[derive(Default)]
struct ImageBudget {
    working_set: HashMap<u64, usize>,
    bytes: usize,
    peak_bytes: usize,
}
impl ImageBudget {
    fn begin_submit(&mut self) {
        self.peak_bytes = self.peak_bytes.max(self.bytes);
        self.working_set.clear();
        self.bytes = 0;
    }
    fn touch(&mut self, allocation: u64, bytes: usize) {
        let old = self.working_set.insert(allocation, bytes).unwrap_or(0);
        self.bytes = self.bytes - old + bytes;
        // A recharge can shrink an allocation within one submit; keep the peak.
        self.peak_bytes = self.peak_bytes.max(self.bytes);
    }
    fn working_set_bytes(&self) -> usize {
        self.bytes.max(self.peak_bytes)
    }
    fn idle_bytes(&self, limit: usize) -> usize {
        // One maximum-sized image of headroom and a two-image warm cache.
        // The device/allocation bound takes precedence even over that floor.
        // Charge all retained storage; pinned draws have a separate lifetime.
        self.working_set_bytes()
            .saturating_add(MAX_NATIVE_TEXTURE_BYTES)
            .max(2 * MAX_NATIVE_TEXTURE_BYTES)
            .min(limit)
    }
}
impl Textures {
    /// Some image still holds a recorded but unobserved GPU conversion; its
    /// next upload replays that dispatch, which may name an import window.
    /// Submit-end trimming evicts abandoned versions after their last draw or
    /// recovery owner drops, even when they fit within the retained budget.
    pub(super) fn pending_gpu_conversions(&self) -> bool {
        self.images
            .values()
            .any(|i| i.gpu.is_some() && !i.ready.load(Ordering::Acquire))
    }
    pub(super) fn working_set_bytes(&self) -> usize {
        self.budget.working_set_bytes()
    }
    /// Idle bytes the trim keeps under `limit` (the working set plus one
    /// maximum-size image), bounded by what the last trim left idle.
    pub(super) fn kept_idle_bytes(&self, limit: usize) -> usize {
        self.budget
            .idle_bytes(limit)
            .min(self.stats.image_idle_retained_bytes as usize)
    }
    pub(super) fn begin_submit(&mut self) {
        self.budget.begin_submit();
    }
    /// Runs once per submit end on the draw engine's thread. ASSUMED: draws that
    /// hold image references complete or cancel on that same serialized path, so
    /// no reference drops between the idle sum and candidate selection below.
    pub(super) fn evict_idle(&mut self, limit: usize) {
        self.stats.image_trims += 1;
        self.created_since_trim = 0;
        for image in self.images.values_mut() {
            // Completion alone is insufficient: a queued draw or recovery
            // prefix may still own this immutable version. Only the cache's
            // exclusive, fence-confirmed owner can retire conversion resources.
            if let Some(image) = Arc::get_mut(image) {
                if image.ready.load(Ordering::Acquire) {
                    let before = image.retained_bytes();
                    image.gpu.take();
                    self.stats.image_released_conversion_bytes +=
                        (before - image.retained_bytes()) as u64;
                }
            }
        }
        let total = self.images.values().map(|i| i.bytes).sum::<usize>();
        let retained = self
            .images
            .values()
            .map(|i| i.retained_bytes())
            .sum::<usize>();
        let referenced = self
            .images
            .values()
            .filter(|i| Arc::strong_count(i) > 1)
            .map(|i| i.bytes)
            .sum::<usize>();
        let mut idle_bytes = self
            .images
            .values()
            .filter(|i| Arc::strong_count(i) == 1)
            .map(|i| i.retained_bytes())
            .sum::<usize>();
        let budget = self.budget.idle_bytes(limit);
        let mut evicted = 0;
        let mut evicted_retained = 0;
        loop {
            let idle = self
                .images
                .iter()
                .filter(|(_, i)| {
                    // A cancelled or failed prepare can leave an unconverted
                    // image below the warm budget indefinitely. Once only the
                    // cache owns it, no recording/fence/recovery can replay its
                    // import BDA. Evict the whole invalid version, so a later
                    // lookup must rebuild its conversion from validated input.
                    Arc::strong_count(i) == 1
                        && (idle_bytes > budget
                            || i.gpu.is_some() && !i.ready.load(Ordering::Acquire))
                })
                .min_by_key(|(id, _)| self.used.get(id).copied().unwrap_or(0))
                .map(|(&id, _)| id);
            let Some(id) = idle else { break };
            let image = self.images.remove(&id).unwrap();
            let storage = image.retained_bytes();
            idle_bytes -= storage;
            evicted += image.bytes;
            evicted_retained += storage;
            self.used.remove(&id);
            self.stats.image_evictions += 1;
        }
        self.stats.image_evicted_bytes += evicted as u64;
        self.stats.image_evicted_retained_bytes += evicted_retained as u64;
        self.stats.image_retained_bytes = (retained - evicted_retained) as u64;
        self.stats.image_idle_retained_bytes = idle_bytes as u64;
        self.stats.image_cached_bytes = (total - evicted) as u64;
        self.stats.image_referenced_bytes = referenced as u64;
        self.stats.image_idle_budget_bytes = budget as u64;
        self.stats.image_working_set_bytes = self.budget.working_set_bytes() as u64;
    }
    /// Charge `bytes` of a new image; true once the bytes created since the
    /// last trim reach `WITHIN_SUBMIT_TRIM_BYTES`. One add per created image.
    fn charge_created(&mut self, bytes: usize) -> bool {
        self.created_since_trim = self.created_since_trim.saturating_add(bytes);
        self.created_since_trim >= WITHIN_SUBMIT_TRIM_BYTES
    }
    /// The submit-end idle trim, run inside a submit when new images reach
    /// `WITHIN_SUBMIT_TRIM_BYTES` (S35 ln27). A submit whose draws keep
    /// creating new versions (a thrashing snapshot cache upstream, or many new
    /// textures) otherwise holds every superseded version until it ends; the
    /// memory plan reserves one recording interval, not those. Same budget
    /// and LRU order as `evict_idle`, but only versions the cache owns alone
    /// and whose upload completed (`ready`) are destroyed: no queued, sealed,
    /// recovery or in-flight owner remains (Arc) and no recorded upload is
    /// pending. Conversion resources and the gauges stay with `evict_idle`.
    pub(super) fn evict_idle_within_submit(&mut self, limit: usize) -> WithinSubmitTrim {
        self.stats.image_within_submit_trims += 1;
        let created = std::mem::take(&mut self.created_since_trim);
        let budget = self.budget.idle_bytes(limit);
        let (mut cached, mut referenced, mut idle) = (0usize, 0usize, 0usize);
        let mut candidates = Vec::new();
        for (&id, image) in &self.images {
            cached += image.bytes;
            if Arc::strong_count(image) > 1 {
                referenced += image.bytes;
                continue;
            }
            idle += image.retained_bytes();
            if image.ready.load(Ordering::Acquire) {
                candidates.push((self.used.get(&id).copied().unwrap_or(0), id));
            }
        }
        candidates.sort_unstable();
        let mut trim = WithinSubmitTrim {
            created,
            images: self.images.len(),
            cached,
            referenced,
            idle,
            budget,
            ..Default::default()
        };
        for (_, id) in candidates {
            if trim.idle <= budget {
                break;
            }
            let image = self.images.remove(&id).unwrap();
            let storage = image.retained_bytes();
            trim.idle -= storage;
            trim.evicted += 1;
            trim.evicted_retained += storage;
            self.used.remove(&id);
            self.stats.image_evictions += 1;
            self.stats.image_within_submit_evictions += 1;
            self.stats.image_evicted_bytes += image.bytes as u64;
            self.stats.image_evicted_retained_bytes += storage as u64;
        }
        trim
    }
}
/// One within-submit trim, for its bounded log line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct WithinSubmitTrim {
    /// Image and staging bytes created since the previous trim.
    pub created: usize,
    /// The cache before eviction: versions, their image bytes, and the image
    /// bytes prepared draws still hold.
    pub images: usize,
    pub cached: usize,
    pub referenced: usize,
    /// Idle retained bytes after eviction, and the idle budget.
    pub idle: usize,
    pub budget: usize,
    pub evicted: usize,
    pub evicted_retained: usize,
}
struct Image {
    descriptor_identity: Arc<()>,
    objects: Objects,
    staging: CachedBuffer,
    // Source kind survives retirement of the one-shot conversion resources.
    tiled: bool,
    gpu: Option<GpuImage>,
    native: Option<NativeImage>,
    uploaded_raw: usize,
    width: u32,
    height: u32,
    format: i32,
    levels: u32,
    shape: TextureShape,
    allocation: u64,
    pixels: Arc<[u8]>,
    regions: Vec<vk::BufferImageCopy>,
    initialized: bool,
    ready: AtomicBool,
    id: u64,
    bytes: usize,
}
struct NativeImage {
    result: SurfaceResult,
    source: vk::Image,
    swap_rb: bool,
}
struct GpuImage {
    retained: Option<SurfaceResult>,
    device: ash::Device,
    linear: CachedBuffer,
    lookup: CachedBuffer,
    dispatch: super::tiling::SurfaceDispatch,
}
impl Drop for GpuImage {
    fn drop(&mut self) {
        unsafe {
            std::mem::take(&mut self.linear).release(&self.device);
            std::mem::take(&mut self.lookup).release(&self.device);
        }
    }
}
impl Image {
    fn retained_bytes(&self) -> usize {
        let capacity = |b: &CachedBuffer| {
            b.allocation
                .as_ref()
                .map_or(b.size, |a| b.size.max(a.bytes as usize))
        };
        self.objects.memory_bytes.max(self.bytes)
            + capacity(&self.staging)
            + self.pixels.len()
            + self
                .gpu
                .as_ref()
                .map_or(0, |g| capacity(&g.linear) + capacity(&g.lookup))
    }
    fn uploaded_bytes(&self) -> usize {
        if self.gpu.is_some() {
            return self.uploaded_raw;
        }
        if packed_layout(self.format, self.shape, self.levels).is_some() {
            return if self.regions.is_empty() { 0 } else { self.bytes };
        }
        let row = self.bytes / self.height as usize;
        self.regions
            .iter()
            .map(|r| r.image_extent.height as usize * row)
            .sum()
    }
}
fn texture_aspect(format: i32) -> vk::ImageAspectFlags {
    if depth_format(format) {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    }
}

fn upload_barrier(
    image: vk::Image,
    initialized: bool,
    full_overwrite: bool,
    levels: u32,
) -> (vk::PipelineStageFlags, vk::ImageMemoryBarrier<'static>) {
    // READ: tiled transfers replace every texel, and reuse requires confirmed
    // completion plus sole Arc ownership. Discarding these old contents needs
    // no dependency on shader reads from the completed submission. Partial CPU
    // uploads must preserve the other rows and keep their previous layout.
    let (stage, layout, access) = if initialized && !full_overwrite {
        (
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::ImageLayout::GENERAL,
            vk::AccessFlags::SHADER_READ,
        )
    } else {
        (
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::ImageLayout::UNDEFINED,
            vk::AccessFlags::empty(),
        )
    };
    (
        stage,
        vk::ImageMemoryBarrier::default()
            .image(image)
            .subresource_range(
                vk::ImageSubresourceRange::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .level_count(levels)
                    .layer_count(vk::REMAINING_ARRAY_LAYERS),
            )
            .old_layout(layout)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_access_mask(access)
            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED),
    )
}
fn changed_rows(data: &TextureData, previous: Option<&[u8]>) -> Vec<vk::BufferImageCopy> {
    let row = data.pixels.len() / data.height as usize;
    let mut regions: Vec<vk::BufferImageCopy> = Vec::new();
    for y in 0..data.height as usize {
        if previous
            .is_some_and(|p| p[y * row..(y + 1) * row] == data.pixels[y * row..(y + 1) * row])
        {
            continue;
        }
        if let Some(last) = regions
            .last_mut()
            .filter(|r| r.image_offset.y + r.image_extent.height as i32 == y as i32)
        {
            last.image_extent.height += 1;
        } else {
            let mut r = copy_region(data.width, 1)[0];
            r.buffer_offset = (y * row) as u64;
            r.image_offset.y = y as i32;
            regions.push(r);
        }
    }
    regions
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            std::mem::take(&mut self.staging).release(&self.objects.device);
        }
    }
}
struct Sampler {
    device: ash::Device,
    handle: vk::Sampler,
}
impl Drop for Sampler {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_sampler(self.handle, None);
        }
    }
}
// The key names Vulkan image-view allocations, not content versions. Keeping
// small identity tokens alive prevents pointer ABA without pinning images or
// defeating exclusive, fence-confirmed image reuse for untracked imports.
#[derive(PartialEq)]
struct DescriptorKey {
    layouts: [vk::DescriptorSetLayout; 2],
    counts: [usize; 2],
    images: Vec<usize>,
    samplers: Vec<TextureSampler>,
}
struct DescriptorAllocation {
    device: ash::Device,
    pool: vk::DescriptorPool,
    capacity: u32,
    profile: Arc<PreparationProfile>,
    cache: std::sync::Weak<Mutex<reuse::Pool<u32, vk::DescriptorPool>>>,
    sets: [vk::DescriptorSet; 2],
    _identities: Vec<Arc<()>>,
    _samplers: Vec<Arc<Sampler>>,
}
// Prepared draws retain both images and immutable descriptor allocations through
// cancellation/recovery/completion. Cache eviction never resets a live set.
pub(super) struct Descriptors {
    allocation: Arc<DescriptorAllocation>,
    images: Vec<Arc<Image>>,
}
impl Drop for DescriptorAllocation {
    fn drop(&mut self) {
        unsafe {
            // Descriptors are owned by Prepared until completion and recovery,
            // or dropped before submission on preparation/cancellation failure.
            if let Some(cache) = self.cache.upgrade() {
                let mark = self.profile.mark();
                let reset = self
                    .device
                    .reset_descriptor_pool(self.pool, vk::DescriptorPoolResetFlags::empty());
                self.profile
                    .finish(mark, crate::PrepPhase::DescriptorReset, 0);
                if reset.is_ok() {
                    let removed = cache.lock().unwrap().put(self.capacity, self.pool, 0);
                    for pool in removed {
                        self.device.destroy_descriptor_pool(pool, None);
                    }
                    return;
                }
            }
            self.device.destroy_descriptor_pool(self.pool, None);
        }
    }
}
impl Descriptors {
    pub(super) fn references_buffer(&self, buffer: vk::Buffer) -> bool {
        self.images.iter().any(|i| {
            i.staging.buffer == buffer
                || i.gpu
                    .as_ref()
                    .is_some_and(|g| g.linear.buffer == buffer || g.lookup.buffer == buffer)
        })
    }
    pub(super) fn retained_sources(&self) -> impl Iterator<Item = SurfaceResult> + '_ {
        self.images.iter().filter_map(|image| {
            image
                .native
                .as_ref()
                .map(|n| n.result)
                .or_else(|| image.gpu.as_ref().and_then(|g| g.retained))
        })
    }
    // Referenced completed images remain live too. Upload traffic is zero for
    // imported/retained textures, but their image and conversion buffers are not.
    pub fn pending_bytes(&self, seen: &mut HashSet<usize>) -> usize {
        self.images
            .iter()
            .filter(|i| seen.insert(Arc::as_ptr(i) as usize))
            .map(|i| i.retained_bytes())
            .sum()
    }
    pub unsafe fn bind(&self, d: &ash::Device, cmd: vk::CommandBuffer, layout: vk::PipelineLayout) {
        unsafe { self.bind_at(d, cmd, layout, vk::PipelineBindPoint::GRAPHICS) }
    }
    pub unsafe fn bind_at(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        layout: vk::PipelineLayout,
        point: vk::PipelineBindPoint,
    ) {
        unsafe {
            d.cmd_bind_descriptor_sets(
                cmd,
                point,
                layout,
                0,
                &self.allocation.sets,
                &[],
            );
        }
    }
    pub unsafe fn uploads(&self, d: &ash::Device, cmd: vk::CommandBuffer, seen: &mut HashSet<u64>) {
        unsafe { self.uploads_timed(d, cmd, seen, None) }
    }
    pub unsafe fn uploads_timed(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        seen: &mut HashSet<u64>,
        mut timer: Option<&mut super::tiling::SurfaceTimer>,
    ) {
        for image in &self.images {
            if image.ready.load(Ordering::Acquire) || !seen.insert(image.id) {
                continue;
            }
            unsafe {
                if let Some(native) = &image.native {
                    batch::copy_native_image(
                        d,
                        cmd,
                        native.source,
                        image.objects.image,
                        vk::ImageAspectFlags::COLOR,
                        image.width,
                        image.height,
                        !image.initialized,
                    );
                    image_barrier(
                        d,
                        cmd,
                        image.objects.image,
                        vk::ImageLayout::GENERAL,
                        vk::AccessFlags::TRANSFER_WRITE,
                        vk::AccessFlags::SHADER_READ,
                    );
                    continue;
                }
                let host = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::SHADER_READ,
                    )];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::HOST,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &host,
                    &[],
                    &[],
                );
                let (stage, mut barrier) = upload_barrier(
                    image.objects.image,
                    image.initialized,
                    image.gpu.is_some()
                        || packed_layout(image.format, image.shape, image.levels).is_some(),
                    image.levels,
                );
                barrier.subresource_range.aspect_mask = texture_aspect(image.format);
                d.cmd_pipeline_barrier(
                    cmd,
                    stage,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier],
                );
                let source = if let Some(gpu) = &image.gpu {
                    gpu.dispatch.record_timed(d, cmd, timer.as_deref_mut());
                    gpu.linear.buffer
                } else {
                    image.staging.buffer
                };
                d.cmd_copy_buffer_to_image(
                    cmd,
                    source,
                    image.objects.image,
                    vk::ImageLayout::GENERAL,
                    &image.regions,
                );
                if image.levels > 1
                    || image.shape != TextureShape::PLAIN
                    || depth_format(image.format)
                {
                    levels_barrier(
                        d,
                        cmd,
                        image.objects.image,
                        image.levels,
                        texture_aspect(image.format),
                    );
                } else {
                    image_barrier(
                        d,
                        cmd,
                        image.objects.image,
                        vk::ImageLayout::GENERAL,
                        vk::AccessFlags::TRANSFER_WRITE,
                        vk::AccessFlags::SHADER_READ,
                    );
                }
            }
        }
    }
    pub fn completed(&self) {
        for i in &self.images {
            i.ready.store(true, Ordering::Release);
        }
    }
}
/// image_barrier's transfer-to-shader dependency, for all `levels` of a mip chain.
unsafe fn levels_barrier(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    image: vk::Image,
    levels: u32,
    aspect: vk::ImageAspectFlags,
) {
    let barrier = [vk::ImageMemoryBarrier::default()
        .image(image)
        .subresource_range(
            vk::ImageSubresourceRange::default()
                .aspect_mask(aspect)
                .level_count(levels)
                .layer_count(vk::REMAINING_ARRAY_LAYERS),
        )
        .old_layout(vk::ImageLayout::GENERAL)
        .new_layout(vk::ImageLayout::GENERAL)
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .dst_access_mask(vk::AccessFlags::SHADER_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)];
    unsafe {
        d.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &barrier,
        );
    }
}
impl Vk {
    /// Sampled image with `levels` mips and `shape`'s layers, depth and view
    /// type; single-level plain images keep image_objects.
    fn sampled_image_objects(
        &self,
        width: u32,
        height: u32,
        format: vk::Format,
        levels: u32,
        shape: TextureShape,
    ) -> Result<Objects, String> {
        if levels == 1 && shape == TextureShape::PLAIN {
            return self.image_objects(
                width,
                height,
                format,
                texture_aspect(format.as_raw()),
                vk::ImageUsageFlags::SAMPLED,
            );
        }
        let d = &self.device;
        let mut objects = Objects::new(self);
        // SAFETY: checked extents; Objects owns every partially created handle.
        unsafe {
            objects.image = d
                .create_image(
                    &vk::ImageCreateInfo::default()
                        .flags(if matches!(shape.view, TextureView::Cube | TextureView::CubeArray) {
                            vk::ImageCreateFlags::CUBE_COMPATIBLE
                        } else {
                            vk::ImageCreateFlags::empty()
                        })
                        .image_type(if shape.view == TextureView::D3 {
                            vk::ImageType::TYPE_3D
                        } else {
                            vk::ImageType::TYPE_2D
                        })
                        .format(format)
                        .extent(vk::Extent3D {
                            width,
                            height,
                            depth: shape.depth,
                        })
                        .mip_levels(levels)
                        .array_layers(shape.layers)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .tiling(vk::ImageTiling::OPTIMAL)
                        .usage(
                            vk::ImageUsageFlags::SAMPLED
                                | vk::ImageUsageFlags::TRANSFER_SRC
                                | vk::ImageUsageFlags::TRANSFER_DST,
                        )
                        .sharing_mode(vk::SharingMode::EXCLUSIVE),
                    None,
                )
                .map_err(err("texture image"))?;
            let req = d.get_image_memory_requirements(objects.image);
            let ty = (0..self.memory.memory_type_count)
                .find(|i| req.memory_type_bits & (1 << i) != 0)
                .ok_or("image memory type")?;
            objects.memory = d
                .allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(req.size)
                        .memory_type_index(ty),
                    None,
                )
                .map_err(err("image memory"))?;
            objects.memory_bytes = req.size as usize;
            d.bind_image_memory(objects.image, objects.memory, 0)
                .map_err(err("bind image"))?;
            objects.view = d
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(objects.image)
                        .view_type(match shape.view {
                            TextureView::D2 => vk::ImageViewType::TYPE_2D,
                            TextureView::D2Array => vk::ImageViewType::TYPE_2D_ARRAY,
                            TextureView::Cube => vk::ImageViewType::CUBE,
                            TextureView::CubeArray => vk::ImageViewType::CUBE_ARRAY,
                            TextureView::D3 => vk::ImageViewType::TYPE_3D,
                        })
                        .format(format)
                        .subresource_range(
                            vk::ImageSubresourceRange::default()
                                .aspect_mask(texture_aspect(format.as_raw()))
                                .level_count(levels)
                                .layer_count(shape.layers),
                        ),
                    None,
                )
                .map_err(err("texture view"))?;
        }
        Ok(objects)
    }
    #[cfg(test)]
    pub(super) fn texture_idle_limit(&self) -> usize {
        self.texture_idle_limit_for(0)
    }
    /// The live budget scale never cuts below the high-water working set:
    /// those images are needed again next submit, so evicting them only adds
    /// re-uploads without lowering peak memory. The device bound still wins.
    pub(super) fn texture_idle_limit_for(&self, working_set: usize) -> usize {
        let scale = self
            .memory_scale_ppm
            .load(std::sync::atomic::Ordering::Relaxed);
        self.texture_idle_limit_at(working_set, scale)
    }
    pub(super) fn texture_idle_limit_at(&self, working_set: usize, scale: u64) -> usize {
        let heap_bytes = *self.recording_heap_bytes.lock().unwrap();
        let base = texture_idle_base(heap_bytes);
        (crate::memory_budget::scaled(base as u64, scale) as usize).max(working_set.min(base))
    }
    /// Charge a new image's bytes on the miss path, before its allocation;
    /// once `WITHIN_SUBMIT_TRIM_BYTES` were created since the last trim, run
    /// the idle trim with the submit-end limit (S35 ln27). Never on a hit; a
    /// submit that creates less than the threshold never trims here.
    fn bound_texture_growth(&self, cache: &mut Textures, bytes: usize) {
        if !cache.charge_created(bytes) {
            return;
        }
        let limit = self.texture_idle_limit_for(cache.working_set_bytes());
        let t = cache.evict_idle_within_submit(limit);
        // Bounded: one line per WITHIN_SUBMIT_TRIM_BYTES of new images.
        crate::profile_eprintln!("opgpu: phase=texture_trim_within_submit created_bytes={} images={} cached_bytes={} referenced_bytes={} idle_bytes={} idle_budget_bytes={} evicted={} evicted_retained_bytes={} trims_total={}",
            t.created, t.images, t.cached, t.referenced, t.idle, t.budget, t.evicted,
            t.evicted_retained, cache.stats.image_within_submit_trims);
    }

    pub fn texture_stats(&self) -> TextureStats {
        self.textures.lock().unwrap().stats
    }
    /// Device limits and features for a non-plain shape (the format and 2D
    /// extent are [`Self::supports_texture`]'s).
    pub fn supports_shape(&self, shape: TextureShape, width: u32, height: u32) -> bool {
        let l = &self.limits;
        match shape.view {
            TextureView::D2 => true,
            TextureView::D2Array => shape.layers <= l.max_image_array_layers,
            TextureView::Cube => width <= l.max_image_dimension_cube,
            TextureView::CubeArray => {
                self.image_cube_array
                    && width <= l.max_image_dimension_cube
                    && shape.layers <= l.max_image_array_layers
            }
            TextureView::D3 => {
                width.max(height).max(shape.depth) <= l.max_image_dimension3_d
            }
        }
    }
    pub fn supports_texture(&self, format: i32, linear: bool, width: u32, height: u32) -> bool {
        width > 0
            && height > 0
            && width <= self.limits.max_image_dimension2_d
            && height <= self.limits.max_image_dimension2_d
            && self.sampled_formats.get(&format).is_some_and(|f| {
                f.contains(
                    vk::FormatFeatureFlags::SAMPLED_IMAGE
                        | vk::FormatFeatureFlags::TRANSFER_SRC
                        | vk::FormatFeatureFlags::TRANSFER_DST,
                ) && (!linear
                    || (self.limits.sub_texel_precision_bits >= 8
                        && f.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)))
            })
    }
    pub(super) fn texture_descriptors(
        &self,
        bindings: [&[TextureBinding]; 2],
        layouts: [vk::DescriptorSetLayout; 2],
    ) -> Result<Option<Descriptors>, String> {
        let prep = self.lane.preparation_profile.mark();
        let count = bindings.iter().map(|b| b.len()).sum::<usize>();
        if count == 0 {
            return Ok(None);
        }
        for binding in bindings.into_iter().flatten() {
            binding.validate()?;
            if !self.supports_anisotropy(binding.sampler.max_anisotropy) {
                return Err("native sampler anisotropy device capability mismatch".into());
            }
        }
        let mut cache = self.textures.lock().map_err(|_| "texture cache poisoned")?;
        let mut images = Vec::new();
        let mut samplers = Vec::new();
        for binding in bindings.into_iter().flatten() {
            cache.clock += 1;
            let used = cache.clock;
            cache.used.insert(binding.data.id, used);
            let data = &binding.data;
            let image = if let Some(image) = cache.images.get(&data.id).cloned() {
                self.lane
                    .preparation_profile
                    .count(crate::PrepCounter::TextureHits, 1);
                cache.stats.image_hits += 1;
                image
            } else if let Some(tiled) = data.tiled.as_ref().filter(|t| t.native) {
                let (result, offset) = tiled.retained.ok_or("native texture missing result")?;
                if offset != 0 {
                    return Err("native texture offset".into());
                }
                let (source, swap_rb) =
                    self.native_texture_source(result, &tiled.plan, data.format)?;
                if !self.supports_texture(data.format, false, data.width, data.height) {
                    return Err("native texture device capability mismatch".into());
                }
                let reusable = cache
                    .images
                    .iter()
                    .find(|(_, image)| {
                        image.allocation == data.allocation
                            && image.width == data.width
                            && image.height == data.height
                            && image.format == data.format
                            && image.native.as_ref().is_some_and(|n| n.swap_rb == swap_rb)
                            && Arc::strong_count(image) == 1
                            && image.ready.load(Ordering::Acquire)
                    })
                    .map(|(&id, _)| id);
                let image = if let Some(id) = reusable {
                    cache.used.remove(&id);
                    let mut image = cache.images.remove(&id).unwrap();
                    let unique = Arc::get_mut(&mut image).unwrap();
                    unique.id = data.id;
                    unique.native = Some(NativeImage {
                        result,
                        source,
                        swap_rb,
                    });
                    unique.initialized = true;
                    unique.ready.store(false, Ordering::Release);
                    cache.stats.images_updated += 1;
                    image
                } else {
                    self.bound_texture_growth(&mut cache, tiled.plan.output_bytes());
                    let mut objects = self.image_objects(
                        data.width,
                        data.height,
                        vk::Format::from_raw(data.format),
                        vk::ImageAspectFlags::COLOR,
                        vk::ImageUsageFlags::SAMPLED,
                    )?;
                    // Copy preserves the BGRA attachment's raw memory. NORMAL guest
                    // RGBA was swapped on LOAD/STORE, so undo that permutation here.
                    if swap_rb {
                        let view = unsafe {
                            self.device.create_image_view(
                                &vk::ImageViewCreateInfo::default()
                                    .image(objects.image)
                                    .view_type(vk::ImageViewType::TYPE_2D)
                                    .format(vk::Format::from_raw(data.format))
                                    .components(
                                        vk::ComponentMapping::default()
                                            .r(vk::ComponentSwizzle::B)
                                            .b(vk::ComponentSwizzle::R),
                                    )
                                    .subresource_range(
                                        vk::ImageSubresourceRange::default()
                                            .aspect_mask(vk::ImageAspectFlags::COLOR)
                                            .level_count(1)
                                            .layer_count(1),
                                    ),
                                None,
                            )
                        }
                        .map_err(err("native sampled view"))?;
                        unsafe {
                            self.device.destroy_image_view(objects.view, None);
                        }
                        objects.view = view;
                    }
                    let image = Arc::new(Image {
                        descriptor_identity: Arc::new(()),
                        objects,
                        staging: CachedBuffer::default(),
                        tiled: true,
                        gpu: None,
                        native: Some(NativeImage {
                            result,
                            source,
                            swap_rb,
                        }),
                        uploaded_raw: 0,
                        width: data.width,
                        height: data.height,
                        format: data.format,
                        levels: 1,
                        shape: TextureShape::PLAIN,
                        allocation: data.allocation,
                        pixels: Arc::from([]),
                        regions: Vec::new(),
                        initialized: false,
                        ready: AtomicBool::new(false),
                        id: data.id,
                        bytes: tiled.plan.output_bytes(),
                    });
                    cache.stats.images_created += 1;
                    image
                };
                cache.images.insert(data.id, image.clone());
                image
            } else {
                self.lane
                    .preparation_profile
                    .count(crate::PrepCounter::TextureMisses, 1);
                cache.stats.image_misses += 1;
                if !self.supports_texture(
                    data.format,
                    binding.sampler.linear || binding.sampler.mag_linear,
                    data.width,
                    data.height,
                ) || !self.supports_shape(data.shape, data.width, data.height)
                {
                    return Err("native texture device capability mismatch".into());
                }
                // A completed image can be updated only when the cache owns
                // its sole reference. Queued, cancelled-but-retained and prefix
                // recovery draws keep their immutable versions alive via Arc.
                let mut reusable = None;
                let mut compatible = false;
                let mut referenced = false;
                let mut unready = false;
                for (&id, image) in &cache.images {
                    if image.native.is_some()
                        || image.allocation != data.allocation
                        || image.width != data.width
                        || image.height != data.height
                        || image.format != data.format
                        || image.levels != data.levels
                        || image.shape != data.shape
                        || image.tiled != data.tiled.is_some()
                        || image.staging.size < data.pixels.len()
                    {
                        continue;
                    }
                    compatible = true;
                    if Arc::strong_count(image) > 1 {
                        referenced = true;
                    } else if !image.ready.load(Ordering::Acquire) {
                        unready = true;
                    } else {
                        reusable = Some(id);
                        break;
                    }
                }
                cache.stats.image_version_misses += u64::from(compatible);
                cache.stats.image_reuse_blocked_referenced +=
                    u64::from(reusable.is_none() && referenced);
                cache.stats.image_reuse_blocked_unready += u64::from(reusable.is_none() && unready);
                let mut image = if let Some(id) = reusable {
                    cache.stats.images_updated += 1;
                    cache.stats.image_full_overwrites += u64::from(data.tiled.is_some());
                    cache.used.remove(&id);
                    cache.images.remove(&id).unwrap()
                } else {
                    // The image and its staging buffer (retained_bytes).
                    let created = data
                        .tiled
                        .as_ref()
                        .map_or(data.pixels.len(), |t| t.plan.output_bytes());
                    self.bound_texture_growth(&mut cache, created + data.pixels.len());
                    let objects = self.sampled_image_objects(
                        data.width,
                        data.height,
                        vk::Format::from_raw(data.format),
                        data.levels,
                        data.shape,
                    )?;
                    let mut upload = Buffer::scratch_preparation_site(
                        self,
                        data.pixels.len().max(4).next_multiple_of(4),
                        vk::BufferUsageFlags::TRANSFER_SRC
                            | vk::BufferUsageFlags::STORAGE_BUFFER
                            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                        crate::PrepCounter::TextureBufferAllocs,
                    )?;
                    let staging = CachedBuffer {
                        buffer: std::mem::replace(&mut upload.buffer, vk::Buffer::null()),
                        memory: std::mem::replace(&mut upload.memory, vk::DeviceMemory::null()),
                        mapped: std::mem::take(&mut upload.mapped),
                        size: upload.size,
                        address: upload.address,
                        generation: 0,
                        allocation: upload.allocation.take(),
                    };
                    cache.stats.images_created += 1;
                    Arc::new(Image {
                        descriptor_identity: Arc::new(()),
                        objects,
                        staging,
                        tiled: data.tiled.is_some(),
                        gpu: None,
                        native: None,
                        uploaded_raw: 0,
                        width: data.width,
                        height: data.height,
                        format: data.format,
                        levels: data.levels,
                        shape: data.shape,
                        allocation: data.allocation,
                        pixels: Arc::from([]),
                        regions: Vec::new(),
                        initialized: false,
                        ready: AtomicBool::new(false),
                        id: data.id,
                        bytes: data
                            .tiled
                            .as_ref()
                            .map_or(data.pixels.len(), |t| t.plan.output_bytes()),
                    })
                };
                let unique = Arc::get_mut(&mut image).expect("cache owns idle image exclusively");
                if reusable.is_some() {
                    unique.initialized = true;
                }
                if let Some(tiled) = &data.tiled {
                    if unique.gpu.is_none() {
                        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
                            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
                        let mut linear = Buffer::scratch_preparation_site(
                            self,
                            tiled.plan.output_bytes().next_multiple_of(4),
                            usage | vk::BufferUsageFlags::TRANSFER_SRC,
                            crate::PrepCounter::TextureBufferAllocs,
                        )?;
                        let mut lookup = Buffer::scratch_preparation_site(
                            self,
                            (tiled.lookup.len() * 4).max(4),
                            usage | vk::BufferUsageFlags::TRANSFER_DST,
                            crate::PrepCounter::TextureBufferAllocs,
                        )?;
                        if !tiled.lookup.is_empty() {
                            lookup.write(
                                0,
                                &tiled
                                    .lookup
                                    .iter()
                                    .copied()
                                    .flat_map(u32::to_le_bytes)
                                    .collect::<Vec<_>>(),
                            )?;
                        }
                        let dispatch = self.surface_dispatch(
                            &tiled.plan,
                            if tiled.plan.conversion.is_some() {
                                2
                            } else {
                                0
                            },
                            tiled
                                .imported
                                .map_or(unique.staging.address, |r| r.address()),
                            linear.address(),
                            lookup.address(),
                        )?;
                        let take = |b: &mut Buffer<'_>| CachedBuffer {
                            buffer: std::mem::replace(&mut b.buffer, vk::Buffer::null()),
                            memory: std::mem::replace(&mut b.memory, vk::DeviceMemory::null()),
                            mapped: std::mem::take(&mut b.mapped),
                            size: b.size,
                            address: b.address,
                            generation: 0,
                            allocation: b.allocation.take(),
                        };
                        unique.gpu = Some(GpuImage {
                            retained: tiled.retained.map(|(s, _)| s),
                            device: self.device.clone(),
                            linear: take(&mut linear),
                            lookup: take(&mut lookup),
                            dispatch,
                        });
                    }
                    if let Some(import) = tiled.imported {
                        self.validate_import(&import)?;
                        self.imports.lock().unwrap().stats.texture_bytes += import.len() as u64;
                        let g = unique.gpu.as_mut().unwrap();
                        g.dispatch = self.surface_dispatch(
                            &tiled.plan,
                            if tiled.plan.conversion.is_some() {
                                2
                            } else {
                                0
                            },
                            import.address(),
                            g.linear.address,
                            g.lookup.address,
                        )?;
                    }
                    if let Some((result, offset)) = tiled.retained {
                        let size = self.surface_source_len(SurfaceSource::Retained(result))?;
                        if offset
                            .checked_add(tiled.plan.tiled_bytes())
                            .is_none_or(|end| end > size)
                        {
                            return Err("resident texture extent".into());
                        }
                        let source = self.surface_address_locked(result)? + offset as u64;
                        let g = unique.gpu.as_mut().unwrap();
                        g.retained = Some(result);
                        g.dispatch = self.surface_dispatch(
                            &tiled.plan,
                            if tiled.plan.conversion.is_some() {
                                2
                            } else {
                                0
                            },
                            source,
                            g.linear.address,
                            g.lookup.address,
                        )?;
                    }
                    unique.regions = copy_region(data.width, data.height).to_vec();
                    unique.uploaded_raw = 0;
                    if tiled.imported.is_none() && tiled.retained.is_none() {
                        debug_assert!(
                            !self
                                .lane
                                .batch
                                .lock()
                                .unwrap()
                                .submitted_references_buffer(unique.staging.buffer),
                            "CPU texture staging write with submitted users"
                        );
                        unsafe {
                            let ptr = unique.staging.mapped as *mut u8;
                            for (block, bytes) in data.pixels.chunks(256).enumerate() {
                                let at = block * 256;
                                if unique.initialized
                                    && unique.pixels.get(at..at + bytes.len()) == Some(bytes)
                                {
                                    continue;
                                }
                                std::ptr::copy_nonoverlapping(
                                    bytes.as_ptr(),
                                    ptr.cast::<u8>().add(at),
                                    bytes.len(),
                                );
                                unique.uploaded_raw += bytes.len();
                            }
                        }
                    }
                    unique.ready.store(false, Ordering::Release);
                } else if packed_layout(data.format, data.shape, data.levels).is_some() {
                    // Packed versions replace every level and layer; rows of
                    // several levels have no single row pitch for changed_rows.
                    unique.regions = packed_regions(data);
                    debug_assert!(
                        !self
                            .lane
                            .batch
                            .lock()
                            .unwrap()
                            .submitted_references_buffer(unique.staging.buffer),
                        "CPU texture staging write with submitted users"
                    );
                    // SAFETY: the staging buffer holds at least pixels.len() bytes
                    // (reuse checks staging.size) and has no submitted users.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            data.pixels.as_ptr(),
                            unique.staging.mapped as *mut u8,
                            data.pixels.len(),
                        );
                    }
                    unique.ready.store(false, Ordering::Release);
                } else {
                    unique.regions =
                        changed_rows(data, unique.initialized.then_some(unique.pixels.as_ref()));
                    unique
                        .ready
                        .store(unique.regions.is_empty(), Ordering::Release);
                    // Reused staging is also unreferenced. Preserve whole-row
                    // offsets so Vulkan can copy just the changed row intervals.
                    if !unique.regions.is_empty() {
                        debug_assert!(
                            !self
                                .lane
                                .batch
                                .lock()
                                .unwrap()
                                .submitted_references_buffer(unique.staging.buffer),
                            "CPU texture staging write with submitted users"
                        );
                        unsafe {
                            let ptr = unique.staging.mapped as *mut u8;
                            let row = data.pixels.len() / data.height as usize;
                            for region in &unique.regions {
                                let at = region.buffer_offset as usize;
                                let n = region.image_extent.height as usize * row;
                                std::ptr::copy_nonoverlapping(
                                    data.pixels.as_ptr().add(at),
                                    ptr.cast::<u8>().add(at),
                                    n,
                                );
                            }
                        }
                    }
                }
                unique.id = data.id;
                unique.pixels = data.pixels.clone();
                cache.stats.uploaded_bytes += unique.uploaded_bytes() as u64;
                cache.images.insert(data.id, image.clone());
                image
            };
            cache.stats.native_samples += u64::from(image.native.is_some());
            let sampler = if let Some(s) = cache.samplers.get(&binding.sampler) {
                s.clone()
            } else {
                let config = binding.sampler;
                let mode = |m| match m {
                    0 => vk::SamplerAddressMode::REPEAT,
                    1 => vk::SamplerAddressMode::MIRRORED_REPEAT,
                    2 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
                    6 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
                    _ => unreachable!("admitted address mode"),
                };
                let filter = |linear| {
                    if linear {
                        vk::Filter::LINEAR
                    } else {
                        vk::Filter::NEAREST
                    }
                };
                let border = match (config.integer, config.border) {
                    (false, 0) => vk::BorderColor::FLOAT_TRANSPARENT_BLACK,
                    (false, 1) => vk::BorderColor::FLOAT_OPAQUE_BLACK,
                    (false, 2) => vk::BorderColor::FLOAT_OPAQUE_WHITE,
                    (true, 0) => vk::BorderColor::INT_TRANSPARENT_BLACK,
                    (true, 1) => vk::BorderColor::INT_OPAQUE_BLACK,
                    (true, 2) => vk::BorderColor::INT_OPAQUE_WHITE,
                    _ => unreachable!("admitted border"),
                };
                let handle = unsafe {
                    self.device.create_sampler(
                        &vk::SamplerCreateInfo::default()
                            .compare_enable(config.compare.is_some())
                            .compare_op(vk::CompareOp::from_raw(config.compare.unwrap_or(0) as i32))
                            .anisotropy_enable(config.max_anisotropy != 0)
                            .max_anisotropy(config.max_anisotropy.max(1) as f32)
                            .min_filter(filter(config.linear))
                            .mag_filter(filter(config.mag_linear))
                            .mipmap_mode(if config.mip_linear {
                                vk::SamplerMipmapMode::LINEAR
                            } else {
                                vk::SamplerMipmapMode::NEAREST
                            })
                            .address_mode_u(mode(config.address[0]))
                            .address_mode_v(mode(config.address[1]))
                            .address_mode_w(mode(config.address[2]))
                            .min_lod(0.0)
                            .max_lod(config.max_level as f32)
                            .border_color(border),
                        None,
                    )
                }
                .map_err(err("texture sampler"))?;
                let s = Arc::new(Sampler {
                    device: self.device.clone(),
                    handle,
                });
                cache.samplers.insert(config, s.clone());
                s
            };
            cache.budget.touch(data.allocation, image.retained_bytes());
            images.push(image);
            samplers.push(sampler);
        }
        // Trim once at end_submit, after completed draws release their owners.
        // No destruction or repeated LRU scan in per-draw preparation.
        self.lane
            .preparation_profile
            .finish(prep, crate::PrepPhase::TextureBind, 0);
        let prep = self.lane.preparation_profile.mark();
        let key = DescriptorKey {
            layouts,
            counts: bindings.map(|b| b.len()),
            images: images
                .iter()
                .map(|i| Arc::as_ptr(&i.descriptor_identity) as usize)
                .collect(),
            samplers: bindings.into_iter().flatten().map(|b| b.sampler).collect(),
        };
        if let Some(allocation) = (count <= 128)
            .then(|| cache.descriptors.get(&key))
            .flatten()
        {
            self.lane
                .preparation_profile
                .count(crate::PrepCounter::DescriptorCacheHits, 1);
            self.lane
                .preparation_profile
                .finish(prep, crate::PrepPhase::Descriptor, 0);
            return Ok(Some(Descriptors { allocation, images }));
        }
        self.lane
            .preparation_profile
            .count(crate::PrepCounter::DescriptorCacheMisses, 1);
        let sizes = [vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(count as u32)];
        let pool_mark = self.lane.preparation_profile.mark();
        let cached = self.descriptor_pool.lock().unwrap().take(count as u32);
        let pool = if let Some(pool) = cached {
            self.lane
                .preparation_profile
                .count(crate::PrepCounter::DescriptorPoolHits, 1);
            pool
        } else {
            let pool = unsafe {
                self.device.create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default()
                        .max_sets(2)
                        .pool_sizes(&sizes),
                    None,
                )
            }
            .map_err(err("texture descriptor pool"))?;
            self.lane
                .preparation_profile
                .count(crate::PrepCounter::DescriptorPools, 1);
            pool
        };
        self.lane
            .preparation_profile
            .finish(pool_mark, crate::PrepPhase::DescriptorPool, 0);
        let mut owned = DescriptorAllocation {
            device: self.device.clone(),
            pool,
            capacity: count as u32,
            profile: self.lane.preparation_profile.clone(),
            cache: std::sync::Arc::downgrade(&self.descriptor_pool),
            sets: [vk::DescriptorSet::null(); 2],
            _identities: images
                .iter()
                .map(|i| i.descriptor_identity.clone())
                .collect(),
            _samplers: samplers,
        };
        let sets_mark = self.lane.preparation_profile.mark();
        let sets = unsafe {
            self.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(&layouts),
            )
        }
        .map_err(err("texture descriptor sets"))?;
        self.lane
            .preparation_profile
            .count(crate::PrepCounter::DescriptorSets, sets.len() as u64);
        owned.sets.copy_from_slice(&sets);
        self.lane
            .preparation_profile
            .finish(sets_mark, crate::PrepPhase::DescriptorSets, 0);
        let update = self.lane.preparation_profile.mark();
        let mut at = 0;
        for (stage, b) in bindings.into_iter().enumerate() {
            for slot in 0..b.len() {
                let infos = [vk::DescriptorImageInfo::default()
                    .sampler(owned._samplers[at].handle)
                    .image_view(images[at].objects.view)
                    .image_layout(vk::ImageLayout::GENERAL)];
                let writes = [vk::WriteDescriptorSet::default()
                    .dst_set(sets[stage])
                    .dst_binding(slot as u32)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(&infos)];
                unsafe {
                    self.device.update_descriptor_sets(&writes, &[]);
                }
                self.lane
                    .preparation_profile
                    .count(crate::PrepCounter::DescriptorWrites, 1);
                cache.stats.descriptor_updates += 1;
                at += 1;
            }
        }
        self.lane
            .preparation_profile
            .finish(update, crate::PrepPhase::DescriptorUpdate, 0);
        self.lane
            .preparation_profile
            .finish(prep, crate::PrepPhase::Descriptor, 0);
        cache.stats.descriptor_sets += 2;
        let allocation = Arc::new(owned);
        if count <= 128 {
            cache.descriptors.insert(key, allocation.clone());
        }
        Ok(Some(Descriptors { allocation, images }))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use ash::vk::Handle;
    #[test]
    fn comparison_snapshots_use_depth_copies_and_reject_colour_sampler_mismatches() {
        let data = Arc::new(TextureData {
            id: 1,
            allocation: 1,
            bounded: true,
            width: 2,
            height: 2,
            format: vk::Format::D32_SFLOAT.as_raw(),
            levels: 1,
            pixels: Arc::from(vec![0u8; 16]),
            tiled: None,
            shape: TextureShape::PLAIN,
        });
        let mut b = TextureBinding {
            data,
            sampler: TextureSampler {
                compare: Some(3),
                address: [2; 3],
                max_anisotropy: 0,
                linear: false,
                mag_linear: false,
                border: 0,
                integer: false,
                max_level: 0,
                mip_linear: false,
            },
        };
        b.validate().unwrap();
        let regions = packed_regions(&b.data);
        assert_eq!(regions.len(), 1);
        assert_eq!(
            regions[0].image_subresource.aspect_mask,
            vk::ImageAspectFlags::DEPTH
        );
        assert_eq!(
            (
                regions[0].image_extent.width,
                regions[0].image_extent.height,
                regions[0].image_extent.depth
            ),
            (2, 2, 1)
        );
        b.sampler.compare = None;
        assert!(b.validate().unwrap_err().contains("comparison"));
        b.sampler.compare = Some(8);
        assert!(b.validate().unwrap_err().contains("comparison"));
        b.sampler.compare = Some(3);
        Arc::make_mut(&mut b.data).format = texture_format(32, 1, 7).unwrap();
        assert!(b.validate().unwrap_err().contains("comparison"));
    }

    fn image(gpu: &Vk, id: u64, bytes: usize) -> Image {
        Image {
            descriptor_identity: Arc::new(()),
            objects: Objects::new(gpu),
            staging: CachedBuffer {
                buffer: vk::Buffer::null(),
                memory: vk::DeviceMemory::null(),
                mapped: 0,
                size: 0,
                address: 0,
                generation: 0,
                allocation: None,
            },
            tiled: false,
            gpu: None,
            native: None,
            uploaded_raw: 0,
            width: 1,
            height: 1,
            format: texture_format(8, 4, 4).unwrap(),
            levels: 1,
            shape: TextureShape::PLAIN,
            allocation: id,
            pixels: Arc::from([]),
            regions: Vec::new(),
            initialized: true,
            ready: AtomicBool::new(true),
            id,
            bytes,
        }
    }
    pub(crate) fn share_descriptors(d: &Descriptors) -> Descriptors {
        Descriptors {
            allocation: d.allocation.clone(),
            images: d.images.clone(),
        }
    }
    pub(crate) fn budget_descriptors(gpu: &Vk, bytes: usize) -> Descriptors {
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 8,
                height: 8,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
        let mut i = image(gpu, 1, bytes / 2);
        i.tiled = true;
        i.gpu = Some(GpuImage {
            retained: None,
            device: gpu.device.clone(),
            linear: CachedBuffer {
                size: bytes - bytes / 2,
                ..Default::default()
            },
            lookup: CachedBuffer::default(),
            dispatch: gpu.surface_dispatch(&plan, 0, 0, 0, 0).unwrap(),
        });
        Descriptors {
            allocation: Arc::new(DescriptorAllocation {
                device: gpu.device.clone(),
                pool: vk::DescriptorPool::null(),
                capacity: 0,
                profile: gpu.lane.preparation_profile.clone(),
                cache: std::sync::Weak::new(),
                sets: [vk::DescriptorSet::null(); 2],
                _identities: vec![],
                _samplers: vec![],
            }),
            images: vec![Arc::new(i)],
        }
    }
    pub(crate) fn cached_unready_conversion(gpu: &Vk, id: u64) -> Descriptors {
        // Host-driver lifetime model: the dispatch is never sent to real Vulkan.
        let mut descriptors = budget_descriptors(gpu, 8);
        let image = Arc::get_mut(&mut descriptors.images[0]).unwrap();
        // The host callback inspects the dispatch's source word at recording.
        let mut source = Buffer::scratch(
            gpu,
            4,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )
        .unwrap();
        image.staging = CachedBuffer {
            buffer: std::mem::replace(&mut source.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut source.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut source.mapped),
            size: source.size,
            address: source.address,
            allocation: source.allocation.take(),
            ..Default::default()
        };
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 8,
                height: 8,
            },
        )
        .unwrap();
        image.gpu.as_mut().unwrap().dispatch = gpu
            .surface_dispatch(
                &TransferPlan::new(layout, 1, 1, 1).unwrap(),
                0,
                image.staging.address,
                0,
                0,
            )
            .unwrap();
        image.id = id;
        image.ready.store(false, Ordering::Release);
        gpu.textures
            .lock()
            .unwrap()
            .images
            .insert(id, descriptors.images[0].clone());
        descriptors
    }

    #[test]
    fn abandoned_conversions_are_evicted_below_budget_after_last_owner_drops() {
        for fail_prepare in [false, true] {
            let gpu = crate::lifetime_tests::gpu();
            let mut seed = budget_descriptors(&gpu, 8);
            let idle = seed.images.pop().unwrap();
            gpu.textures.lock().unwrap().images.insert(1, idle);
            let mut binding = binding(2, 1);
            gpu.textures.lock().unwrap().samplers.insert(
                binding.sampler,
                Arc::new(Sampler {
                    device: gpu.device.clone(),
                    handle: vk::Sampler::null(),
                }),
            );
            let data = Arc::get_mut(&mut binding.data).unwrap();
            data.pixels = Arc::from([]);
            let layout = opgpu_tiling::Layout::new(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                opgpu_tiling::Surface {
                    tile_index: 13,
                    element_bytes: 4,
                    pitch: 8,
                    height: 8,
                },
            )
            .unwrap();
            let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
            data.tiled = Some(TiledData {
                native: false,
                imported: Some(crate::host_import::admission_test_range(
                    &gpu,
                    plan.tiled_bytes(),
                )),
                plan,
                bytes: data.pixels.clone(),
                lookup: Arc::from([]),
                retained: None,
            });
            if fail_prepare {
                crate::lifetime_tests::fail_next("sets");
            }
            let prepared =
                gpu.texture_descriptors([&[binding], &[]], [vk::DescriptorSetLayout::null(); 2]);
            if fail_prepare {
                assert!(
                    prepared.is_err(),
                    "descriptor failure after caching conversion"
                );
            } else {
                let prepared = prepared.unwrap().unwrap();
                gpu.end_submit();
                assert!(
                    gpu.textures.lock().unwrap().pending_gpu_conversions(),
                    "queued/recovery owner protects the dispatch"
                );
                assert!(gpu.textures.lock().unwrap().images.contains_key(&2));
                drop(prepared); // Cancellation before submission.
            }
            assert!(gpu.textures.lock().unwrap().pending_gpu_conversions());
            gpu.end_submit();
            let cache = gpu.textures.lock().unwrap();
            assert!(!cache.pending_gpu_conversions());
            assert!(!cache.images.contains_key(&2));
            assert_eq!(cache.stats.image_evictions, 1);
            assert!(cache.stats.image_evicted_retained_bytes > 0);
        }
    }

    #[test]
    #[ignore = "requires Vulkan host import (MoltenVK); abandoned conversion must not block unrelated window release"]
    fn abandoned_import_conversion_releases_windows_on_the_device() {
        let gpu = Vk::new().unwrap();
        if !gpu.supports_host_import() {
            eprintln!("SKIP unsupported host import platform");
            return;
        }
        let len = (64 * 1024usize).next_multiple_of(gpu.import_alignment as usize);
        let import = |id, range_len| {
            #[cfg(target_os = "linux")]
            let file = crate::udmabuf::sealed_memfd(len).unwrap();
            #[cfg(not(target_os = "linux"))]
            let file: std::os::fd::OwnedFd = {
                let path = std::env::temp_dir().join(format!(
                    "opgpu-abandoned-conversion-{}-{id}",
                    std::process::id()
                ));
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .unwrap();
                std::fs::remove_file(path).unwrap();
                file.set_len(len as u64).unwrap();
                file.into()
            };
            let _ = id;
            gpu.import_shared(&SharedRegion {
                file: Arc::new(file),
                region_offset: 0,
                region_len: len as u64,
                offset: 0,
                len: range_len,
            })
            .unwrap()
        };
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 8,
                height: 8,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
        let source = import(0, plan.tiled_bytes());
        let unrelated = import(1, len);
        let mut binding = binding(1, 1);
        let data = Arc::get_mut(&mut binding.data).unwrap();
        data.pixels = Arc::from([]);
        data.tiled = Some(TiledData {
            native: false,
            plan,
            bytes: data.pixels.clone(),
            imported: Some(source),
            retained: None,
            lookup: Arc::from([]),
        });
        let bindings = [binding];
        let slot = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let layouts = unsafe {
            [
                gpu.device
                    .create_descriptor_set_layout(
                        &vk::DescriptorSetLayoutCreateInfo::default().bindings(&slot),
                        None,
                    )
                    .unwrap(),
                gpu.device
                    .create_descriptor_set_layout(
                        &vk::DescriptorSetLayoutCreateInfo::default(),
                        None,
                    )
                    .unwrap(),
            ]
        };
        let prepared = gpu
            .texture_descriptors([&bindings, &[]], layouts)
            .unwrap()
            .unwrap();
        for _ in 0..crate::IMPORT_RELEASE_AGE {
            gpu.end_submit();
        }
        gpu.override_memory_scale_for_tests(1);
        assert_eq!(
            gpu.release_idle_import_windows().windows,
            0,
            "live conversion owner"
        );
        drop(prepared); // No command was submitted; this draw was cancelled.
        gpu.end_submit();
        assert!(!gpu.textures.lock().unwrap().pending_gpu_conversions());
        gpu.override_memory_scale_for_tests(1);
        assert_eq!(gpu.release_idle_import_windows().windows, 2);
        assert!(gpu.validate_import(&source).is_err());
        assert!(gpu.validate_import(&unrelated).is_err());
        // A new import and preparation must succeed, rather than sampling the
        // uninitialized image or replaying the now-stale dispatch.
        let mut fresh = bindings[0].clone();
        Arc::make_mut(&mut fresh.data)
            .tiled
            .as_mut()
            .unwrap()
            .imported = Some(import(2, source.len()));
        let prepared = gpu
            .texture_descriptors([&[fresh], &[]], layouts)
            .unwrap()
            .unwrap();
        gpu.commands(|d, cmd| unsafe { prepared.uploads(d, cmd, &mut HashSet::new()) })
            .unwrap();
        prepared.completed();
        drop(prepared);
        gpu.end_submit();
        assert!(!gpu.textures.lock().unwrap().pending_gpu_conversions());
        // Descriptor allocations must drop before their layouts and the device.
        gpu.textures.lock().unwrap().descriptors.clear();
        unsafe {
            for layout in layouts {
                gpu.device.destroy_descriptor_set_layout(layout, None);
            }
        }
    }

    // Reproduce res5's retained texture capacity before warming the next frame.
    // Each image stays within normal per-texture admission; only capacities are
    // enlarged, so no hundreds-of-MiB payload is allocated by the host driver.
    pub(crate) fn warmed_budget_descriptors(gpu: &Vk, bytes: usize) -> Descriptors {
        let mut remaining = bytes;
        let mut id = 0;
        let mut descriptors = budget_descriptors(gpu, 0);
        descriptors.images.clear();
        while remaining != 0 {
            let size = remaining.min(2 * MAX_NATIVE_TEXTURE_BYTES);
            let mut d = budget_descriptors(gpu, size);
            let image = Arc::get_mut(&mut d.images[0]).unwrap();
            image.id = id;
            image.allocation = id;
            let mut cache = gpu.textures.lock().unwrap();
            cache.budget.touch(id, image.retained_bytes());
            cache.used.insert(id, id);
            cache.images.insert(id, d.images.pop().unwrap());
            remaining -= size;
            id += 1;
        }
        {
            let cache = gpu.textures.lock().unwrap();
            assert_eq!(
                cache
                    .images
                    .values()
                    .map(|i| i.retained_bytes())
                    .sum::<usize>(),
                bytes
            );
        }
        gpu.end_submit();
        descriptors.images = gpu
            .textures
            .lock()
            .unwrap()
            .images
            .values()
            .cloned()
            .collect();
        assert_eq!(
            descriptors.images.len(),
            id as usize,
            "texels must remain cached"
        );
        descriptors
    }
    fn binding(id: u64, allocation: u64) -> TextureBinding {
        TextureBinding {
            data: Arc::new(TextureData {
                shape: TextureShape::PLAIN,
                id,
                allocation,
                bounded: true,
                width: 1,
                height: 1,
                format: texture_format(8, 4, 4).unwrap(),
                levels: 1,
                pixels: Arc::from([1, 2, 3, 4]),
                tiled: None,
            }),
            sampler: TextureSampler {
                compare: None,
                max_anisotropy: 0,
                linear: false,
                mag_linear: false,
                address: [2, 2, 2],
                border: 0,
                integer: true,
                max_level: 0,
                mip_linear: false,
            },
        }
    }

    #[test]
    fn retained_texture_draw_prepares_converts_executes_and_completes() {
        use crate::lifetime_tests::{events, Event};
        let gpu = crate::lifetime_tests::gpu();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 8,
                height: 8,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
        let usage = vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let mut baseline = Buffer::scratch(&gpu, plan.tiled_bytes(), usage).unwrap();
        baseline.write(0, &vec![17; plan.tiled_bytes()]).unwrap();
        let result = gpu
            .retain_native_surface(&mut baseline, Objects::new(&gpu), plan.clone(), None)
            .unwrap();
        drop(baseline);
        let mut binding = binding(2, 1);
        let data = Arc::get_mut(&mut binding.data).unwrap();
        data.pixels = Arc::from([]);
        data.tiled = Some(TiledData {
            native: false,
            plan: plan.clone(),
            bytes: data.pixels.clone(),
            lookup: Arc::from([]),
            imported: None,
            retained: Some((result, 0)),
        });
        // Supply an idle sampled image, so this exercises the production reuse
        // and retained-source branch without asking the host double to rasterize.
        let mut idle = image(&gpu, 1, plan.output_bytes());
        idle.tiled = true;
        let take = |mut b: Buffer<'_>| CachedBuffer {
            buffer: std::mem::replace(&mut b.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut b.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut b.mapped),
            size: b.size,
            address: b.address,
            generation: b.generation,
            allocation: b.allocation.take(),
        };
        let linear = take(Buffer::scratch(&gpu, 4, usage).unwrap());
        let lookup = take(Buffer::scratch(&gpu, 4, usage).unwrap());
        idle.gpu = Some(GpuImage {
            device: gpu.device.clone(),
            retained: None,
            dispatch: gpu
                .surface_dispatch(&plan, 0, 0, linear.address, lookup.address)
                .unwrap(),
            linear,
            lookup,
        });
        {
            let mut cache = gpu.textures.lock().unwrap();
            cache.images.insert(1, Arc::new(idle));
            cache.samplers.insert(
                binding.sampler,
                Arc::new(Sampler {
                    device: gpu.device.clone(),
                    handle: vk::Sampler::null(),
                }),
            );
        }
        gpu.lane.target_cache.lock().unwrap().active = Some(CachedTarget {
            front: CachedImage::take(&mut Objects::new(&gpu)),
            scratch: CachedImage::take(&mut Objects::new(&gpu)),
            key: target_cache::Key::colour(1, 1, ColourFormat::Bgra8),
            initialized: true,
        });
        gpu.set_deferred(true);
        let mut heap = gpu.heap(16).unwrap();
        heap.write(0, &[0; 4]).unwrap();
        let mut push = [0; 96];
        push[8..16].copy_from_slice(&heap.address().to_le_bytes());
        gpu.load_target(1, 1, &[17; 4]).unwrap();
        let textures = [binding];
        let mut draw = Draw {
            profile_key: 0,
            guest_key: 0,
            raster_discard: false,
            pipeline_fallback: None,
            vs: &[0],
            ps: &[1],
            push: &push,
            width: 1,
            height: 1,
            viewport: [0., 0., 1., 1.],
            depth: [0., 1.],
            scissor: [0, 0, 1, 1],
            cull: 0,
            clockwise: false,
            write_mask: 15,
            count: 3,
            instances: 1,
            blend: BlendState::default(),
            blend_constants: [0.; 4],
            depth_buffer: None,
            textures: [&textures, &[]],
        };
        assert_eq!(gpu.surface_stats().tiles, 0);
        // This public entry holds submission while prepare resolves the source.
        // The old surface_address() call deadlocked here.
        gpu.draw_resident(&draw).unwrap();
        let recovery = gpu.textures.lock().unwrap().images[&2].clone();
        let conversion = recovery.gpu.as_ref().unwrap().linear.buffer;
        gpu.textures.lock().unwrap().evict_idle(usize::MAX);
        assert_eq!(gpu.texture_stats().image_released_conversion_bytes, 0);
        assert!(!recovery.ready.load(Ordering::Acquire));
        assert_eq!(
            gpu.phase_stats().fence_waits,
            0,
            "GPU texture preparation cannot drain the queue"
        );
        let finished = gpu.finish_batch(&mut [0; 4]).unwrap();
        assert_eq!(
            gpu.surface_stats().tiles,
            1,
            "native image converted privately"
        );
        assert_eq!(finished.flags, [0]);
        assert!(events().contains(&Event::Object("draw", 1)));
        assert!(events().contains(&Event::FenceComplete));
        // A completed prefix can still be held for recovery. It must keep its
        // conversion storage until the last draw/recovery owner releases it.
        gpu.end_submit();
        assert_eq!(gpu.texture_stats().image_released_conversion_bytes, 0);
        assert_eq!(recovery.gpu.as_ref().unwrap().linear.buffer, conversion);
        assert!(recovery.ready.load(Ordering::Acquire));
        drop(recovery);
        gpu.end_submit();
        let released = gpu.texture_stats().image_released_conversion_bytes;
        assert!(released >= 8);
        assert!(gpu.textures.lock().unwrap().images[&2].gpu.is_none());

        // The warm ID needs just cached texels. A new content version must
        // preserve tiled reuse eligibility and reacquire a working conversion.
        let warm = gpu
            .texture_descriptors([&textures, &[]], [vk::DescriptorSetLayout::null(); 2])
            .unwrap()
            .unwrap();
        assert!(warm.images[0].gpu.is_none());
        drop(warm);
        let mut next = textures[0].clone();
        Arc::make_mut(&mut next.data).id = 3;
        let next_textures = [next];
        let cancelled = gpu
            .texture_descriptors([&next_textures, &[]], [vk::DescriptorSetLayout::null(); 2])
            .unwrap()
            .unwrap();
        assert_eq!(gpu.texture_stats().images_created, 0);
        assert_eq!(gpu.texture_stats().images_updated, 2);
        assert!(cancelled.images[0].gpu.is_some());
        assert!(!cancelled.images[0].ready.load(Ordering::Acquire));
        drop(cancelled);
        gpu.end_submit();
        assert_eq!(
            gpu.texture_stats().image_released_conversion_bytes,
            released
        );
        assert!(!gpu.textures.lock().unwrap().images.contains_key(&3));
        // The abandoned version was evicted even below the warm budget. Supply
        // another idle allocation because the host double refuses new images.
        let mut idle = image(&gpu, 4, plan.output_bytes());
        idle.tiled = true;
        idle.allocation = next_textures[0].data.allocation;
        gpu.textures
            .lock()
            .unwrap()
            .images
            .insert(4, Arc::new(idle));
        gpu.load_target(1, 1, &[17; 4]).unwrap();
        draw.textures = [&next_textures, &[]];
        gpu.draw_resident(&draw).unwrap();
        assert_eq!(gpu.finish_batch(&mut [0; 4]).unwrap().flags, [0]);
        gpu.end_submit();
        assert!(gpu.texture_stats().image_released_conversion_bytes > released);
        assert!(gpu.textures.lock().unwrap().images[&3].gpu.is_none());
        assert_eq!(
            gpu.read_surface_baseline(result).unwrap(),
            vec![17; plan.tiled_bytes()]
        );
        drop(heap);
        gpu.discard_surface(result);
        gpu.lane.target_cache.lock().unwrap().active.take();
        drain_descriptors(&gpu);
    }

    #[test]
    fn descriptor_preparation_leaves_trimming_to_submit_end() {
        let gpu = crate::lifetime_tests::gpu();
        let binding = binding(1, 1);
        {
            let mut cache = gpu.textures.lock().unwrap();
            for id in 1..=4 {
                cache
                    .images
                    .insert(id, Arc::new(image(&gpu, id, MAX_NATIVE_TEXTURE_BYTES)));
                cache.used.insert(id, id);
            }
            cache.samplers.insert(
                binding.sampler,
                Arc::new(Sampler {
                    device: gpu.device.clone(),
                    handle: vk::Sampler::null(),
                }),
            );
        }
        let descriptors = gpu
            .texture_descriptors([&[binding], &[]], [vk::DescriptorSetLayout::null(); 2])
            .unwrap();
        assert_eq!(gpu.texture_stats().image_trims, 0);
        assert_eq!(gpu.textures.lock().unwrap().images.len(), 4);
        drop(descriptors);
        gpu.end_submit();
        let stats = gpu.texture_stats();
        assert_eq!(stats.image_trims, 1);
        assert_eq!(stats.image_evictions, 2);
        assert_eq!(
            stats.image_idle_retained_bytes,
            (2 * MAX_NATIVE_TEXTURE_BYTES) as u64
        );
        assert!(
            !crate::lifetime_tests::events().contains(&crate::lifetime_tests::Event::FenceComplete)
        );
        *gpu.textures.lock().unwrap() = Textures::default();
    }

    pub(crate) fn prepared_descriptors(gpu: &Vk) -> Descriptors {
        let b = binding(1, 1);
        {
            let mut cache = gpu.textures.lock().unwrap();
            cache
                .images
                .entry(1)
                .or_insert_with(|| Arc::new(image(gpu, 1, 4)));
            cache.samplers.entry(b.sampler).or_insert_with(|| {
                Arc::new(Sampler {
                    device: gpu.device.clone(),
                    handle: vk::Sampler::null(),
                })
            });
        }
        gpu.texture_descriptors([&[b], &[]], [vk::DescriptorSetLayout::null(); 2])
            .unwrap()
            .unwrap()
    }
    pub(crate) fn drain_descriptors(gpu: &Vk) {
        *gpu.textures.lock().unwrap() = Textures::default();
        gpu.destroy_resource_pools();
    }
    pub(crate) fn evict_descriptor_lookups(gpu: &Vk) {
        gpu.textures.lock().unwrap().descriptors.clear();
    }
    #[test]
    fn descriptor_identity_reuses_handles_for_new_pixels_without_pinning_images() {
        let gpu = crate::lifetime_tests::gpu();
        let first = prepared_descriptors(&gpu);
        let allocation = first.allocation.clone();
        drop(first);
        {
            let mut cache = gpu.textures.lock().unwrap();
            let mut image = cache.images.remove(&1).unwrap();
            assert_eq!(
                Arc::strong_count(&image),
                1,
                "descriptor cache must not pin texels"
            );
            Arc::get_mut(&mut image).unwrap().id = 2;
            cache.images.insert(2, image);
        }
        let changed = binding(2, 1);
        let second = gpu
            .texture_descriptors(
                [&[changed.clone()], &[]],
                [vk::DescriptorSetLayout::null(); 2],
            )
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&allocation, &second.allocation));
        // Resource identity stays exact while content versions change. Uploads
        // and ready flags belong to the current Image, outside the set cache.
        let before = gpu.texture_stats().descriptor_updates;
        for change in 0..4 {
            let mut b = changed.clone();
            let mut layouts = [vk::DescriptorSetLayout::null(); 2];
            match change {
                0 => b.sampler.border = 1,
                1 => layouts[0] = vk::DescriptorSetLayout::from_raw(17),
                2 => b.sampler.address[0] = 0,
                _ => b.sampler.address[1] = 1,
            }
            gpu.textures
                .lock()
                .unwrap()
                .samplers
                .entry(b.sampler)
                .or_insert_with(|| {
                    Arc::new(Sampler {
                        device: gpu.device.clone(),
                        handle: vk::Sampler::null(),
                    })
                });
            let next = gpu
                .texture_descriptors([&[b], &[]], layouts)
                .unwrap()
                .unwrap();
            assert!(!Arc::ptr_eq(&allocation, &next.allocation));
        }
        assert_eq!(gpu.texture_stats().descriptor_updates, before + 4);
        // Stage/slot counts, order and replaced image allocations all miss.
        let stage = gpu
            .texture_descriptors(
                [&[], &[changed.clone()]],
                [vk::DescriptorSetLayout::null(); 2],
            )
            .unwrap()
            .unwrap();
        assert!(!Arc::ptr_eq(&allocation, &stage.allocation));
        let count = gpu
            .texture_descriptors(
                [&[changed.clone(), changed.clone()], &[]],
                [vk::DescriptorSetLayout::null(); 2],
            )
            .unwrap()
            .unwrap();
        assert!(!Arc::ptr_eq(&allocation, &count.allocation));
        gpu.textures
            .lock()
            .unwrap()
            .images
            .insert(3, Arc::new(image(&gpu, 3, 4)));
        let third = binding(3, 3);
        let ordered = gpu
            .texture_descriptors(
                [&[changed.clone(), third.clone()], &[]],
                [vk::DescriptorSetLayout::null(); 2],
            )
            .unwrap()
            .unwrap();
        let reversed = gpu
            .texture_descriptors(
                [&[third, changed.clone()], &[]],
                [vk::DescriptorSetLayout::null(); 2],
            )
            .unwrap()
            .unwrap();
        assert!(!Arc::ptr_eq(&ordered.allocation, &reversed.allocation));
        gpu.textures
            .lock()
            .unwrap()
            .images
            .insert(2, Arc::new(image(&gpu, 2, 4)));
        let replaced = gpu
            .texture_descriptors(
                [&[changed.clone()], &[]],
                [vk::DescriptorSetLayout::null(); 2],
            )
            .unwrap()
            .unwrap();
        assert!(!Arc::ptr_eq(&allocation, &replaced.allocation));
        for n in 0..140 {
            let layouts = [
                vk::DescriptorSetLayout::from_raw(1000 + n),
                vk::DescriptorSetLayout::null(),
            ];
            drop(
                gpu.texture_descriptors([&[changed.clone()], &[]], layouts)
                    .unwrap(),
            );
        }
        assert!(gpu.textures.lock().unwrap().descriptors.stats.evictions > 0);
        drop((
            allocation, second, stage, count, ordered, reversed, replaced,
        ));
        drain_descriptors(&gpu);
    }
    #[test]
    fn descriptor_reuse_keeps_sets_immutable_through_recovery_and_eviction() {
        use crate::lifetime_tests::{events, Event};
        let gpu = crate::lifetime_tests::gpu();
        let first = prepared_descriptors(&gpu);
        let pool = first.allocation.pool;
        let sets = first.allocation.sets;
        let second = prepared_descriptors(&gpu);
        assert_eq!(second.allocation.pool, pool);
        assert_eq!(second.allocation.sets, sets);
        let first = finish_submission(first, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
        let first = finish_submission(first, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
        gpu.textures.lock().unwrap().descriptors.clear();
        assert!(!events()
            .iter()
            .any(|e| matches!(e, Event::Object("descriptor_reset", _))));
        drop(first);
        assert!(!events()
            .iter()
            .any(|e| matches!(e, Event::Object("descriptor_reset", _))));
        drop(second);
        let third = prepared_descriptors(&gpu);
        assert_eq!(third.allocation.pool, pool);
        assert_ne!(third.allocation.sets, sets);
        let ev = events();
        assert!(
            ev.iter()
                .position(|e| *e == Event::Object("descriptor_reset", pool.as_raw()))
                .unwrap()
                > ev.iter().rposition(|e| *e == Event::FenceComplete).unwrap()
        );
        drop(third);
        drain_descriptors(&gpu);
    }
    #[test]
    fn descriptor_exhaustion_allocation_failure_reset_failure_and_teardown() {
        use crate::lifetime_tests::{events, fail_next, Event};
        let gpu = crate::lifetime_tests::gpu();
        *gpu.descriptor_pool.lock().unwrap() = reuse::Pool::new(0, 1);
        let first = prepared_descriptors(&gpu);
        let pool = first.allocation.pool;
        let second = prepared_descriptors(&gpu);
        gpu.textures.lock().unwrap().descriptors.clear();
        drop((first, second));
        assert!(events().contains(&Event::Object("descriptor_reset", pool.as_raw())));
        fail_next("sets");
        let b = binding(1, 1);
        assert!(gpu
            .texture_descriptors([&[b], &[]], [vk::DescriptorSetLayout::null(); 2])
            .is_err());
        // Failed allocation resets its owned pool; the next draw is admissible.
        let good = prepared_descriptors(&gpu);
        let failed = good.allocation.pool;
        gpu.textures.lock().unwrap().descriptors.clear();
        fail_next("reset");
        drop(good);
        assert!(events().contains(&Event::Object("descriptor_pool", failed.as_raw())));
        assert_eq!(gpu.descriptor_pool.lock().unwrap().len(), 0);
        drop(prepared_descriptors(&gpu));
        drain_descriptors(&gpu);
        assert_eq!(gpu.descriptor_pool.lock().unwrap().len(), 0);
    }

    #[test]
    fn texture_scratch_stays_checked_out_through_last_image_reference() {
        let gpu = crate::lifetime_tests::gpu();
        let mut scratch = Buffer::scratch(&gpu, 4, vk::BufferUsageFlags::TRANSFER_SRC).unwrap();
        let id = scratch.buffer;
        let mut i = image(&gpu, 1, 4);
        i.staging = CachedBuffer {
            buffer: std::mem::replace(&mut scratch.buffer, vk::Buffer::null()),
            memory: std::mem::replace(&mut scratch.memory, vk::DeviceMemory::null()),
            mapped: std::mem::take(&mut scratch.mapped),
            size: scratch.size,
            address: scratch.address,
            generation: scratch.generation,
            allocation: scratch.allocation.take(),
        };
        drop(scratch);
        let cache = Arc::new(i);
        let recovery = cache.clone();
        drop(cache);
        let recovery = finish_submission(recovery, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
        let recovery = finish_submission(recovery, |_| gpu.submit_and_wait(&[], vk::Fence::null()));
        assert_eq!(gpu.buffer_pool.lock().unwrap().len(), 0);
        drop(recovery);
        let scratch = Buffer::scratch(&gpu, 4, vk::BufferUsageFlags::TRANSFER_SRC).unwrap();
        assert_eq!(scratch.buffer, id);
        drop(scratch);
        gpu.destroy_resource_pools();
    }

    #[test]
    fn full_overwrites_discard_old_contents_but_partial_uploads_preserve_them() {
        for initialized in [false, true] {
            let (stage, barrier) = upload_barrier(vk::Image::null(), initialized, true, 1);
            assert_eq!(stage, vk::PipelineStageFlags::TOP_OF_PIPE);
            assert_eq!(barrier.old_layout, vk::ImageLayout::UNDEFINED);
            assert!(barrier.src_access_mask.is_empty());
            assert_eq!(barrier.new_layout, vk::ImageLayout::GENERAL);
            assert_eq!(barrier.dst_access_mask, vk::AccessFlags::TRANSFER_WRITE);
        }
        let (stage, barrier) = upload_barrier(vk::Image::null(), true, false, 1);
        assert_eq!(stage, vk::PipelineStageFlags::ALL_COMMANDS);
        assert_eq!(barrier.old_layout, vk::ImageLayout::GENERAL);
        assert_eq!(barrier.src_access_mask, vk::AccessFlags::SHADER_READ);
        let (_, barrier) = upload_barrier(vk::Image::null(), false, false, 1);
        assert_eq!(barrier.old_layout, vk::ImageLayout::UNDEFINED);
    }

    #[test]
    fn referenced_and_unready_versions_allocate_instead_of_waiting() {
        use crate::lifetime_tests::{events, Event};
        for referenced in [false, true] {
            let gpu = crate::lifetime_tests::gpu();
            let mut old = image(&gpu, 1, 4);
            old.staging.size = 4;
            old.ready.store(referenced, Ordering::Release);
            let old = Arc::new(old);
            gpu.textures.lock().unwrap().images.insert(1, old.clone());
            let held = referenced.then(|| old.clone());
            drop(old);
            let binding = binding(2, 1);
            // The fake device refuses fresh allocations. Reaching that refusal
            // without a submit/wait proves that a held version is left alone.
            assert!(gpu
                .texture_descriptors([&[binding], &[]], [vk::DescriptorSetLayout::null(); 2])
                .is_err());
            assert!(events().contains(&Event::Object("image_allocation_attempt", 1)));
            assert!(!events().contains(&Event::Submit));
            assert!(!events().contains(&Event::FenceComplete));
            let stats = gpu.texture_stats();
            assert_eq!(stats.image_reuse_blocked_referenced, u64::from(referenced));
            assert_eq!(stats.image_reuse_blocked_unready, u64::from(!referenced));
            assert_eq!(stats.images_updated, 0);
            drop(held);
            gpu.textures.lock().unwrap().images.clear();
        }
    }

    #[test]
    fn idle_budget_charges_transfer_storage_and_snapshots_without_waiting() {
        let gpu = crate::lifetime_tests::gpu();
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        let mut cache = Textures::default();
        for id in 0..5 {
            let mut image = image(&gpu, id, atlas);
            // Fake allocation sizes: no actual large allocation or GPU needed.
            image.staging.size = atlas;
            image.pixels = Arc::from([1, 2, 3, 4]);
            let storage = image.retained_bytes();
            assert_eq!(storage, 2 * atlas + 4);
            cache.budget.touch(id, storage);
            cache.used.insert(id, id);
            cache.images.insert(id, Arc::new(image));
        }
        let held = cache.images[&0].clone();
        cache.evict_idle(8 * atlas);
        assert_eq!(cache.stats.image_idle_budget_bytes, (8 * atlas) as u64);
        assert_eq!(cache.stats.image_evictions, 1);
        assert!(!cache.images.contains_key(&1));
        assert!(cache.images.contains_key(&0));
        assert_eq!(cache.stats.image_cached_bytes, (4 * atlas) as u64);
        assert_eq!(cache.stats.image_retained_bytes, (8 * atlas + 16) as u64);
        assert_eq!(
            cache.stats.image_idle_retained_bytes,
            (6 * atlas + 12) as u64
        );
        assert_eq!(
            cache.stats.image_evicted_retained_bytes,
            (2 * atlas + 4) as u64
        );
        assert!(
            !crate::lifetime_tests::events().contains(&crate::lifetime_tests::Event::FenceComplete)
        );
        drop(held);
    }

    /// S35 ln27: idle versions a submit superseded are trimmed inside the
    /// submit with the submit-end budget and LRU order; held and unfinished
    /// versions stay, and the submit-end gauges are left alone.
    #[test]
    fn within_submit_trim_evicts_only_ready_cache_owned_versions_in_lru_order() {
        let gpu = crate::lifetime_tests::gpu();
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        let mut cache = Textures::default();
        for id in 0..6 {
            let image = image(&gpu, id, atlas);
            // Unfinished upload: never destroyed inside a submit.
            image.ready.store(id != 1, Ordering::Release);
            cache.used.insert(id, id);
            cache.images.insert(id, Arc::new(image));
        }
        let held = cache.images[&0].clone();
        cache.created_since_trim = WITHIN_SUBMIT_TRIM_BYTES;
        // Working set 0: the budget is the two-image floor.
        let trim = cache.evict_idle_within_submit(8 * atlas);
        assert_eq!(trim.budget, 2 * atlas);
        assert_eq!(trim.created, WITHIN_SUBMIT_TRIM_BYTES);
        assert_eq!((trim.images, trim.cached, trim.referenced), (6, 6 * atlas, atlas));
        // Idle: 1 (unfinished) and 2..=5; 2, 3 and 4 are the oldest ready ones.
        assert_eq!(trim.evicted, 3);
        assert_eq!(trim.evicted_retained, 3 * atlas);
        assert_eq!(trim.idle, 2 * atlas);
        assert!(cache.images.contains_key(&0) && cache.images.contains_key(&1));
        assert!(!cache.images.contains_key(&2) && !cache.images.contains_key(&3));
        assert!(!cache.images.contains_key(&4) && cache.images.contains_key(&5));
        assert_eq!(cache.created_since_trim, 0);
        assert_eq!(cache.stats.image_within_submit_trims, 1);
        assert_eq!(cache.stats.image_within_submit_evictions, 3);
        assert_eq!(cache.stats.image_evictions, 3);
        assert_eq!(cache.stats.image_evicted_bytes, (3 * atlas) as u64);
        assert_eq!(cache.stats.image_trims, 0);
        assert_eq!(cache.stats.image_idle_budget_bytes, 0);
        // Within budget: nothing more goes, held or not.
        drop(held);
        let trim = cache.evict_idle_within_submit(8 * atlas);
        assert_eq!((trim.evicted, trim.idle, trim.referenced), (1, 2 * atlas, 0));
        assert!(!cache.images.contains_key(&0), "least recently used ready version");
        assert!(cache.images.contains_key(&1) && cache.images.contains_key(&5));
        // The submit-end trim restarts the creation count.
        cache.created_since_trim = 7;
        cache.evict_idle(8 * atlas);
        assert_eq!(cache.created_since_trim, 0);
        assert!(
            !crate::lifetime_tests::events().contains(&crate::lifetime_tests::Event::FenceComplete)
        );
    }

    /// The trim runs on the miss path before a new image is allocated, and
    /// only once a submit has created `WITHIN_SUBMIT_TRIM_BYTES`; below that
    /// a miss changes nothing (no scan, no eviction).
    #[test]
    fn misses_trim_inside_a_submit_only_past_the_creation_threshold() {
        use crate::lifetime_tests::{events, Event};
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        for created in [0, WITHIN_SUBMIT_TRIM_BYTES - 8] {
            let gpu = crate::lifetime_tests::gpu();
            {
                let mut cache = gpu.textures.lock().unwrap();
                for id in 10..16 {
                    cache.used.insert(id, id);
                    cache.images.insert(id, Arc::new(image(&gpu, id, atlas)));
                }
                cache.created_since_trim = created;
            }
            // A new allocation identity: no reuse candidate. The fake device
            // refuses the image allocation that follows the trim.
            let binding = binding(2, 2);
            assert!(gpu
                .texture_descriptors([&[binding], &[]], [vk::DescriptorSetLayout::null(); 2])
                .is_err());
            assert!(events().contains(&Event::Object("image_allocation_attempt", 1)));
            let mut cache = gpu.textures.lock().unwrap();
            let trimmed = created != 0;
            assert_eq!(cache.stats.image_within_submit_trims, u64::from(trimmed));
            // 1x1 RGBA8: 4 image + 4 staging bytes crossed the threshold.
            let (evicted, left) = if trimmed { (4, 2) } else { (0, 6) };
            assert_eq!(cache.stats.image_within_submit_evictions, evicted);
            assert_eq!(cache.images.len(), left);
            if trimmed {
                assert!(cache.images.contains_key(&14) && cache.images.contains_key(&15));
                assert_eq!(cache.created_since_trim, 0);
            } else {
                assert_eq!(cache.created_since_trim, 8);
            }
            cache.images.clear();
        }
    }

    #[test]
    fn retained_imported_texture_capacities_are_charged_once_per_version() {
        let gpu = crate::lifetime_tests::gpu();
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 8,
                height: 8,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
        let images: Vec<_> = (0..64)
            .map(|id| {
                let mut i = image(&gpu, id, atlas);
                i.tiled = true;
                // Capacity-only host-driver fixture: no multi-GiB allocation. An
                // imported version uploads zero raw bytes but owns both resources.
                i.gpu = Some(GpuImage {
                    retained: None,
                    device: gpu.device.clone(),
                    linear: CachedBuffer {
                        size: atlas,
                        ..CachedBuffer::default()
                    },
                    lookup: CachedBuffer {
                        size: 256,
                        ..CachedBuffer::default()
                    },
                    dispatch: gpu.surface_dispatch(&plan, 0, 0, 0, 0).unwrap(),
                });
                i.staging.size = 4;
                i.ready.store(id % 2 == 0, Ordering::Release);
                assert_eq!(i.uploaded_bytes(), 0);
                Arc::new(i)
            })
            .collect();
        let mut descriptors = Descriptors {
            allocation: Arc::new(DescriptorAllocation {
                device: gpu.device.clone(),
                pool: vk::DescriptorPool::null(),
                capacity: 0,
                profile: gpu.lane.preparation_profile.clone(),
                cache: std::sync::Weak::new(),
                sets: [vk::DescriptorSet::null(); 2],
                _identities: vec![],
                _samplers: vec![],
            }),
            images: images.clone(),
        };
        descriptors.images.extend(images);
        let mut seen = HashSet::new();
        let bytes = descriptors.pending_bytes(&mut seen);
        assert_eq!(bytes, 64 * (2 * atlas + 256 + 4));
        assert!(bytes > gpu.recording_budget_bytes());
        assert_eq!(
            descriptors.pending_bytes(&mut seen),
            0,
            "repeated draw references share storage"
        );
        drop(descriptors);
        gpu.destroy_resource_pools();
    }

    #[test]
    fn idle_budget_keeps_the_peak_when_a_charge_shrinks_within_a_submit() {
        let m = MAX_NATIVE_TEXTURE_BYTES;
        let mut budget = ImageBudget::default();
        budget.touch(1, 3 * m);
        budget.touch(1, 2 * m);
        budget.touch(2, m);
        // 3M was live before the recharge; the budget must not drop below it.
        assert_eq!(budget.working_set_bytes(), 3 * m);
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 4 * m);
    }

    #[test]
    fn idle_bound_follows_device_and_allocation_budgets() {
        let gpu = crate::lifetime_tests::gpu();
        let mib = 1024 * 1024;
        let mut budget = ImageBudget::default();
        budget.touch(1, 8 * 1024 * mib);
        for (heap, expected) in [
            (0, 768 * mib),
            (256 * mib, 64 * mib), // A known heap overrides the warm-cache floor.
            (2 * 1024 * mib, 512 * mib),
            (3 * 1024 * mib, 768 * mib),
            (4 * 1024 * mib, 1024 * mib),
            (64 * 1024 * mib, 1024 * mib), // Recording allocation ceiling.
        ] {
            *gpu.recording_heap_bytes.lock().unwrap() = heap as u64;
            let limit = gpu.texture_idle_limit();
            assert_eq!(limit, expected);
            assert!(limit <= gpu.recording_budget_bytes());
            assert_eq!(budget.idle_bytes(limit), expected);
            if heap != 0 {
                assert!(limit <= heap / 4);
            }
        }
        assert_eq!(budget.idle_bytes(0), 0);
    }

    #[test]
    fn fitting_working_set_reuses_images_across_submits_without_recreation() {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        *gpu.recording_heap_bytes.lock().unwrap() = 4 * 1024 * 1024 * 1024;
        let layouts = [vk::DescriptorSetLayout::null(); 2];
        gpu.textures.lock().unwrap().samplers.insert(
            binding(0, 0).sampler,
            Arc::new(Sampler {
                device: gpu.device.clone(),
                handle: vk::Sampler::null(),
            }),
        );
        // Create through production preparation, then charge capacity-only
        // image storage: a 960 MiB set without allocating it on the host.
        for allocation in 0..15 {
            drop(
                gpu.texture_descriptors([&[binding(allocation, allocation)], &[]], layouts)
                    .unwrap(),
            );
            let mut cache = gpu.textures.lock().unwrap();
            let image = Arc::get_mut(cache.images.get_mut(&allocation).unwrap()).unwrap();
            image.objects.memory_bytes = MAX_NATIVE_TEXTURE_BYTES;
            image.ready.store(true, Ordering::Release);
        }
        let created = gpu.texture_stats().images_created;
        assert_eq!(created, 15);
        for frame in 1..=4 {
            gpu.begin_submit();
            for allocation in 0..15 {
                // New immutable content IDs use the existing logical allocation.
                // Unchanged pixels avoid any real transfer in this host test.
                let b = binding(frame * 15 + allocation, allocation);
                drop(gpu.texture_descriptors([&[b], &[]], layouts).unwrap());
            }
            gpu.end_submit();
            let stats = gpu.texture_stats();
            assert_eq!(stats.images_created, created);
            assert_eq!(stats.images_updated, frame * 15);
            assert_eq!(stats.image_evictions, 0);
            assert!(stats.image_working_set_bytes > (8 * MAX_NATIVE_TEXTURE_BYTES) as u64);
            assert!(stats.image_idle_retained_bytes <= stats.image_idle_budget_bytes);
            // An intervening smaller context must not erase the high-water mark.
            gpu.begin_submit();
            gpu.end_submit();
            assert_eq!(gpu.texture_stats().image_evictions, 0);
        }
        assert!(
            !crate::lifetime_tests::events().contains(&crate::lifetime_tests::Event::FenceComplete)
        );
        drain_descriptors(&gpu);
    }

    #[test]
    fn reduced_device_budget_evicts_idle_images_but_preserves_draw_owners() {
        let gpu = crate::lifetime_tests::gpu();
        *gpu.recording_heap_bytes.lock().unwrap() = 4 * 1024 * 1024 * 1024;
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        {
            let mut cache = gpu.textures.lock().unwrap();
            for id in 0..7 {
                cache.images.insert(id, Arc::new(image(&gpu, id, atlas)));
                cache.used.insert(id, id);
                cache.budget.touch(id, atlas);
            }
        }
        gpu.end_submit();
        assert_eq!(gpu.texture_stats().image_evictions, 0);
        let held = gpu.textures.lock().unwrap().images[&0].clone();
        *gpu.recording_heap_bytes.lock().unwrap() = 1024 * 1024 * 1024;
        gpu.end_submit();
        {
            let cache = gpu.textures.lock().unwrap();
            assert_eq!(cache.stats.image_idle_budget_bytes, (4 * atlas) as u64);
            assert_eq!(cache.stats.image_idle_retained_bytes, (4 * atlas) as u64);
            assert_eq!(cache.stats.image_evictions, 2);
            assert!(cache.images.contains_key(&0));
            assert!(!cache.images.contains_key(&1));
            assert!(!cache.images.contains_key(&2));
        }
        drop(held);
        gpu.end_submit();
        assert_eq!(gpu.texture_stats().image_evictions, 3);
        assert!(!gpu.textures.lock().unwrap().images.contains_key(&0));
        drain_descriptors(&gpu);
    }

    #[test]
    fn live_budget_scale_evicts_stale_images_but_never_the_working_set() {
        let gpu = crate::lifetime_tests::gpu();
        *gpu.recording_heap_bytes.lock().unwrap() = 4 * 1024 * 1024 * 1024;
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        {
            let mut cache = gpu.textures.lock().unwrap();
            // Seven images in the working set and one stale one, all idle.
            for id in 0..8 {
                cache.images.insert(id, Arc::new(image(&gpu, id, atlas)));
                cache.used.insert(id, id + 10);
                if id >= 1 {
                    cache.budget.touch(id, atlas);
                }
            }
        }
        gpu.end_submit();
        assert_eq!(gpu.texture_stats().image_evictions, 0);
        // Full pressure: 1/8 of the 1 GiB ceiling is below the 448 MiB set.
        gpu.memory_scale_ppm.store(
            crate::memory_budget::MIN_SCALE_PPM,
            std::sync::atomic::Ordering::Relaxed,
        );
        assert_eq!(gpu.texture_idle_limit(), 128 * 1024 * 1024);
        gpu.end_submit();
        {
            let cache = gpu.textures.lock().unwrap();
            assert_eq!(cache.stats.image_idle_budget_bytes, (7 * atlas) as u64);
            assert_eq!(cache.stats.image_evictions, 1);
            assert!(!cache.images.contains_key(&0));
            assert!((1..8).all(|id| cache.images.contains_key(&id)));
        }
        // The device bound still wins over the working-set floor.
        *gpu.recording_heap_bytes.lock().unwrap() = 1024 * 1024 * 1024;
        gpu.end_submit();
        assert_eq!(
            gpu.texture_stats().image_idle_budget_bytes,
            (4 * atlas) as u64
        );
        drain_descriptors(&gpu);
    }

    #[test]
    fn idle_budget_retains_atlas_working_set_and_is_bounded() {
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        let mut budget = ImageBudget::default();
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 2 * atlas);
        for id in 0..5 {
            budget.touch(id, atlas);
        }
        assert_eq!(budget.working_set_bytes(), 5 * atlas);
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 6 * atlas);
        // Fresh untracked versions of a surface do not inflate the working set.
        budget.touch(0, atlas);
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 6 * atlas);
        budget.begin_submit();
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 6 * atlas);
        budget.touch(0, atlas);
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 6 * atlas);
        budget.begin_submit();
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 6 * atlas);
        for id in 0..256 {
            budget.touch(id, atlas);
        }
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 16 * atlas);
        budget.begin_submit();
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 16 * atlas);
        budget.begin_submit();
        assert_eq!(budget.idle_bytes(16 * MAX_NATIVE_TEXTURE_BYTES), 16 * atlas);
    }

    #[test]
    fn idle_eviction_keeps_referenced_images_and_removes_only_oldest_excess() {
        let gpu = crate::lifetime_tests::gpu();
        let atlas = MAX_NATIVE_TEXTURE_BYTES;
        let mut cache = Textures::default();
        for id in 0..6 {
            cache.used.insert(id, id);
            cache.images.insert(
                id,
                Arc::new(Image {
                    descriptor_identity: Arc::new(()),
                    objects: Objects::new(&gpu),
                    staging: CachedBuffer {
                        buffer: vk::Buffer::null(),
                        memory: vk::DeviceMemory::null(),
                        mapped: 0,
                        size: 0,
                        address: 0,
                        generation: 0,
                        allocation: None,
                    },
                    tiled: false,
                    gpu: None,
                    native: None,
                    uploaded_raw: 0,
                    width: 4096,
                    height: 4096,
                    format: texture_format(8, 4, 4).unwrap(),
                    levels: 1,
                    shape: TextureShape::PLAIN,
                    allocation: id,
                    pixels: Arc::from([]),
                    regions: Vec::new(),
                    initialized: true,
                    ready: AtomicBool::new(true),
                    id,
                    bytes: atlas,
                }),
            );
        }
        for id in 0..3 {
            cache.budget.touch(id, atlas);
        }
        let retained = cache.images[&0].clone();
        cache.evict_idle(gpu.texture_idle_limit());
        assert_eq!(cache.stats.image_idle_budget_bytes, (4 * atlas) as u64);
        assert_eq!(cache.stats.image_referenced_bytes, atlas as u64);
        assert_eq!(cache.stats.image_cached_bytes, (5 * atlas) as u64);
        assert!(!cache.images.contains_key(&1));
        assert!(
            cache.images.contains_key(&0),
            "oldest referenced image survives"
        );
        assert_eq!(cache.stats.image_evictions, 1);
        assert_eq!(cache.stats.image_evicted_bytes, atlas as u64);
        drop(retained);
        cache.evict_idle(gpu.texture_idle_limit());
        assert!(!cache.images.contains_key(&0));
        assert_eq!(cache.stats.image_evictions, 2);
        cache.begin_submit();
        cache.begin_submit();
        *gpu.textures.lock().unwrap() = cache;
        gpu.end_submit();
        let cache = std::mem::take(&mut *gpu.textures.lock().unwrap());
        assert_eq!(cache.stats.image_cached_bytes, (4 * atlas) as u64);
        assert_eq!(cache.stats.image_evictions, 2);
        assert!(cache.images.contains_key(&2) && cache.images.contains_key(&5));
    }

    #[test]
    fn compact_raw_tiled_images_validate_without_component_expansion() {
        use opgpu_tiling::{Layout, RowSize, Surface, Tables};
        let tables = Tables::liverpool(RowSize::Kib2);
        for bits in [8, 16, 32] {
            for components in [1, 2, 4] {
                let layout = Layout::new(
                    &tables,
                    Surface {
                        tile_index: 8,
                        element_bytes: bits / 8 * components,
                        pitch: 64,
                        height: 64,
                    },
                )
                .unwrap();
                let plan = TransferPlan::new(layout, 64, 64, 1).unwrap();
                assert!(plan.conversion.is_none());
                assert_eq!(
                    plan.output_bytes(),
                    64 * 64 * bits as usize / 8 * components as usize
                );
                let pixels: Arc<[u8]> = vec![0; plan.tiled_bytes()].into();
                let mut b = TextureBinding {
                    data: Arc::new(TextureData {
                        shape: TextureShape::PLAIN,
                        id: 1,
                        allocation: 1,
                        bounded: true,
                        width: 64,
                        height: 64,
                        format: texture_format(bits, components, 4).unwrap(),
                        levels: 1,
                        pixels: pixels.clone(),
                        tiled: Some(TiledData {
                            native: false,
                            retained: None,
                            plan,
                            bytes: pixels,
                            imported: None,
                            lookup: Arc::from([]),
                        }),
                    }),
                    sampler: TextureSampler {
                        compare: None,
                        max_anisotropy: 0,
                        linear: false,
                        mag_linear: false,
                        address: [2, 2, 2],
                        border: 1,
                        integer: true,
                        max_level: 0,
                        mip_linear: false,
                    },
                };
                b.validate().unwrap();
                Arc::make_mut(&mut b.data).tiled.as_mut().unwrap().lookup = Arc::from([0]);
                assert!(b.validate().unwrap_err().contains("lookup"));
            }
        }
    }
    #[test]
    fn sparse_uploads_coalesce_changed_rows_and_preserve_staging_offsets() {
        let mut data = TextureData {
            shape: TextureShape::PLAIN,
            tiled: None,
            id: 1,
            allocation: 1,
            bounded: true,
            width: 3,
            height: 5,
            format: texture_format(8, 4, 4).unwrap(),
            levels: 1,
            pixels: vec![0; 60].into(),
        };
        let old = data.pixels.clone();
        let pixels = Arc::make_mut(&mut data.pixels);
        pixels[12] = 1;
        pixels[24] = 2;
        pixels[48] = 3;
        let regions = changed_rows(&data, Some(&old));
        assert_eq!(regions.len(), 2);
        assert_eq!(
            (
                regions[0].buffer_offset,
                regions[0].image_offset.y,
                regions[0].image_extent.height
            ),
            (12, 1, 2)
        );
        assert_eq!(
            (
                regions[1].buffer_offset,
                regions[1].image_offset.y,
                regions[1].image_extent.height
            ),
            (48, 4, 1)
        );
        assert!(changed_rows(&data, Some(&data.pixels)).is_empty());
        let full = changed_rows(&data, None);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].image_extent.height, 5);
    }
    #[test]
    fn malformed_texture_extent_and_typed_sampler_are_rejected_before_upload() {
        let mut b = TextureBinding {
            data: Arc::new(TextureData {
                shape: TextureShape::PLAIN,
                tiled: None,
                id: 1,
                allocation: 1,
                bounded: true,
                width: 3,
                height: 1,
                format: texture_format(8, 4, 0).unwrap(),
                levels: 1,
                pixels: vec![0; 12].into(),
            }),
            sampler: TextureSampler {
                compare: None,
                max_anisotropy: 0,
                linear: true,
                mag_linear: true,
                address: [0, 6, 2],
                border: 2,
                integer: false,
                max_level: 0,
                mip_linear: false,
            },
        };
        b.validate().unwrap();
        for ratio in [0, 1, 2, 4, 8, 16] {
            b.sampler.max_anisotropy = ratio;
            b.validate().unwrap();
        }
        for ratio in [3, 5, 32] {
            b.sampler.max_anisotropy = ratio;
            assert!(b.validate().is_err());
        }
        // The accepted threshold/bias gap never clamps an unsupported guest
        // ratio to the device limit or disables anisotropy to admit it.
        let mut gpu = crate::lifetime_tests::gpu();
        for enabled in [false, true] {
            for limit in [1., 2., 4., 7.5, 8., 16.] {
                let device = Arc::get_mut(&mut gpu.shared).unwrap();
                device.sampler_anisotropy = enabled;
                device.limits.max_sampler_anisotropy = limit;
                for ratio in [0, 2, 4, 8, 16] {
                    b.sampler.max_anisotropy = ratio;
                    let supported = ratio == 0 || (enabled && ratio as f32 <= limit);
                    assert_eq!(gpu.supports_anisotropy(ratio), supported);
                    if !supported {
                        assert_eq!(
                            gpu.texture_descriptors(
                                [std::slice::from_ref(&b), &[]],
                                [vk::DescriptorSetLayout::null(); 2],
                            )
                            .err()
                            .unwrap(),
                            "native sampler anisotropy device capability mismatch"
                        );
                    }
                }
            }
        }
        b.sampler.max_anisotropy = 0;
        Arc::make_mut(&mut b.data).pixels = vec![0; 11].into();
        assert!(b.validate().unwrap_err().contains("extent"));
        Arc::make_mut(&mut b.data).pixels = vec![0; 12].into();
        Arc::make_mut(&mut b.data).format = texture_format(8, 4, 4).unwrap();
        assert!(b.validate().unwrap_err().contains("sampler"));
        b.sampler.integer = true;
        assert!(
            b.validate().is_err(),
            "integer linear sampling is not Vulkan-valid"
        );
        b.sampler.linear = false;
        assert!(
            b.validate().is_err(),
            "integer magnification filtering is invalid"
        );
        b.sampler.mag_linear = false;
        b.validate().unwrap();
        b.sampler.max_anisotropy = 1;
        assert!(
            b.validate().is_err(),
            "integer anisotropic filtering is invalid"
        );
        b.sampler.max_anisotropy = 0;
        b.sampler.address[1] = 3;
        assert!(b.validate().is_err());
    }
    #[test]
    fn native_sample_copies_cropped_colour_without_upload_or_expansion_and_reuses_storage() {
        use crate::lifetime_tests::{events, Event};
        for swap_rb in [false, true] {
            let gpu = crate::lifetime_tests::gpu_with_native_images();
            let layout = opgpu_tiling::Layout::new(
                &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
                opgpu_tiling::Surface {
                    tile_index: 13,
                    element_bytes: 4,
                    pitch: 8,
                    height: 8,
                },
            )
            .unwrap();
            let mut source = TransferPlan::new(layout, 8, 8, 1).unwrap();
            source.swap_rb = swap_rb;
            let mut texture = binding(100, 1);
            let mut tokens = Vec::new();
            let mut last_image = None;
            gpu.textures.lock().unwrap().samplers.insert(
                texture.sampler,
                Arc::new(Sampler {
                    device: gpu.device.clone(),
                    handle: vk::Sampler::null(),
                }),
            );
            for version in 0..2 {
                let result = gpu.reserve_native_surface(&source, None).unwrap();
                tokens.push(result);
                let raw_image = gpu
                    .native_image(SurfaceSource::Native(result))
                    .unwrap()
                    .unwrap()
                    .0;
                let mut crop = source.clone();
                crop.width = 4;
                crop.height = 5;

                let data = Arc::make_mut(&mut texture.data);
                data.id = 100 + version;
                data.width = crop.width;
                data.height = crop.height;
                data.pixels = Arc::from([]);
                data.tiled = Some(TiledData {
                    native: true,
                    plan: crop,
                    bytes: data.pixels.clone(),
                    imported: None,
                    retained: Some((result, 0)),
                    lookup: Arc::from([]),
                });
                let bindings = [texture.clone()];
                let descriptors = gpu
                    .texture_descriptors([&bindings, &[]], [vk::DescriptorSetLayout::null(); 2])
                    .unwrap()
                    .unwrap();
                assert_eq!(gpu.phase_stats().fence_waits, version);
                assert_eq!(descriptors.retained_sources().collect::<Vec<_>>(), [result]);
                assert!(descriptors.images[0].gpu.is_none());
                assert_eq!(descriptors.images[0].staging.size, 0);
                assert_eq!(
                    descriptors.images[0].native.as_ref().unwrap().swap_rb,
                    swap_rb
                );
                if version == 0 {
                    let mapping = crate::lifetime_tests::view_components();
                    assert_eq!(
                        mapping.r,
                        if swap_rb {
                            vk::ComponentSwizzle::B
                        } else {
                            vk::ComponentSwizzle::IDENTITY
                        }
                    );
                    assert_eq!(
                        mapping.b,
                        if swap_rb {
                            vk::ComponentSwizzle::R
                        } else {
                            vk::ComponentSwizzle::IDENTITY
                        }
                    );
                    assert_eq!(mapping.g, vk::ComponentSwizzle::IDENTITY);
                    assert_eq!(mapping.a, vk::ComponentSwizzle::IDENTITY);
                }
                let image = descriptors.images[0].objects.image;
                if let Some(last) = last_image {
                    assert_eq!(last, image, "completed native sample reuses storage");
                }
                last_image = Some(image);
                gpu.commands(|d, cmd| unsafe {
                    descriptors.uploads(d, cmd, &mut HashSet::new());
                })
                .unwrap();
                assert!(events().contains(&Event::Object("native_copy", raw_image.as_raw())));
                let copies = crate::lifetime_tests::image_copies();
                let copy = copies.last().unwrap();
                assert_eq!(
                    (copy.extent.width, copy.extent.height, copy.extent.depth),
                    (4, 5, 1)
                );
                assert_eq!(
                    copy.src_subresource.aspect_mask,
                    vk::ImageAspectFlags::COLOR
                );
                assert_eq!(copy.src_offset, vk::Offset3D::default());
                assert_eq!(copy.dst_offset, vk::Offset3D::default());
                assert_eq!(gpu.surface_stats().detiles, 0);
                assert_eq!(gpu.surface_stats().tiles, 0);
                assert_eq!(gpu.texture_stats().uploaded_bytes, 0);
                descriptors.completed();
                drop(descriptors);
            }
            assert_eq!(gpu.texture_stats().native_samples, 2);
            assert_eq!(gpu.texture_stats().images_created, 1);
            assert_eq!(gpu.texture_stats().images_updated, 1);
            for token in tokens {
                gpu.discard_surface(token);
            }
            gpu.destroy_resource_pools();
        }
    }

    #[test]
    fn native_sample_binding_rejects_offset_or_unproved_format() {
        let gpu = crate::lifetime_tests::gpu_with_native_images();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 13,
                element_bytes: 4,
                pitch: 8,
                height: 8,
            },
        )
        .unwrap();
        let plan = TransferPlan::new(layout, 1, 1, 1).unwrap();
        let result = gpu.reserve_native_surface(&plan, None).unwrap();
        let mut b = binding(200, 1);
        let data = Arc::make_mut(&mut b.data);
        data.pixels = Arc::from([]);
        let mut plan = plan;
        data.tiled = Some(TiledData {
            native: true,
            plan,
            bytes: data.pixels.clone(),
            imported: None,
            retained: Some((result, 4)),
            lookup: Arc::from([]),
        });
        assert_eq!(
            gpu.texture_descriptors([&[b.clone()], &[]], [vk::DescriptorSetLayout::null(); 2])
                .err()
                .unwrap(),
            "native texture offset"
        );
        let data = Arc::make_mut(&mut b.data);
        data.tiled.as_mut().unwrap().retained = Some((result, 0));
        data.format = texture_format(8, 4, 0).unwrap();
        b.sampler.integer = false;
        assert_eq!(
            gpu.texture_descriptors([&[b], &[]], [vk::DescriptorSetLayout::null(); 2])
                .err()
                .unwrap(),
            "native texture plan mismatch"
        );
        assert_eq!(gpu.texture_stats().native_samples, 0);
        gpu.discard_surface(result);
        gpu.destroy_resource_pools();
    }
}
