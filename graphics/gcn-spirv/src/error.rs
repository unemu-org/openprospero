// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! Why a program was not translated.

use crate::abi::AbiError;

/// A program, or a part of it, the recompiler does not translate. Every refusal names the
/// instruction (dword offset in the program, opcode name) or the shape it is about; nothing
/// is skipped silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    /// An opcode family the recompiler does not lower yet.
    Unimplemented {
        /// Offset (dwords from the start of the program).
        offset: usize,
        /// Opcode name.
        name: &'static str,
        /// The family and the port piece that brings it.
        what: &'static str,
    },
    /// A form of a lowered instruction (an operand kind, a field value) that is not
    /// modelled. The same forms are refused by `gcn::interp` with the same words.
    Unsupported {
        /// Offset.
        offset: usize,
        /// Opcode name.
        name: &'static str,
        /// What is not modelled.
        why: &'static str,
    },
    /// A program shape outside the model.
    Shape(&'static str),
    /// The control-flow graph or its region tree refused the program
    /// (`opgpu_gcn::cfg::structurize`).
    Cfg(opgpu_gcn::cfg::CfgError),
    /// The host ABI refused something the program needs.
    Abi {
        /// Offset of the instruction that needed it, if one did.
        offset: Option<usize>,
        /// The ABI's reason.
        error: AbiError,
    },
    /// The SPIR-V builder failed (an internal error of this crate).
    Spirv(String),
}

impl CompileError {
    /// A short name for counting refusals by reason.
    pub fn reason(&self) -> &'static str {
        match self {
            CompileError::Unimplemented { what, .. } => what,
            CompileError::Unsupported { why, .. } => why,
            CompileError::Shape(s) => s,
            CompileError::Cfg(_) => "control flow the region tree refuses",
            CompileError::Abi { error, .. } => error.reason(),
            CompileError::Spirv(_) => "spirv builder",
        }
    }

    /// The instruction a refusal names: its dword offset and opcode name, when the
    /// refusal has one. Callers that hold the program bytes use it to print the raw
    /// instruction words (S35 diagnostics).
    pub fn instruction(&self) -> Option<(usize, &'static str)> {
        match self {
            CompileError::Unimplemented { offset, name, .. }
            | CompileError::Unsupported { offset, name, .. } => Some((*offset, name)),
            _ => None,
        }
    }
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompileError::Unimplemented { offset, name, what } => {
                write!(f, "dword {offset}: {name}: not lowered ({what})")
            }
            CompileError::Unsupported { offset, name, why } => {
                write!(f, "dword {offset}: {name}: {why}")
            }
            CompileError::Shape(s) => write!(f, "program shape: {s}"),
            CompileError::Cfg(e) => write!(f, "control flow: {e:?}"),
            CompileError::Abi {
                offset: Some(o),
                error,
            } => write!(f, "dword {o}: host ABI: {error}"),
            CompileError::Abi {
                offset: None,
                error,
            } => write!(f, "host ABI: {error}"),
            CompileError::Spirv(e) => write!(f, "SPIR-V builder: {e}"),
        }
    }
}

impl std::error::Error for CompileError {}

impl From<rspirv::dr::Error> for CompileError {
    fn from(e: rspirv::dr::Error) -> Self {
        CompileError::Spirv(format!("{e:?}"))
    }
}
