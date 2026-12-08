// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Sampler-less compute image access (S35 batch 7): IMAGE_LOAD, IMAGE_LOAD_MIP,
//! IMAGE_STORE and IMAGE_STORE_MIP for the CPU wave interpreter. The texture unit is
//! modelled per lane: the T# is admitted here, the texel address comes from the
//! AddrLib-checked `opgpu-surface` layout, and every byte goes through the compute
//! [`Transaction`], so MAP/permission checks, store forwarding, the dirty budget and
//! the all-or-nothing commit/undo are the buffer path's. Nothing here runs for draws.
//!
//! Rules (AMD Sea Islands ISA 2013, chapter 8.2; see docs/research/s35-storage-images.md):
//! * No-sampler address VGPRs are unsigned integers (8.2.2, table 8.8): x, y, then
//!   the slice when DA is set, then the mip id for `_mip`. DA=0 sends no slice: a
//!   layered view uses index zero; indices for non-layered views are ignored (8.2.5).
//! * The slice is view-relative: BASE_ARRAY is added (Mesa ac_descriptors.c programs
//!   BASE_ARRAY=first view layer, LAST_ARRAY=last, with view-relative shader layers).
//! * DMASK selects consecutive data VGPRs. Loads apply DST_SEL to the canonical RGBA
//!   (missing format components read 0, alpha 1). Stores write the whole element;
//!   components DMASK omits are zero (8.2.4, table 8.7).
//! * Out of range (x, y, slice or mip outside the view): loads return zero, stores are
//!   dropped (ASSUMED: RADV exposes robustImageAccess on GFX7 with no shader-side
//!   bounds code, so the TA bounds-checks unsampled accesses).
//! * GLC/SLC only steer caches. Waves run serialized and later accesses already see
//!   earlier stores of the dispatch, which is at least as coherent as either setting.
use crate::compute::Transaction;
use crate::Backing;
use opgpu_drawstate::descriptor::ImageRsrc;
use opgpu_gcn::{
    cfg::Program,
    decode::Body,
    interp::{texture, ImageRequest, Images, Memory},
};
use opgpu_surface::{mip, resolve, Level, Shape};
use opgpu_tiling::{RowSize, Tables};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// Distinct T# values one dispatch may admit before the dispatch faults.
const MAX_DESCRIPTORS: usize = 64;

/// How an element's bytes become register values and back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codec {
    /// `bits`-wide components in R, G, B, A order from the lowest address.
    Unpacked {
        bits: u32,
        components: u32,
        nfmt: u8,
    },
    /// `10_11_11` FLOAT: R11 in bits 0-10, G11 in 11-21, B10 in 22-31 (Mesa
    /// ac_formats.c maps PIPE_FORMAT_R11G11B10_FLOAT to IMG_DATA_FORMAT_10_11_11).
    Float10_11_11,
}

impl Codec {
    fn components(self) -> usize {
        match self {
            Codec::Unpacked { components, .. } => components as usize,
            Codec::Float10_11_11 => 3,
        }
    }
    fn integer(self) -> bool {
        matches!(self, Codec::Unpacked { nfmt: 4 | 5, .. })
    }
}

/// One admitted storage view.
#[derive(Debug)]
struct View {
    base: u64,
    width: u32,
    height: u32,
    one_d: bool,
    layered: bool,
    base_array: u32,
    last_array: u32,
    levels: Vec<Level>,
    element: usize,
    codec: Codec,
    sel: [u32; 4],
    /// For each stored component, the shader component DST_SEL routes to it;
    /// `None` when DST_SEL is not a permutation of the stored components.
    store_from: Option<[usize; 4]>,
}

fn admit(raw: [u32; 8], r128: bool) -> Result<View, &'static str> {
    let mut t = ImageRsrc(raw);
    let (one_d, layered) = match t.rsrc_type() {
        8 => (true, false),
        9 => (false, false),
        13 => (false, true),
        12 => return Err("compute 1D-array images are unsupported (batch 5)"),
        10 => return Err("compute 3D images are unsupported (batch 5)"),
        11 => return Err("compute cube images are unsupported (batch 5)"),
        14 | 15 => return Err("compute MSAA images are unsupported"),
        _ => return Err("compute image TYPE is not an image"),
    };
    if r128 && layered {
        return Err("compute R128 T# cannot describe an array (ISA table 8.11)");
    }
    if one_d && t.height() != 1 {
        return Err("compute 1D image HEIGHT must be one");
    }
    if raw[2] >> 31 != 0 || raw[3] & (1 << 27) != 0 {
        return Err("compute image INTERLACED/ATC");
    }
    if raw[6] & (1 << 20) != 0 {
        return Err("compute image LOD_HDW_CNT_EN");
    }
    if t.base_level() != 0 {
        return Err("compute image nonzero BASE_LEVEL");
    }
    if t.last_level() > t.width().max(t.height()).ilog2() {
        return Err("compute image LAST_LEVEL exceeds the dimension's mip chain");
    }
    let nfmt = t.num_format();
    let codec = match (t.data_format(), nfmt) {
        (6, 7) => Codec::Float10_11_11,
        (6 | 7 | 8 | 9 | 15..=19, _) => {
            return Err("compute image packed DATA_FORMAT/NUM_FORMAT is unsupported")
        }
        (d, _) => {
            let (bits, components) = match d {
                1 => (8, 1),
                2 => (16, 1),
                3 => (8, 2),
                4 => (32, 1),
                5 => (16, 2),
                10 => (8, 4),
                11 => (32, 2),
                12 => (16, 4),
                14 => (32, 4),
                13 => return Err("compute image 96-bit DATA_FORMAT is unsupported"),
                _ => return Err("compute image compressed or invalid DATA_FORMAT"),
            };
            // The sampled path's admission: sRGB and wider tables stay refused.
            if nfmt > 7 || (bits == 8 && nfmt == 7) || (bits == 32 && !matches!(nfmt, 4 | 5 | 7)) {
                return Err("compute image NUM_FORMAT at this component width");
            }
            Codec::Unpacked {
                bits,
                components,
                nfmt: nfmt as u8,
            }
        }
    };
    let sel = t.dst_sel();
    if sel.iter().any(|s| matches!(s, 2 | 3)) {
        return Err("compute image reserved DST_SEL");
    }
    let tables = Tables::liverpool(RowSize::Kib2);
    if r128 {
        // No PITCH: admit only when WIDTH is already the AddrLib pitch (as the
        // sampled path does). The upper words are zero: one slice, BASE/LAST 0.
        let element = opgpu_surface::format::image_element(t.data_format())
            .map_err(|_| "compute image element")?;
        let levels = mip::chain(
            &tables,
            &mip::ChainInput {
                tile_index: t.tiling_index() as u8,
                element,
                base_pitch: t.width(),
                height: t.height(),
                shape: Shape::Array(1),
                levels: t.last_level() + 1,
                pow2_pad: t.pow2_pad(),
            },
        )
        .map_err(|_| "compute R128 image mip chain")?;
        if levels[0].pitch != t.width() {
            return Err("compute R128 implicit pitch requires an already aligned WIDTH");
        }
        t.0[4] = (t.width() - 1) << 13;
    }
    if t.width() > t.pitch() {
        return Err("compute image WIDTH exceeds PITCH");
    }
    if t.base_array() > t.last_array() || t.last_array() >= t.depth() {
        return Err("compute image BASE_ARRAY/LAST_ARRAY outside DEPTH");
    }
    let surface = resolve::image(&tables, &t).map_err(|r| r.reason())?;
    // ImageRsrc::base drops the L2 memory type (word1[7:6]); a nonzero
    // word1[5:0] is an address at or above 2^40 and stays refused.
    if surface.range().end > 1 << 40 {
        return Err("compute image range exceeds the 40-bit guest VA space");
    }
    if surface.levels.iter().any(|l| l.slices <= t.last_array()) {
        return Err("compute image level holds fewer slices than LAST_ARRAY");
    }
    let components = codec.components();
    let mut store_from = Some([0; 4]);
    for (j, from) in store_from
        .as_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
        .take(components)
    {
        let sources: Vec<_> = (0..4).filter(|&i| sel[i] == 4 + j as u32).collect();
        if let [i] = sources[..] {
            *from = i;
        } else {
            store_from = None;
            break;
        }
    }
    Ok(View {
        base: surface.base,
        width: t.width(),
        height: t.height(),
        one_d,
        layered,
        base_array: t.base_array(),
        last_array: t.last_array(),
        element: surface.format.element.bytes as usize,
        levels: surface.levels,
        codec,
        sel,
        store_from,
    })
}

impl View {
    /// Address words this view reads from the request's span (bit k = word k):
    /// x, then y for a 2D view, the DA slice word only for a layered view (a
    /// non-array T# ignores it, ISA 8.2.5), then the mip id. The span's layout
    /// is the instruction's; only which words are consumed follows the T#.
    fn read_words(&self, q: &ImageRequest) -> u8 {
        let dims = if self.one_d { 1 } else { 2 };
        let mut read = (1u8 << dims) - 1;
        if self.layered && q.da {
            read |= 1 << dims;
        }
        if q.name.ends_with("_mip") {
            read |= 1 << (dims + usize::from(q.da));
        }
        read
    }

    /// Guest VA of the addressed element, or None when it is outside the view.
    fn texel(&self, q: &ImageRequest) -> Result<Option<u64>, &'static str> {
        let dims = if self.one_d { 1 } else { 2 };
        let mip = q.name.ends_with("_mip");
        // The interpreter sends table 8.8's span for this T#; anything else is a bug.
        let expected = dims + usize::from(q.da) + usize::from(mip);
        if q.addr.len() != expected {
            return Err("compute image address span");
        }
        let level = if mip { *q.addr.last().unwrap() } else { 0 };
        let x = q.addr[0];
        let y = if self.one_d { 0 } else { q.addr[1] };
        let relative = if self.layered && q.da {
            q.addr[dims]
        } else {
            0
        };
        let Some(l) = self.levels.get(level as usize) else {
            return Ok(None);
        };
        if x >= (self.width >> level).max(1) || y >= (self.height >> level).max(1) {
            return Ok(None);
        }
        let Some(slice) = self
            .base_array
            .checked_add(relative)
            .filter(|s| *s <= self.last_array)
        else {
            return Ok(None);
        };
        Ok(Some(self.base + l.offset + l.layout.offset(x, y, slice)))
    }

    fn one(&self) -> u32 {
        if self.codec.integer() {
            1
        } else {
            1f32.to_bits()
        }
    }

    /// Canonical RGBA register values of an element (8.2.4 "Reads").
    fn decode(&self, bytes: &[u8]) -> Result<[u32; 4], &'static str> {
        let mut out = [0, 0, 0, self.one()];
        match self.codec {
            Codec::Unpacked {
                bits,
                components,
                nfmt,
            } => {
                let n = bits as usize / 8;
                for (c, v) in out.iter_mut().enumerate().take(components as usize) {
                    let mut raw = [0; 4];
                    raw[..n].copy_from_slice(&bytes[c * n..c * n + n]);
                    *v = texture::component(u32::from_le_bytes(raw), bits, nfmt)?;
                }
            }
            Codec::Float10_11_11 => {
                let w = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                out[0] = from_ufloat(w & 0x7ff, 6);
                out[1] = from_ufloat((w >> 11) & 0x7ff, 6);
                out[2] = from_ufloat(w >> 22, 5);
            }
        }
        Ok(out)
    }

    /// Element bytes for a store of shader components `rgba` (already DMASK-expanded).
    fn encode(&self, rgba: [u32; 4], out: &mut [u8]) -> Result<(), &'static str> {
        let from = self
            .store_from
            .ok_or("compute image store DST_SEL is not a permutation of the stored components")?;
        match self.codec {
            Codec::Unpacked {
                bits,
                components,
                nfmt,
            } => {
                let n = bits as usize / 8;
                for c in 0..components as usize {
                    let raw = texture::store_component(rgba[from[c]], bits, nfmt)?;
                    out[c * n..c * n + n].copy_from_slice(&raw.to_le_bytes()[..n]);
                }
            }
            Codec::Float10_11_11 => {
                let w = to_ufloat(rgba[from[0]], 6)
                    | to_ufloat(rgba[from[1]], 6) << 11
                    | to_ufloat(rgba[from[2]], 5) << 22;
                out[..4].copy_from_slice(&w.to_le_bytes());
            }
        }
        Ok(())
    }
}

/// f32 bits to an unsigned small float with `m` mantissa bits and a five-bit
/// exponent (bias 15), following GL_EXT_packed_float as Mesa's
/// util/format_r11g11b10f.h implements it: NaN stays NaN, negatives and -inf
/// become zero, large finite values clamp to the largest finite value, ties to
/// even. ASSUMED to match the PS4 texture unit's rounding.
pub(crate) fn to_ufloat(bits: u32, m: u32) -> u32 {
    let exponent_bits = (bits >> 23) & 0xff;
    let mantissa_mask = (1u32 << m) - 1;
    if exponent_bits == 0xff {
        return if bits & 0x7f_ffff != 0 {
            31 << m | 1
        } else if bits >> 31 != 0 {
            0
        } else {
            31 << m
        };
    }
    if bits >> 31 != 0 {
        return 0;
    }
    let value = f64::from(f32::from_bits(bits));
    let largest = 2f64.powi(15) * (1.0 + f64::from(mantissa_mask) / f64::from(1u32 << m));
    if value > largest {
        return 30 << m | mantissa_mask;
    }
    let mut exponent = exponent_bits as i32 - 127;
    if exponent > -15 {
        let mut mantissa = (value * 2f64.powi(m as i32 - exponent)).round_ties_even() as u32;
        if mantissa >= 2 << m {
            mantissa >>= 1;
            exponent += 1;
        }
        ((exponent + 15) as u32) << m | (mantissa & mantissa_mask)
    } else {
        let mantissa = (value * 2f64.powi(m as i32 + 14)).round_ties_even() as u32;
        if mantissa >> m != 0 {
            1 << m
        } else {
            mantissa
        }
    }
}

/// The inverse of [`to_ufloat`] (Mesa uf11_to_f32/uf10_to_f32, exact in f32).
pub(crate) fn from_ufloat(v: u32, m: u32) -> u32 {
    let exponent = (v >> m) & 31;
    let mantissa = v & ((1 << m) - 1);
    match exponent {
        0 => (mantissa as f32 * 2f32.powi(-(14 + m as i32))).to_bits(),
        31 => 0x7f80_0000 | mantissa,
        e => (2f32.powi(e as i32 - 15) * (1.0 + mantissa as f32 / (1u32 << m) as f32)).to_bits(),
    }
}

/// Admission result per (T# words, R128), cached for the dispatch.
type Views = HashMap<([u32; 8], bool), Result<Rc<View>, &'static str>>;

/// The texture unit of one compute dispatch. Shares the dispatch transaction with
/// the wave's buffer accesses; the interpreter never uses both at the same time.
pub(crate) struct Unit<'t, 'a, B> {
    tx: &'t RefCell<Transaction<'a, B>>,
    /// R128 per MIMG instruction offset. The request carries the T# with zeroed
    /// upper words, which alone cannot tell R128 from a 256-bit T#.
    r128: BTreeMap<usize, bool>,
    missing_image_coords: crate::compute_inputs::MissingImageCoords,
    views: Views,
}

impl<'t, 'a, B: Backing> Unit<'t, 'a, B> {
    pub(crate) fn new(
        tx: &'t RefCell<Transaction<'a, B>>,
        program: &Program,
        missing_image_coords: crate::compute_inputs::MissingImageCoords,
    ) -> Self {
        let r128 = program
            .insts
            .iter()
            .filter_map(|(o, i)| match i.body {
                Body::Mimg { r128, .. } => Some((*o, r128)),
                _ => None,
            })
            .collect();
        Self {
            tx,
            r128,
            missing_image_coords,
            views: HashMap::new(),
        }
    }
    fn view(&mut self, q: &ImageRequest) -> Result<Rc<View>, &'static str> {
        let r128 = *self
            .r128
            .get(&q.offset)
            .ok_or("compute image request outside the admitted program")?;
        let key = (q.resource, r128);
        if !self.views.contains_key(&key) && self.views.len() >= MAX_DESCRIPTORS {
            return Err("compute image descriptor budget exhausted");
        }
        self.views
            .entry(key)
            .or_insert_with(|| admit(q.resource, r128).map(Rc::new))
            .clone()
    }
}

impl<B: Backing> Images for Unit<'_, '_, B> {
    fn image(&mut self, q: &ImageRequest) -> Result<[u32; 4], &'static str> {
        let store = match q.name {
            "image_store" | "image_store_mip" => true,
            "image_load" | "image_load_mip" => false,
            _ => return Err("compute image operation is unsupported"),
        };
        if q.dmask & 0xf == 0 || q.tfe || q.lwe {
            return Err("compute image DMASK 0/TFE/LWE is unsupported");
        }
        let view = self.view(q)?;
        // Check before bounds handling or memory access, and on every request:
        // the same instruction can execute with different T# values in a loop.
        // The interpreter checks the actual span's allocation before this hook.
        if let Some(r) = self
            .missing_image_coords
            .get(&q.offset)
            .and_then(|c| c.first_undefined(view.read_words(q)))
        {
            self.tx.borrow_mut().image_fault(format!(
                "compute {} at dword {}: undefined initial register v{r}",
                q.name, q.offset
            ));
            return Err("compute undefined initial image coordinate");
        }
        let Some(va) = view.texel(q)? else {
            // Out of range: stores are dropped, loads read zero in every component.
            return Ok([0; 4]);
        };
        let mut bytes = [0u8; 16];
        let bytes = &mut bytes[..view.element];
        if store {
            let mut rgba = [0; 4];
            let mut next = 0;
            for (c, v) in rgba.iter_mut().enumerate() {
                if q.dmask >> c & 1 != 0 {
                    *v = q.data[next];
                    next += 1;
                }
            }
            view.encode(rgba, bytes)?;
            Memory::write(&mut *self.tx.borrow_mut(), va, bytes)
                .map_err(|_| "compute image store memory")?;
            return Ok([0; 4]);
        }
        Memory::read(&mut *self.tx.borrow_mut(), va, bytes)
            .map_err(|_| "compute image load memory")?;
        let rgba = view.decode(bytes)?;
        let one = view.one();
        Ok(view.sel.map(|s| match s {
            0 => 0,
            1 => one,
            s => rgba[(s - 4) as usize],
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_float_matches_the_gl_ext_packed_float_rules() {
        // Hand-derived: 1.0 = exp 15, mantissa 0; 0.5 = exp 14; 65024 = largest uf11.
        assert_eq!(to_ufloat(1f32.to_bits(), 6), 15 << 6);
        assert_eq!(to_ufloat(0.5f32.to_bits(), 6), 14 << 6);
        assert_eq!(to_ufloat(1f32.to_bits(), 5), 15 << 5);
        assert_eq!(to_ufloat(65024f32.to_bits(), 6), 30 << 6 | 63);
        assert_eq!(to_ufloat(1e9f32.to_bits(), 6), 30 << 6 | 63);
        assert_eq!(to_ufloat(64512f32.to_bits(), 5), 30 << 5 | 31);
        assert_eq!(to_ufloat((-2f32).to_bits(), 6), 0);
        assert_eq!(to_ufloat(f32::NEG_INFINITY.to_bits(), 6), 0);
        assert_eq!(to_ufloat(f32::INFINITY.to_bits(), 6), 31 << 6);
        assert_eq!(to_ufloat(f32::NAN.to_bits(), 5), 31 << 5 | 1);
        assert_eq!(to_ufloat((-f32::NAN).to_bits(), 5), 31 << 5 | 1);
        // 1 + 1/128 is halfway between 1 and 1 + 1/64: ties to even (mantissa 0).
        assert_eq!(to_ufloat(1.0078125f32.to_bits(), 6), 15 << 6);
        assert_eq!(to_ufloat(1.0234375f32.to_bits(), 6), 15 << 6 | 2);
        // Largest denormal rounds up into the smallest normal.
        assert_eq!(to_ufloat((2f32.powi(-14) * 0.999).to_bits(), 6), 1 << 6);
        assert_eq!(to_ufloat(2f32.powi(-20).to_bits(), 6), 1);
        for m in [5, 6] {
            for v in 0..(31u32 << m) {
                assert_eq!(to_ufloat(from_ufloat(v, m), m), v, "m={m} v={v:#x}");
            }
        }
    }
}
