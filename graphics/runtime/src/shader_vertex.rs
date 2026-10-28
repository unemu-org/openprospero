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
        let io = self.io.unwrap();
        let used = io.ps_input_cntl[..io.ps_inputs() as usize]
            .iter()
            .map(|v| (v & 31) + 1)
            .max()
            .unwrap_or(0);
        (used as usize + 1) * 16
    }
    pub(crate) fn cached_vertex_module(&mut self) -> R<Vec<u32>> {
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
        let id = self.vertex_id(s, index)?;
        s.store(self.corner_vertex, id)?;
        s.b.function_call(void, None, main, [])?;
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
