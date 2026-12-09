// SPDX-License-Identifier: BSD-2-Clause
//! Fault-only diagnostics in the existing 16-byte graphics status header:
//! mask, first fault kind/stage, instruction dword offset, offending raw bits.
use super::*;

const PS: u32 = 1 << 16;
const VS: u32 = 1 << 17;
const VALUE: u32 = 1 << 18;

impl GraphicsAbi {
    pub(super) fn record_fault_detail(
        &self,
        s: &mut Spv,
        fault: Fault,
        offset: usize,
        when: Word,
        value: Option<Word>,
    ) -> R<()> {
        // Wave is secondary fallout; retain the originating instruction instead.
        if fault == Fault::Wave {
            return Ok(());
        }
        let stage = if self.shader.stage == Stage::Ps {
            PS
        } else {
            VS
        };
        let kind = s.u32c(fault.bit() | stage | if value.is_some() { VALUE } else { 0 });
        let offset = s.u32c(offset as u32);
        let value = value.unwrap_or_else(|| s.u32c(0));
        let t = s.t.u32;
        s.helper(
            "graphics_fault_detail",
            t,
            &[(t, kind), (t, offset), (t, value), (s.t.bool, when)],
            |s, args| {
                let mut live = args[3];
                if self.helper != 0 {
                    // Fragment helpers cannot publish and their atomic results
                    // are undefined. Never branch on those results.
                    let helper = s.load(s.t.bool, self.helper)?;
                    let real = s.op1(Op::LogicalNot, s.t.bool, helper)?;
                    live = s.op2(Op::LogicalAnd, s.t.bool, live, real)?;
                }
                let (claim, done) = (s.b.id(), s.b.id());
                s.b.selection_merge(done, SelectionControl::NONE)?;
                s.b.branch_conditional(live, claim, done, [])?;
                s.b.begin_block(Some(claim))?;
                let base = self.address(s, 8)?;
                let u64 = s.u64();
                let four = s.u64c(4);
                let addr = s.add(u64, base, four)?;
                let (ptr, _) = s.physical();
                let ptr = s.op1(Op::ConvertUToPtr, ptr, addr)?;
                let scope = s.u32c(Scope::Device as u32);
                let zero = s.u32c(0);
                let old =
                    s.b.atomic_compare_exchange(t, None, ptr, scope, zero, zero, args[0], zero)?;
                let won = s.cmp(Op::IEqual, old, zero)?;
                let (write, joined) = (s.b.id(), s.b.id());
                s.b.selection_merge(joined, SelectionControl::NONE)?;
                s.b.branch_conditional(won, write, joined, [])?;
                s.b.begin_block(Some(write))?;
                // One invocation owns the whole tuple, even if VS/PS or many
                // lanes fault together. The existing GPU wait precedes reads.
                for (delta, value) in [(8, args[1]), (12, args[2])] {
                    let delta = s.u64c(delta);
                    let addr = s.add(u64, base, delta)?;
                    s.store_u32_at(addr, value)?;
                }
                s.b.branch(joined)?;
                s.b.begin_block(Some(joined))?;
                s.b.branch(done)?;
                s.b.begin_block(Some(done))?;
                Ok::<_, AbiError>(zero)
            },
        )?;
        Ok(())
    }
}

fn coordinate_class(bits: u32) -> &'static str {
    let abs = bits & 0x7fff_ffff;
    match abs {
        0x7f80_0001..=0x7fff_ffff => "NaN",
        0x7f80_0000 => "infinity",
        1..=0x007f_ffff => "denormal",
        0x4980_0000..=0x7f7f_ffff => "magnitude>=2^20",
        _ => "finite-in-domain",
    }
}

pub(crate) fn fault_message(flags: u32, detail: &[u8; 12]) -> String {
    let word = |at| u32::from_le_bytes(detail[at..at + 4].try_into().unwrap());
    let (kind, offset, bits) = (word(0), word(4), word(8));
    let mut message = format!(
        "graphics shader fault mask {flags:#x} {:?}",
        fault_names(flags)
    );
    let fault = Fault::ALL.into_iter().find(|f| kind & f.bit() != 0);
    if let Some(fault) = fault {
        let stage = if kind & PS != 0 { "PS" } else { "VS" };
        message.push_str(&format!(
            " first={fault:?} stage={stage} instruction dword {offset}"
        ));
        if kind & VALUE != 0 && matches!(fault, Fault::MissingExport | Fault::DuplicateExport) {
            let target = if bits == 0 {
                "pos0".into()
            } else if bits >= super::exports::PARAM_FAULT_TARGET {
                format!("param{}", bits - super::exports::PARAM_FAULT_TARGET)
            } else {
                format!("mrt{}", bits - 1)
            };
            message.push_str(&format!(" target={target}"));
        } else if kind & VALUE != 0 && fault == Fault::ImageCoordinate {
            message.push_str(&format!(
                " value_class={} bits={bits:#010x}",
                coordinate_class(bits)
            ));
        } else {
            message.push_str(&format!(" value_class={fault:?}"));
        }
    } else {
        message.push_str(" instruction=unavailable value_class=unavailable");
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_coordinate_message_names_instruction_and_exact_value_class() {
        for (bits, class) in [
            (0x7fc0_1234, "NaN"),
            (0xff80_0001, "NaN"),
            (0x7f80_0000, "infinity"),
            (0xff80_0000, "infinity"),
            (1, "denormal"),
            (0x807f_ffff, "denormal"),
            (0x4980_0000, "magnitude>=2^20"),
            (0xc980_0000, "magnitude>=2^20"),
        ] {
            let flags = Fault::ImageCoordinate.bit();
            let detail: Vec<_> = [flags | PS | VALUE, 26, bits]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect();
            let message = fault_message(flags, detail.as_slice().try_into().unwrap());
            assert!(
                message.contains("first=ImageCoordinate stage=PS instruction dword 26"),
                "{message}"
            );
            assert!(
                message.contains(&format!("value_class={class} bits={bits:#010x}")),
                "{message}"
            );
        }
        for bits in [0, 0x8000_0000, 0x0080_0000, 0x497f_ffff] {
            assert_eq!(coordinate_class(bits), "finite-in-domain");
        }
    }

    #[test]
    fn other_faults_keep_offsets_and_unknown_status_bits() {
        let flags = Fault::Memory.bit() | (1 << 20);
        let detail: Vec<_> = [Fault::Memory.bit() | VS, 0, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let message = fault_message(flags, detail.as_slice().try_into().unwrap());
        assert!(message.contains("Unknown(0x100000)"));
        assert!(message.contains("first=Memory stage=VS instruction dword 0 value_class=Memory"));
    }
}
