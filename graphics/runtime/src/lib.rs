// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

//! The shared execution boundary for replay and future live transports.
//! Guest addresses are translated through per-context v1 MAPs, never host pointers.
//!
//! Like the other graphics crates, this is an independent Cargo workspace:
//! ```text
//! cd graphics/runtime
//! cargo test --offline
//! cargo run --offline --bin opgpu -- replay --no-draw
//! cargo run --offline --bin opgpu -- replay --no-draw tests/data/synthetic-r86.opgpdump
//! R86_GPU_IBS="$HOME/src/orbkit-dev/obj/s24/runs/r86/gpu-ibs" \
//!   cargo test --offline --test private_r86 -- --ignored
//! ```
//! The ignored test requires its explicit external path and fails when data is
//! missing. Default tests and the binary never search for private capture files.
//! Live mode: `opgpu vhost --no-draw --socket PATH` (or `--fd FD` for an
//! inherited connected socket). The vhost library also serves opgpu-vhost's
//! independent transport checks. Display completion has optional async scanout.
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate self as opgpu_runtime;
#[cfg(test)]
#[path = "../tests/support/capture_states.rs"]
mod capture_states;
#[cfg(test)]
#[path = "../tests/support/private_capture.rs"]
mod private_capture;

pub mod buffer_ranges;
pub mod capture;
pub mod clock;
mod compute;
mod compute_abi;
pub mod compute_gpu;
mod compute_images;
mod compute_inputs;
mod compute_lds;
pub mod compute_queue;
pub mod display;
mod display_scheduler;
pub mod draw;
pub mod dump;
pub mod executor;
mod fault_dump;
mod feedback;
pub mod fixture;
mod gs;
pub mod input;
pub mod inventory;
pub mod memory;
mod mirror;
mod mirror_budget;
pub mod scanout;
pub mod shader;
mod shader_analysis;
pub mod spill;
pub mod textures;
pub mod vhost;

pub use executor::{Device, Event, Ib, Lane, Limits, Log, Runtime, Sink, Submit, Summary};
pub use memory::{Backing, Map, Mappings, PageImages, GPU_READ, GPU_WRITE};

/// Protocol-v1 execution errors. Already published labels survive a submit fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    BadMessage(String),
    BadAddress { va: u64, len: u64, reason: String },
    BadPacket { va: u64, reason: String },
    NoContext(u32),
    /// A WAIT_REG_MEM no producer satisfied (S35 batch 11): no compute queue of
    /// the context is mapped, or every one stayed idle, blocked or faulted for
    /// the bounded service rounds. Its own class, never a skipped wait. The wire
    /// code stays BAD_PACKET: completed prefix kept, context retained.
    UnsatisfiedWait {
        va: u64,
        address: u64,
        reference: u32,
        mask: u32,
        function: String,
        last: Option<u32>,
        producers: String,
    },
}

impl Fault {
    pub fn code(&self) -> u32 {
        use opgpu_vhost::proto;
        match self {
            Self::BadMessage(_) => proto::E_BAD_MESSAGE,
            Self::BadAddress { .. } => proto::E_BAD_ADDRESS,
            Self::BadPacket { .. } | Self::UnsatisfiedWait { .. } => proto::E_BAD_PACKET,
            Self::NoContext(_) => proto::E_NO_CONTEXT,
        }
    }

    pub(crate) fn packet(va: u64, reason: impl Into<String>) -> Self {
        Self::BadPacket {
            va,
            reason: reason.into(),
        }
    }

    pub(crate) fn address(va: u64, len: u64, reason: impl Into<String>) -> Self {
        Self::BadAddress {
            va,
            len,
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsatisfiedWait {
                va,
                address,
                reference,
                mask,
                function,
                last,
                producers,
            } => write!(
                f,
                "UnsatisfiedWait {{ va: {va:#x}, WAIT_REG_MEM address={address:#x} last={} reference={reference:#010x} mask={mask:#010x} function={function}; producers: {producers} }}",
                last.map_or_else(|| "unread".into(), |v| format!("{v:#010x}")),
            ),
            _ => write!(f, "{self:?}"),
        }
    }
}
impl std::error::Error for Fault {}

pub mod native_textures;
