// SPDX-License-Identifier: BSD-2-Clause
//! Immutable scalar/read templates owned by the byte-checked program cache.
use opgpu_gcn::{
    cfg::{Program, Terminator},
    decode::{Body, Format, Instruction},
    operand::Operand,
};
use opgpu_gcn_spirv::image::{AdmissionError, Resource};
use std::{collections::HashMap, sync::Mutex};

pub(crate) struct Step {
    pub offset: usize,
    pub instruction: Instruction,
    pub dst_words: usize,
    // Include omitted vector instructions in the conservative analysis budget.
    pub cost: usize,
}
pub(crate) struct Block {
    pub start: usize,
    pub term: Terminator,
    pub steps: Vec<Step>,
    pub trailing: usize,
}
pub(crate) struct Plan {
    pub blocks: Vec<Block>,
    pub extent: usize,
    pub relative: bool,
    pub loops: bool,
    pub calls: bool,
    /// The loops `draw::loops::counted_loops` proves, with the scalar
    /// registers each body writes; empty when any loop lacks the proof (the
    /// program gate then refuses it, and discovery keeps its loop refusal).
    pub counted_loops: Vec<crate::draw::loops::CountedLoop>,
    resources: Mutex<HashMap<Vec<u32>, Result<Resource, AdmissionError>>>,
}
impl Plan {
    pub fn new(p: &Program) -> Self {
        Self {
            blocks: p
                .blocks
                .iter()
                .map(|b| {
                    let mut cost = 0;
                    let mut steps = Vec::new();
                    for &(offset, instruction) in &p.insts[b.insts.clone()] {
                        cost += 1;
                        let relevant = match instruction.body {
                            Body::Sop1 { .. }
                            | Body::Sop2 { .. }
                            | Body::Sopk { .. }
                            | Body::Smrd { .. }
                            | Body::Buffer { .. }
                            | Body::Mimg { .. }
                            | Body::Flat { .. } => true,
                            Body::Vop1 { vdst, .. } | Body::Vop2 { vdst, .. } => {
                                matches!(vdst, Operand::Sgpr(_))
                            }
                            Body::Vop3 { vdst, sdst, .. } => {
                                matches!(vdst, Operand::Sgpr(_))
                                    || sdst.is_some_and(|d| matches!(d, Operand::Sgpr(_)))
                            }
                            _ => false,
                        };
                        if relevant {
                            // Width decoding is program-only. It never runs during
                            // SGPR evaluation, including on unsupported ALU opcodes.
                            let dst_words =
                                opgpu_gcn::disasm::widths::alu(instruction.name())[0] as usize;
                            steps.push(Step {
                                offset,
                                instruction,
                                dst_words,
                                cost,
                            });
                            cost = 0;
                        }
                    }
                    Block {
                        start: b.start,
                        term: b.term,
                        steps,
                        trailing: cost,
                    }
                })
                .collect(),
            extent: p.extent(),
            relative: p.insts.iter().any(|(_, i)| match i.format {
                Format::Sop1 => matches!(i.op, 46..=49),
                Format::Vop1 => matches!(i.op, 66..=68),
                Format::Vop3 => matches!(i.op, 450..=452),
                _ => false,
            }),
            loops: p
                .blocks
                .iter()
                .enumerate()
                .any(|(b, v)| v.term.successors().iter().any(|&s| s <= b)),
            calls: p
                .blocks
                .iter()
                .any(|b| matches!(b.term, Terminator::Call { .. })),
            counted_loops: crate::draw::loops::counted_loop_set(p).unwrap_or_default(),
            resources: Mutex::new(HashMap::new()),
        }
    }

    /// Admission/layout depends on all descriptor words, never on guest bytes
    /// or MAP authority. Resolve those words afresh before every lookup.
    pub fn resource(&self, words: &[u32]) -> Result<Resource, AdmissionError> {
        let mut resources = self
            .resources
            .lock()
            .expect("resource analysis cache poisoned");
        if let Some(resource) = resources.get(words) {
            return resource.clone();
        }
        let resource = Resource::new(words);
        if resources.len() == 64 {
            resources.clear();
        }
        resources.insert(words.to_vec(), resource.clone());
        resource
    }
}

pub(crate) fn scalar_load(op: u16) -> Option<(usize, bool)> {
    match op {
        0..=4 => Some((1 << op, false)),
        8..=12 => Some((1 << (op - 8), true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opgpu_gcn::cfg::Kind;

    #[test]
    fn opcode_classification_agrees_with_the_complete_isa_tables() {
        for &(op, name) in Format::Smrd.table() {
            let load = name.starts_with("s_load_dword") || name.starts_with("s_buffer_load_dword");
            assert_eq!(scalar_load(op).is_some(), load, "{name}");
            if let Some((count, buffer)) = scalar_load(op) {
                assert_eq!(
                    count,
                    opgpu_gcn::disasm::widths::mem_data(name) as usize,
                    "{name}"
                );
                assert_eq!(buffer, name.starts_with("s_buffer"), "{name}");
            }
        }
        for format in [Format::Sop1, Format::Vop1, Format::Vop3] {
            for &(op, name) in format.table() {
                let mut p = Program::build(&[0xbf810000], Kind::Shader).unwrap();
                p.insts[0].1.format = format;
                p.insts[0].1.op = op;
                assert_eq!(Plan::new(&p).relative, name.contains("movrel"), "{name}");
            }
        }
        for &(op, name) in Format::Mimg.table() {
            assert_eq!(
                matches!(op, 0..=5),
                name.starts_with("image_load"),
                "{name}"
            );
        }
    }

    #[test]
    fn vector_work_is_omitted_but_instruction_costs_are_preserved() {
        let p = Program::build(
            &[0x7e0002f0, 0xbe800381, 0x7e0202f0, 0xbf810000],
            Kind::Shader,
        )
        .unwrap();
        let plan = Plan::new(&p);
        assert_eq!(plan.blocks.len(), 1);
        let block = &plan.blocks[0];
        assert_eq!(block.steps.len(), 1);
        assert_eq!(block.steps[0].offset, 1);
        assert_eq!(block.steps[0].cost, 2);
        assert_eq!(block.trailing, 2);
    }

    #[test]
    fn descriptor_admission_cache_checks_all_words_and_is_bounded() {
        let p = Program::build(&[0xbf810000], Kind::Shader).unwrap();
        let plan = Plan::new(&p);
        let mut words = [
            0x1000,
            10 << 20,
            63 | 63 << 14,
            0xfac | 8 << 20 | 9 << 28,
            63 << 13,
            0,
            0,
            0,
        ];
        let original = plan.resource(&words).unwrap();
        assert_eq!(plan.resources.lock().unwrap().len(), 1);
        assert_eq!(plan.resource(&words).unwrap(), original);
        assert_eq!(plan.resources.lock().unwrap().len(), 1);
        for word in 0..8 {
            let mut changed = words;
            changed[word] ^= 1;
            assert_eq!(plan.resource(&changed), Resource::new(&changed));
        }
        assert_eq!(plan.resources.lock().unwrap().len(), 9);
        assert_eq!(plan.resource(&words[..4]), Resource::new(&words[..4]));
        // Cache named admission errors too, without admitting bad descriptors.
        // BC1 with NUM_FORMAT USCALED is outside Mesa's BCn translation.
        words[1] = 35 << 20 | 4 << 26;
        assert!(plan.resource(&words).is_err());
        assert_eq!(plan.resource(&words), Resource::new(&words));
        for base in 0..200 {
            words[0] = base;
            let _ = plan.resource(&words);
            assert!(plan.resources.lock().unwrap().len() <= 64);
        }
        assert_eq!(plan.resource(original.words()), Ok(original));
    }
}
