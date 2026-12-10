// SPDX-License-Identifier: BSD-2-Clause
//! Host-decoded textures (S35 port batches 4a-4c): BC1..BC7 and 2_10_10_10
//! UNORM. The guest bytes are detiled level by level, block rows unchanged,
//! into one native Vulkan image with the T#'s whole mip chain. Nothing is
//! decoded or converted on the CPU, and there is no software fallback: a host
//! without the format refuses by name (`NativeReason::HostFormat`).
//!
//! Identity is the same as for the other native snapshots: context, exact T#
//! words and host format, plus the physical spans and backing generations of
//! the entire chain (every level, not just mip zero).
//!
//! Arrays, cubes, volumes and views based past level 0 (S35 port batch 5) use
//! the same packed snapshot (`get_packed`) for every format: the view's levels
//! `BASE_LEVEL..=LAST_LEVEL` and slices `BASE_ARRAY..=LAST_ARRAY` (a volume:
//! every slice of the level) are detiled into one native image of the view's
//! type, and `plan_shaped` binds it for the hardware route of gcn-spirv
//! `image/shaped.rs`.
use super::*;
use opgpu_gcn::decode::Instruction;
use opgpu_gcn_spirv::image::{host_sampler_levels, view_shape, Sampler, ViewDim};
use opgpu_vulkan::{TextureSampler, TextureShape, TextureView};

type Snapshots = HashMap<(Vec<u32>, i32), Result<Arc<TextureData>, NativeReason>>;

impl Cache {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan_host(
        &mut self,
        i: &Instruction,
        r: &Resource,
        s: Option<&Sampler>,
        (maps, backing, ctx): (&Mappings, &impl Backing, u32),
        supported: &impl Fn(i32, bool, u32, u32) -> bool,
        snapshots: &mut Snapshots,
        bindings: &mut Vec<TextureBinding>,
    ) -> Result<(u32, SampleType), NativeReason> {
        native_format_reason(i, r, s)?;
        let t = r.descriptor();
        let format = opgpu_vulkan::host_texture_format(t.data_format(), t.num_format())
            .ok_or(NativeReason::VulkanFormat)?;
        let words = s.map_or([0; 4], |s| s.words());
        let modes =
            opgpu_gcn::interp::texture::Sampler::decode_native(words).expect("admitted sampler");
        let max_anisotropy =
            opgpu_gcn::interp::texture::Sampler::anisotropy(words).expect("admitted sampler");
        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
        let linear = modes.xy.contains(&1);
        if !supported(format, linear || max_anisotropy != 0, t.width(), height) {
            return Err(NativeReason::HostFormat);
        }
        let (max_level, mip_linear) = host_sampler_levels(r, s);
        let sampler = TextureSampler {
            compare: None,
            max_anisotropy,
            linear: modes.xy[1] == 1,
            mag_linear: modes.xy[0] == 1,
            // route_reason admitted only 0/1/2/6 on the used dimensions.
            address: [
                modes.clamp[0],
                if t.rsrc_type() == 8 { 2 } else { modes.clamp[1] },
                2,
            ],
            border: modes.border,
            integer: false,
            max_level,
            // Ordinary routes select levels in the shader (explicit LOD, GCN
            // weights); only anisotropic routes let the sampler blend levels.
            mip_linear: (max_anisotropy != 0
                || i.name().split('_').any(|p| matches!(p, "d" | "cd" | "cl")))
                && mip_linear,
        };
        let key = (r.words().to_vec(), format);
        let data = if let Some(result) = snapshots.get(&key) {
            if result.is_ok() {
                self.stats.snapshot_hits += 1;
                self.stats.hits += 1;
            }
            result.clone()?
        } else {
            let result = self.get_packed(maps, backing, ctx, r, format);
            snapshots.insert(key, result.clone());
            result?
        };
        let slot = if let Some(slot) = bindings
            .iter()
            .position(|b| b.data.id == data.id && b.sampler == sampler)
        {
            slot
        } else {
            if bindings.len() >= 16 {
                return Err(NativeReason::DescriptorLimit);
            }
            bindings.push(TextureBinding { data, sampler });
            bindings.len() - 1
        };
        Ok((slot as u32, SampleType::NativeFloat))
    }

    /// Anisotropic sample of a plain 1D/2D mip chain in an unpacked format (S35
    /// ln25, docs/research/s35-aniso-route.md). The single-level anisotropic
    /// route's contract, extended to the chain: every level is converted
    /// exactly into RGBA32F, and the host sampler filters it with the guest
    /// ratio and the level range of `host_sampler_levels`, as the host-format
    /// route does for BCn chains. `native_format_reason` has admitted the
    /// instruction and sampler (gcn-spirv native.rs). No compact fallback: a
    /// chain over the budget reports `TextureBudget`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan_anisotropic_chain(
        &mut self,
        r: &Resource,
        s: &Sampler,
        (maps, backing, ctx): (&Mappings, &impl Backing, u32),
        supported: &impl Fn(i32, bool, u32, u32) -> bool,
        snapshots: &mut Snapshots,
        bindings: &mut Vec<TextureBinding>,
    ) -> Result<(u32, SampleType), NativeReason> {
        let t = r.descriptor();
        let words = s.words();
        let modes =
            opgpu_gcn::interp::texture::Sampler::decode_native(words).expect("admitted sampler");
        let max_anisotropy =
            opgpu_gcn::interp::texture::Sampler::anisotropy(words).expect("admitted sampler");
        let (max_level, mip_linear) = host_sampler_levels(r, Some(s));
        let format = opgpu_vulkan::texture_format(32, 4, 7).ok_or(NativeReason::VulkanFormat)?;
        let height = if t.rsrc_type() == 8 { 1 } else { t.height() };
        if !supported(
            format,
            modes.xy.contains(&1) || mip_linear,
            t.width(),
            height,
        ) {
            return Err(NativeReason::DeviceCapability);
        }
        let sampler = TextureSampler {
            compare: None,
            max_anisotropy,
            linear: modes.xy[1] == 1,
            mag_linear: modes.xy[0] == 1,
            // native_format_reason admitted only 0/1/2/6 on the used dimensions.
            address: [
                modes.clamp[0],
                if t.rsrc_type() == 8 {
                    2
                } else {
                    modes.clamp[1]
                },
                2,
            ],
            border: modes.border,
            integer: false,
            max_level,
            mip_linear,
        };
        let key = (chain_words(r), format);
        let data = if let Some(result) = snapshots.get(&key) {
            if result.is_ok() {
                self.stats.snapshot_hits += 1;
                self.stats.hits += 1;
            }
            result.clone()?
        } else {
            let result = self.get_packed_as(maps, backing, ctx, r, format, true);
            snapshots.insert(key, result.clone());
            result?
        };
        let slot = if let Some(slot) = bindings
            .iter()
            .position(|b| b.data.id == data.id && b.sampler == sampler)
        {
            slot
        } else {
            if bindings.len() >= 16 {
                return Err(NativeReason::DescriptorLimit);
            }
            bindings.push(TextureBinding { data, sampler });
            bindings.len() - 1
        };
        Ok((slot as u32, SampleType::NativeFloat))
    }

    /// Scalar float comparison gathers bind a real depth image, never a colour
    /// image used with a comparison sampler. Snapshot/cache ownership is shared.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan_depth_sampling(
        &mut self,
        i: &Instruction,
        r: &Resource,
        s: &opgpu_gcn_spirv::image::Sampler,
        (maps, backing, ctx): (&Mappings, &impl Backing, u32),
        supported: &impl Fn(i32, bool, u32, u32) -> bool,
        snapshots: &mut Snapshots,
        bindings: &mut Vec<TextureBinding>,
    ) -> Result<(u32, SampleType), NativeReason> {
        // Vulkan's public format number, D32_SFLOAT (vk.xml).
        const D32: i32 = 126;
        let t = r.descriptor();
        let modes = opgpu_gcn::interp::texture::Sampler::decode_native(s.words()).unwrap();
        let linear = !i.name().starts_with("image_gather4") && modes.xy.contains(&1);
        if !supported(D32, linear, t.width(), t.height()) {
            return Err(NativeReason::DeviceCapability);
        }
        let sampler = TextureSampler {
            compare: Some(modes.compare),
            max_anisotropy: 0,
            linear: !i.name().starts_with("image_gather4") && modes.xy[1] == 1,
            mag_linear: !i.name().starts_with("image_gather4") && modes.xy[0] == 1,
            address: [modes.clamp[0], modes.clamp[1], 2],
            border: modes.border,
            integer: false,
            max_level: 0,
            mip_linear: false,
        };
        let key = (r.words().to_vec(), D32);
        let data = if let Some(result) = snapshots.get(&key) {
            result.clone()?
        } else {
            let result = self.get_packed(maps, backing, ctx, r, D32);
            snapshots.insert(key, result.clone());
            result?
        };
        // Preserve the established native float-special refusal rather than
        // asking a depth texture unit to canonicalize NaNs or denormals.
        if data.pixels.chunks_exact(4).any(|p| {
            let v = u32::from_le_bytes(p.try_into().unwrap()) & 0x7fff_ffff;
            v >= 0x7f80_0000 || (v != 0 && v < 0x0080_0000)
        }) {
            return Err(NativeReason::FloatSpecial);
        }
        let slot = if let Some(slot) = bindings
            .iter()
            .position(|b| b.data.id == data.id && b.sampler == sampler)
        {
            slot
        } else {
            if bindings.len() >= 16 {
                return Err(NativeReason::DescriptorLimit);
            }
            bindings.push(TextureBinding { data, sampler });
            bindings.len() - 1
        };
        Ok((slot as u32, SampleType::NativeDepth))
    }

    /// Shaped T#s (gcn-spirv `Resource::shaped`) of any format: one binding per
    /// site with the view's native image; no other route exists for them.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan_shaped(
        &mut self,
        i: &Instruction,
        r: &Resource,
        s: Option<&Sampler>,
        (maps, backing, ctx): (&Mappings, &impl Backing, u32),
        supported: &impl Fn(i32, bool, u32, u32) -> bool,
        gpu: Option<&opgpu_vulkan::Vk>,
        snapshots: &mut Snapshots,
        bindings: &mut Vec<TextureBinding>,
    ) -> Result<(u32, SampleType), NativeReason> {
        let format = native_format_reason(i, r, s)?;
        let t = r.descriptor();
        let load = s.is_none();
        let view = view_shape(r);
        let number = t.num_format();
        // A 16-bit depth cube compare binds a D16 view with a comparison sampler
        // (gcn-spirv shaped.rs `depth16_cube_compare`, ADR-019 amendment 2026-12-10).
        let depth = !load && opgpu_gcn_spirv::image::depth16_cube_compare(i, r);
        // Vulkan's public format number, D16_UNORM (vk.xml).
        const D16: i32 = 124;
        let vk_format = if depth {
            Some(D16)
        } else if r.host_format().is_some() {
            opgpu_vulkan::host_texture_format(t.data_format(), number)
        } else if load {
            // Loads read the raw element bits (shaped.rs converts them exactly).
            opgpu_vulkan::texture_format(format.bits, format.components, 4)
        } else {
            opgpu_vulkan::texture_format(format.bits, format.components, number)
        }
        .ok_or(NativeReason::VulkanFormat)?;
        let integer = load || (r.host_format().is_none() && matches!(number, 4 | 5));
        let (linear, address) = match s {
            None => (false, [2; 3]),
            Some(s) => {
                let w = s.words();
                let modes = opgpu_gcn::interp::texture::Sampler::decode_native(w)
                    .expect("admitted sampler");
                let ty = t.rsrc_type();
                let address = match view.dim {
                    // Vulkan cube sampling ignores address modes (route_reason
                    // admitted CLAMP_LAST_TEXEL only).
                    ViewDim::Cube | ViewDim::CubeArray => [2; 3],
                    _ => [
                        modes.clamp[0],
                        if matches!(ty, 8 | 12) { 2 } else { modes.clamp[1] },
                        // CLAMP_Z (S# word 0 bits 8:6) for volumes only.
                        if ty == 10 { w[0] >> 6 & 7 } else { 2 },
                    ],
                };
                (modes.xy[0] == 1, address)
            }
        };
        let shape = TextureShape {
            view: match view.dim {
                ViewDim::D2 => TextureView::D2,
                ViewDim::D2Array => TextureView::D2Array,
                ViewDim::Cube => TextureView::Cube,
                ViewDim::CubeArray => TextureView::CubeArray,
                ViewDim::D3 => TextureView::D3,
            },
            layers: view.layers,
            depth: view.depth,
        };
        if !supported(vk_format, linear, view.width, view.height)
            || gpu.is_some_and(|g| !g.supports_shape(shape, view.width, view.height))
        {
            return Err(if r.host_format().is_some() {
                NativeReason::HostFormat
            } else {
                NativeReason::DeviceCapability
            });
        }
        let sampler = TextureSampler {
            compare: s.filter(|_| depth).map(|s| {
                opgpu_gcn::interp::texture::Sampler::decode_native(s.words())
                    .expect("admitted sampler")
                    .compare
            }),
            // The guest ratio cap with an explicit level (ADR-019 amendment
            // 2026-12-10; shaped.rs route_reason admits no other anisotropic form).
            max_anisotropy: s.map_or(0, |s| {
                opgpu_gcn::interp::texture::Sampler::anisotropy(s.words())
                    .expect("admitted sampler")
            }),
            linear,
            mag_linear: linear,
            address,
            border: s.map_or(0, |s| {
                opgpu_gcn::interp::texture::Sampler::decode_native(s.words())
                    .expect("admitted sampler")
                    .border
            }),
            integer,
            // The shader selects every level with an explicit LOD.
            max_level: view.levels - 1,
            mip_linear: false,
        };
        let key = (r.words().to_vec(), vk_format);
        let data = if let Some(result) = snapshots.get(&key) {
            if result.is_ok() {
                self.stats.snapshot_hits += 1;
                self.stats.hits += 1;
            }
            result.clone()?
        } else {
            let result = self.get_packed(maps, backing, ctx, r, vk_format);
            snapshots.insert(key, result.clone());
            result?
        };
        let slot = if let Some(slot) = bindings
            .iter()
            .position(|b| b.data.id == data.id && b.sampler == sampler)
        {
            slot
        } else {
            if bindings.len() >= 16 {
                return Err(NativeReason::DescriptorLimit);
            }
            bindings.push(TextureBinding { data, sampler });
            bindings.len() - 1
        };
        Ok((
            slot as u32,
            if load {
                SampleType::Raw
            } else if depth {
                SampleType::NativeDepth
            } else if r.host_format().is_some() {
                SampleType::NativeFloat
            } else {
                match number {
                    4 => SampleType::NativeUint,
                    5 => SampleType::NativeSint,
                    _ => SampleType::NativeFloat,
                }
            },
        ))
    }

    /// Packed snapshot of the T#'s view: levels `BASE_LEVEL..=LAST_LEVEL`, each
    /// with the view's layers (or a volume level's slices), tightly packed.
    /// A plain T# at BASE_LEVEL 0 (the host formats' case) is its whole chain.
    pub(super) fn get_packed(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
    ) -> Result<Arc<TextureData>, NativeReason> {
        self.get_packed_as(maps, backing, ctx, r, format, false)
    }

    /// `get_packed`, or with `expand` the same chain with every guest element
    /// converted exactly (GCN `texture::component`, the single-level expanded
    /// route's conversion) into RGBA32F `format`: missing components zero,
    /// missing alpha one. Visible float NaN/infinity/denormal values refuse
    /// (`FloatSpecial`), as for the single-level expansion. An expanded chain
    /// has its own cache key (`chain_words`).
    fn get_packed_as(
        &mut self,
        maps: &Mappings,
        backing: &impl Backing,
        ctx: u32,
        r: &Resource,
        format: i32,
        expand: bool,
    ) -> Result<Arc<TextureData>, NativeReason> {
        self.clock += 1;
        let used = self.clock;
        let started = std::time::Instant::now();
        let surface = r.surface();
        let view = view_shape(r);
        let shape = TextureShape {
            view: match view.dim {
                ViewDim::D2 => TextureView::D2,
                ViewDim::D2Array => TextureView::D2Array,
                ViewDim::Cube => TextureView::Cube,
                ViewDim::CubeArray => TextureView::CubeArray,
                ViewDim::D3 => TextureView::D3,
            },
            layers: view.layers,
            depth: view.depth,
        };
        let levels = view.levels;
        // Snapshot texel size is independent of the Vulkan upload route. A
        // single-mip BASE_LEVEL view is plain and uses the ordinary row upload.
        let (bits, components) = r.component_layout();
        let element = if expand {
            // The guest element, detiled unchanged before the conversion.
            opgpu_vulkan::texture_format(bits, components, 4).ok_or(NativeReason::VulkanFormat)?
        } else {
            format
        };
        let block = opgpu_vulkan::texture_layout(element).ok_or(NativeReason::VulkanFormat)?;
        let out_block = opgpu_vulkan::texture_layout(format).ok_or(NativeReason::VulkanFormat)?;
        let height = view.height;
        let size = usize::try_from(surface.bytes).map_err(|_| NativeReason::TextureExtent)?;
        let packed_with = |block| -> usize {
            (0..levels)
                .map(|l| opgpu_vulkan::packed_level_bytes(block, view.width, height, shape, l))
                .sum()
        };
        let packed = packed_with(block);
        let output = packed_with(out_block);
        if size > MAX_NATIVE_TEXTURE_BYTES
            || packed > MAX_NATIVE_TEXTURE_BYTES
            || output > MAX_NATIVE_TEXTURE_BYTES
        {
            return Err(NativeReason::TextureBudget);
        }
        let segments = maps
            .read_segments(ctx, surface.base, size)
            .map_err(|_| NativeReason::PartialMapping)?;
        let spans = segments
            .into_iter()
            .map(|(id, off, n)| backing.generation(id, off, n).map(|v| (id, off, n, v)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| NativeReason::BackingGeneration)?;
        let key = (
            ctx,
            if expand {
                chain_words(r)
            } else {
                r.words().to_vec()
            },
            format,
        );
        let entry = self.entries.remove(&key);
        if entry.as_ref().is_some_and(|e| e.unchanged(&spans)) {
            let mut entry = entry.unwrap();
            entry.used = used;
            let data = entry.data.clone();
            self.stats.identity_hits += u64::from(entry.demoted);
            self.entries.insert(key, entry);
            self.stats.hits += 1;
            self.stats.generation_hits += 1;
            self.stats.refresh_us += started.elapsed().as_micros() as u64;
            return Ok(data);
        }
        let why = Entry::refresh_reason(entry.as_ref());
        let mut raw = vec![0u8; size];
        let mut changed = entry.is_none();
        for (at, bytes) in raw.chunks_mut(4096).enumerate() {
            maps.read_changed(backing, ctx, surface.base + (at * 4096) as u64, bytes)
                .map_err(|_| NativeReason::PartialMapping)?;
            self.stats.checked_bytes += bytes.len() as u64;
        }
        if let Some(old) = &entry {
            // A demoted entry kept no bytes to compare: refresh in full.
            changed = old.demoted || old.raw != raw;
        }
        self.stats.refresh_us += started.elapsed().as_micros() as u64;
        if !changed {
            // Same bytes under new spans or untracked generations: keep the version.
            let mut old = entry.unwrap();
            old.used = used;
            old.spans = spans;
            let data = old.data.clone();
            self.entries.insert(key, old);
            self.stats.hits += 1;
            return Ok(data);
        }
        let tiling = std::time::Instant::now();
        let mut pixels = Vec::with_capacity(packed);
        let mut scratch = Vec::new();
        for level in 0..levels {
            let l = &surface.levels[(view.base_level + level) as usize];
            let w = (view.width >> level).max(1).div_ceil(block.0);
            let h = (height >> level).max(1).div_ceil(block.0);
            // Guest slices first..first + count of this level (resource.rs
            // admitted LAST_ARRAY below every level's slice count).
            let (first, count) = (view.first_layer, shape.layers * shape.level_depth(level));
            let start = usize::try_from(l.offset).map_err(|_| NativeReason::TextureExtent)?;
            let end = start
                .checked_add(usize::try_from(l.size).map_err(|_| NativeReason::TextureExtent)?)
                .filter(|&end| end <= raw.len())
                .ok_or(NativeReason::TextureExtent)?;
            let slice = w as usize * h as usize * block.1 as usize;
            let at = pixels.len();
            pixels.resize(at + slice * count as usize, 0);
            if first == 0 {
                l.layout
                    .detile(&raw[start..end], w, h, count, &mut pixels[at..])
                    .map_err(|_| NativeReason::TilingLayout)?;
            } else {
                // Layout::detile starts at slice zero: detile through the
                // view's last slice and keep the view's range.
                scratch.clear();
                scratch.resize(slice * (first + count) as usize, 0);
                l.layout
                    .detile(&raw[start..end], w, h, first + count, &mut scratch)
                    .map_err(|_| NativeReason::TilingLayout)?;
                pixels[at..].copy_from_slice(&scratch[slice * first as usize..]);
            }
        }
        debug_assert_eq!(pixels.len(), packed);
        self.stats.bytes_detiled += pixels.len() as u64;
        if expand {
            pixels = expand_elements(&pixels, bits, components, r.descriptor().num_format())?;
            debug_assert_eq!(pixels.len(), output);
            self.stats.converted_bytes += pixels.len() as u64;
        }
        self.stats.tiling_us += tiling.elapsed().as_micros() as u64;
        let id = NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed);
        let data = Arc::new(TextureData {
            id,
            allocation: entry.as_ref().map_or(id, |e| e.data.allocation),
            // Only the host formats claim bounded components; shaped native
            // formats take the hardware route, where the flag is unused.
            bounded: opgpu_vulkan::host_layout(format).is_some(),
            width: view.width,
            height,
            format,
            levels,
            pixels: pixels.into(),
            tiled: None,
            shape,
        });
        self.make_room(raw.len() + data.pixels.len());
        self.stats.detiles += 1;
        self.note_refresh(r, format, levels, why, data.pixels.len());
        self.entries.insert(
            key,
            Entry {
                used,
                spans,
                raw,
                linear: Vec::new(),
                data: data.clone(),
                demoted: false,
            },
        );
        Ok(data)
    }
}

/// Cache and per-draw snapshot key of an expanded anisotropic chain: the T#
/// words plus a word no T# has (a T# is four or eight words), so the chain never
/// aliases the single-level expanded snapshot of the same T# and format.
fn chain_words(r: &Resource) -> Vec<u32> {
    let mut words = r.words().to_vec();
    words.push(u32::MAX);
    words
}

/// Exact conversion of packed guest elements into RGBA32F texels, as the
/// single-level expansion in `get_imported_inner` converts each texel.
fn expand_elements(
    source: &[u8],
    bits: u32,
    components: u32,
    number: u32,
) -> Result<Vec<u8>, NativeReason> {
    let width = bits as usize / 8;
    let element = width * components as usize;
    let lookup = converted_lookup(bits, number);
    let mut out = Vec::with_capacity(source.len() / element * 16);
    for source in source.chunks_exact(element) {
        let mut texel = [0, 0, 0, 1f32.to_bits()];
        for (k, value) in texel.iter_mut().enumerate().take(components as usize) {
            let mut raw = [0; 4];
            raw[..width].copy_from_slice(&source[k * width..(k + 1) * width]);
            let raw = u32::from_le_bytes(raw);
            if number == 7 {
                let (exp, mant, mask) = if bits == 16 {
                    (raw & 0x7c00, raw & 0x3ff, 0x7c00)
                } else {
                    (raw & 0x7f80_0000, raw & 0x7f_ffff, 0x7f80_0000)
                };
                if exp == mask || (exp == 0 && mant != 0) {
                    return Err(NativeReason::FloatSpecial);
                }
            }
            *value = match lookup {
                Some(table) => table[raw as usize],
                None => opgpu_gcn::interp::texture::component(raw, bits, number as u8)
                    .map_err(|_| NativeReason::Conversion)?,
            };
        }
        for value in texel {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(out)
}
