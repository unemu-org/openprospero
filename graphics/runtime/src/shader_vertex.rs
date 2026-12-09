// SPDX-License-Identifier: BSD-2-Clause
//! Per-draw vertex exports. Keep the original coefficient/raster interface:
//! only replace repeated guest execution with bit-preserving private loads.
use super::*;
use opgpu_gcn_spirv::rspirv::binary::Assemble;

impl GraphicsAbi {
    pub(crate) fn with_vertex_mode(mut self, mode: VertexMode) -> Self {
        debug_assert_eq!(self.shader.stage, Stage::Vs);
        self.vertex_mode = mode;
        self
    }
    pub(crate) fn cached_vertex(&self) -> bool {
        self.vertex_mode == VertexMode::Cached
    }
    pub(crate) fn vertex_record_bytes(&self) -> usize {
        super::vertex_record_bytes(&self.io.unwrap())
    }
    pub(crate) fn cached_vertex_module(&mut self) -> R<Vec<u32>> {
        // This module only loads exports validated by the guest prepass.
        self.checked_exports = 0;
        self.counted_exports = 0;
        let mut s = Spv::new();
        self.begin(&mut s)?;
        let ty = s.b.type_function(s.t.void, []);
        let main =
            s.b.begin_function(s.t.void, None, FunctionControl::NONE, ty)?;
        s.b.begin_block(None)?;
        s.b.ret()?;
        s.b.end_function()?;
        self.entry(&mut s, main)?;
        Ok(s.b.module().assemble())
    }
    // READ: GFX7 DI_PT_RECTLIST=17 (gfx7.json), Mesa rectangle meta draws:
    // three exports describe two edges rooted at v0; v3 = v1 + v2 - v0.
    // No guest vertex ID is repurposed to mark the synthesized export.
    // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/registers/gfx7.json
    // https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/nir/radv_meta_nir.c
    pub(super) fn rect_corner(&mut self, s: &mut Spv, main: Word, index: Word) -> R<()> {
        let six = s.u32c(6);
        let corner = s.op2(Op::UMod, s.t.u32, index, six)?;
        let first = s.sub(s.t.u32, index, corner)?;
        let vars: Vec<_> = std::iter::once(self.output)
            .chain(self.params.iter().copied())
            .collect();
        let count = s.u32c(3);
        let array = s.b.type_array(self.v4, count);
        let snapshots: Vec<_> = vars
            .iter()
            .map(|_| s.global(array, StorageClass::Private))
            .collect();
        let ptr = s.b.type_pointer(None, StorageClass::Private, self.v4);
        let zero = s.u32c(0);
        let pre = s.label();
        let (header, body, cont, done) = (s.b.id(), s.b.id(), s.b.id(), s.b.id());
        let next = s.b.id();
        s.b.branch(header)?;
        s.b.begin_block(Some(header))?;
        let k = s.b.phi(s.t.u32, None, [(zero, pre), (next, cont)])?;
        let more = s.cmp(Op::ULessThan, k, count)?;
        s.b.loop_merge(done, cont, LoopControl::DONT_UNROLL, [])?;
        s.b.branch_conditional(more, body, done, [])?;
        s.b.begin_block(Some(body))?;
        let at = s.add(s.t.u32, first, k)?;
        let id = self.vertex_id(s, at)?;
        s.store(self.corner_vertex, id)?;
        let zero = s.b.constant_null(self.v4);
        for &var in &vars {
            s.store(var, zero)?;
        }
        s.b.function_call(s.t.void, None, main, [])?;
        for (&var, &snapshot) in vars.iter().zip(&snapshots) {
            let value = s.load(self.v4, var)?;
            let at = s.chain(ptr, snapshot, &[k])?;
            s.store(at, value)?;
        }
        s.b.branch(cont)?;
        s.b.begin_block(Some(cont))?;
        let one = s.u32c(1);
        s.b.i_add(s.t.u32, Some(next), k, one)?;
        s.b.branch(header)?;
        s.b.begin_block(Some(done))?;
        let mut values = vec![[0; 3]; vars.len()];
        for (&snapshot, values) in snapshots.iter().zip(&mut values) {
            for (k, value) in values.iter_mut().enumerate() {
                let k = s.u32c(k as u32);
                let at = s.chain(ptr, snapshot, &[k])?;
                *value = s.load(self.v4, at)?;
            }
        }
        // [0,1,2] and [3,2,1] have the same facing and tile the parallelogram
        // exactly once. Apply the affine rule before perspective division.
        for (var, v) in vars.iter().zip(values) {
            let sum = s.op2(Op::FAdd, self.v4, v[1], v[2])?;
            let fourth = s.op2(Op::FSub, self.v4, sum, v[0])?;
            s.b.decorate(sum, Decoration::NoContraction, []);
            s.b.decorate(fourth, Decoration::NoContraction, []);
            let mut value = v[0];
            for (i, coefficients) in RECT_CORNERS.into_iter().enumerate().skip(1) {
                let candidate = match coefficients {
                    [1, 0, 0] => v[0],
                    [0, 1, 0] => v[1],
                    [0, 0, 1] => v[2],
                    [-1, 1, 1] => fourth,
                    _ => unreachable!(),
                };
                let n = s.u32c(i as u32);
                let yes = s.cmp(Op::IEqual, corner, n)?;
                let b4 = s.b.type_vector(s.t.bool, 4);
                let yes = s.b.composite_construct(b4, None, [yes; 4])?;
                value = s.select(self.v4, yes, candidate, value)?;
            }
            if *var == self.output {
                // The derived corner can overflow or acquire an invalid W even
                // when all three authored exports passed the position guard.
                let mut finite = s.boolc(true);
                let mut components = [0; 4];
                for (k, component) in components.iter_mut().enumerate() {
                    *component = s.b.composite_extract(s.t.f32, None, value, [k as u32])?;
                    let ok = self.finite(s, *component)?;
                    finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
                }
                let one = s.b.constant_bit32(s.t.f32, 1f32.to_bits());
                let reciprocal = s.op2(Op::FDiv, s.t.f32, one, components[3])?;
                let ok = self.finite(s, reciprocal)?;
                finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
                for v in [components[3], reciprocal] {
                    let bits = s.op1(Op::Bitcast, s.t.u32, v)?;
                    let exponent = s.u32c(0x7f800000);
                    let exponent = s.and(s.t.u32, bits, exponent)?;
                    let ok = s.nz(exponent)?;
                    finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
                }
                for v in components.iter().take(3) {
                    let projected = s.op2(Op::FMul, s.t.f32, *v, reciprocal)?;
                    let ok = self.finite(s, projected)?;
                    finite = s.op2(Op::LogicalAnd, s.t.bool, finite, ok)?;
                }
                let bad = s.op1(Op::LogicalNot, s.t.bool, finite)?;
                self.record(s, NONFINITE_POSITION, bad)?;
                let b4 = s.b.type_vector(s.t.bool, 4);
                let valid = s.b.composite_construct(b4, None, [finite; 4])?;
                let zero = s.b.constant_bit32(s.t.f32, 0);
                let safe =
                    s.b.composite_construct(self.v4, None, [zero, zero, zero, one])?;
                value = s.select(self.v4, valid, value, safe)?;
            }
            s.store(*var, value)?;
        }
        Ok(())
    }
    fn vertex_record(&self, s: &mut Spv, index: Word) -> R<Word> {
        // Reserved words in the existing 96-byte push ABI: count at 36,
        // private vertex-output address at 56. No guest VA is stored here.
        let base = self.address(s, 56)?;
        let wide = s.u64();
        let index = s.op1(Op::UConvert, wide, index)?;
        let stride = s.u64c(self.vertex_record_bytes() as u64);
        let offset = s.op2(Op::IMul, wide, index, stride)?;
        Ok(s.add(wide, base, offset)?)
    }
    /// Only the position of a record: the stored-corner VS.
    pub(super) fn load_cached_position(&mut self, s: &mut Spv, index: Word) -> R<()> {
        let record = self.vertex_record(s, index)?;
        let wide = s.u64();
        let mut values = [0; 4];
        for (k, value) in values.iter_mut().enumerate() {
            let offset = s.u64c((k * 4) as u64);
            let address = s.add(wide, record, offset)?;
            let bits = s.load_u32_at(address)?;
            *value = s.op1(Op::Bitcast, s.t.f32, bits)?;
        }
        let value = s.b.composite_construct(self.v4, None, values)?;
        s.store(self.output, value)?;
        Ok(())
    }
    /// Bits of one parameter channel of a record: the stored-corner PS.
    pub(super) fn stored_corner(&self, s: &mut Spv, index: Word, param: u32, chan: u32) -> R<Word> {
        let record = self.vertex_record(s, index)?;
        let wide = s.u64();
        let offset = s.u64c(u64::from((param + 1) * 16 + chan * 4));
        let address = s.add(wide, record, offset)?;
        Ok(s.load_u32_at(address)?)
    }
    pub(super) fn load_cached_corner(&mut self, s: &mut Spv, index: Word) -> R<()> {
        let record = self.vertex_record(s, index)?;
        let wide = s.u64();
        for (n, var) in std::iter::once(self.output)
            .chain(self.params.iter().take(self.corners.len()).copied())
            .enumerate()
        {
            let mut values = [0; 4];
            for (k, value) in values.iter_mut().enumerate() {
                let offset = s.u64c((n * 16 + k * 4) as u64);
                let address = s.add(wide, record, offset)?;
                let bits = s.load_u32_at(address)?;
                *value = s.op1(Op::Bitcast, s.t.f32, bits)?;
            }
            let value = s.b.composite_construct(self.v4, None, values)?;
            s.store(var, value)?;
        }
        Ok(())
    }
    pub(super) fn precompute_entry(&mut self, s: &mut Spv, main: Word) -> R<Word> {
        let void = s.t.void;
        let ty = s.b.type_function(void, []);
        let outer = s.b.begin_function(void, None, FunctionControl::NONE, ty)?;
        s.b.name(outer, "graphics_precompute_vertices");
        s.b.begin_block(None)?;
        let v3 = s.b.type_vector(s.t.u32, 3);
        let invocation = s.load(v3, self.vertex)?;
        let index = s.b.composite_extract(s.t.u32, None, invocation, [0])?;
        let count = self.word(s, 36)?;
        let live = s.cmp(Op::ULessThan, index, count)?;
        let (run, done) = (s.b.id(), s.b.id());
        s.b.selection_merge(done, SelectionControl::NONE)?;
        s.b.branch_conditional(live, run, done, [])?;
        s.b.begin_block(Some(run))?;
        let zero = s.b.constant_null(self.v4);
        s.store(self.output, zero)?;
        for &param in &self.params {
            s.store(param, zero)?;
        }
        if self.rectlist {
            self.rect_corner(s, main, index)?;
        } else {
            let id = self.vertex_id(s, index)?;
            s.store(self.corner_vertex, id)?;
            s.b.function_call(void, None, main, [])?;
        }
        // Write even after a guest fault: consumers get safe initialized output;
        // the shared draw status still suppresses all attachment publication.
        let record = self.vertex_record(s, index)?;
        let wide = s.u64();
        for (n, var) in std::iter::once(self.output)
            .chain(self.params.iter().take(self.corners.len()).copied())
            .enumerate()
        {
            let value = s.load(self.v4, var)?;
            for k in 0..4 {
                let component = s.b.composite_extract(s.t.f32, None, value, [k])?;
                let bits = s.op1(Op::Bitcast, s.t.u32, component)?;
                let offset = s.u64c((n * 16 + k as usize * 4) as u64);
                let address = s.add(wide, record, offset)?;
                s.store_u32_at(address, bits)?;
            }
        }
        s.b.branch(done)?;
        s.b.begin_block(Some(done))?;
        s.b.ret()?;
        s.b.end_function()?;
        Ok(outer)
    }
}
