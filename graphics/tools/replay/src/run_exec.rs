//! `opgpu-replay exec`: feed a dump to unemups4's PM4 executor (ps4-gnm `Executor`) as the
//! OpenProspero kernel would, and collect the backend command lists it produces. No window, no
//! Vulkan: the `PresentSink` here records. `render` (render.rs) hands the same lists to Vulkan.
//! OpenProspero's own code; ps4-gnm is reached by path (GPL-3.0-only until relicensed).

use crate::guest::{GuestSpace, Seam};
use crate::protocol::{read_dump, Message, Record};
use ps4_core::gpu::{BackendCmd, PresentSink};
use ps4_gnm::driver::SubmitRange;
use ps4_gnm::exec::{ExecMode, Executor};
use ps4_gnm::shader::embedded::EmbeddedShaderProvider;
use ps4_gnm::shader::gcn::GcnShaderProvider;
use ps4_gnm::shader::pipeline_cache::PipelineCache;
use ps4_gnm::shader::source::{ChainProvider, ShaderProvider};
use ps4_gnm::cache::ResourceCache;
use ps4_gnm::state::GpuState;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Recorder {
    pub lists: Mutex<Vec<Vec<BackendCmd>>>,
    pub flips: Mutex<Vec<(i32, u32)>>,
}

impl PresentSink for Recorder {
    fn submit_and_flip(&self, vo_handle: i32, buf_idx: u32) {
        self.flips.lock().unwrap().push((vo_handle, buf_idx));
    }
    fn run_command_list(&self, cmds: &[BackendCmd]) {
        self.lists.lock().unwrap().push(cmds.to_vec());
    }
}

pub struct Outcome {
    pub submits: usize,
    pub lists: Vec<Vec<BackendCmd>>,
    pub flips: Vec<(i32, u32)>,
}

/// Replay `path` through the executor. `sink` receives the command lists as they are produced
/// (a recorder, or a Vulkan-backed sink in render.rs).
pub fn exec(path: &Path, sink: &dyn PresentSink) -> Result<usize, String> {
    exec_in(path, sink, Arc::new(GuestSpace::default()))
}

pub fn exec_in(path: &Path, sink: &dyn PresentSink, space: Arc<GuestSpace>) -> Result<usize, String> {
    exec_full(path, sink, None, space)
}

/// As `exec_in`, with a VideoOut sink for VIDEOOUT_REGISTER (the Vulkan backend's display buffers).
pub fn exec_full(path: &Path, sink: &dyn PresentSink, vo: Option<&dyn ps4_core::videoout::VideoOutSink>, space: Arc<GuestSpace>) -> Result<usize, String> {
    let recs = read_dump(std::fs::File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    ps4_core::bounded_read::register_bounded_read(Arc::new(Seam(space.clone())));
    ps4_core::write_guest::register_write_guest(Arc::new(Seam(space.clone())));

    let mut backings: HashMap<u64, Vec<u8>> = HashMap::new();
    let mut maps: Vec<(u64, u64, u32, u64)> = Vec::new();
    let mut state = GpuState::default();
    let embedded = EmbeddedShaderProvider::new();
    let gcn = GcnShaderProvider::new();
    let providers: [&dyn ShaderProvider; 2] = [&embedded, &gcn];
    let chain = ChainProvider::new(&providers);
    let mut pipelines = PipelineCache::new();
    let mut resources = ResourceCache::new();
    let mut submits = 0;

    for r in recs {
        match r {
            Record::Pages { backing, offset, bytes } => {
                // Page images may come before or after the MAP that uses them (SPEC.md):
                // keep them, and fill any mapping of this backing that already exists.
                for &(mva, msize, mb, moff) in &maps {
                    if mb as u64 == backing {
                        let lo = offset.max(moff);
                        let hi = (offset + bytes.len() as u64).min(moff + msize);
                        if lo < hi {
                            let src = &bytes[(lo - offset) as usize..(hi - offset) as usize];
                            space.write_raw(mva + (lo - moff), src).map_err(|e| e.to_string())?;
                        }
                    }
                }
                let v = backings.entry(backing).or_default();
                let end = offset as usize + bytes.len();
                if v.len() < end {
                    v.resize(end, 0);
                }
                v[offset as usize..end].copy_from_slice(&bytes);
            }
            Record::Message(Message::Map { va, size, backing, backing_offset, .. }) => {
                space.map(va, size)?;
                maps.push((va, size, backing, backing_offset));
                if let Some(b) = backings.get(&(backing as u64)) {
                    let from = (backing_offset as usize).min(b.len());
                    let to = (from + size as usize).min(b.len());
                    space.write_raw(va, &b[from..to]).map_err(|e| e.to_string())?;
                }
            }
            Record::Message(Message::Unmap { va, size, .. }) => space.unmap(va, size),
            Record::Message(Message::VideoOutRegister { videoout, index, va, width, height, format, .. }) => {
                if let Some(vo) = vo {
                    let attr = ps4_core::videoout::VideoOutBufferAttribute { width, height, pixel_format: format, ..ps4_core::videoout::VideoOutBufferAttribute::DEFAULT };
                    vo.register_buffer(va, attr, videoout as i32, index);
                }
            }
            Record::Message(Message::Submit { flags, ibs, .. }) => {
                submits += 1;
                let dcb = ibs.iter().find(|ib| ib.kind == 0);
                let ccb = ibs.iter().find(|ib| ib.kind == 1);
                let range = SubmitRange {
                    dcb_ptr: dcb.map_or(0, |i| i.va),
                    dcb_size: dcb.map_or(0, |i| i.dwords * 4),
                    ccb_ptr: ccb.map_or(0, |i| i.va),
                    ccb_size: ccb.map_or(0, |i| i.dwords * 4),
                    flip: flags & 1 != 0,
                    vo_handle: 0,
                    buf_idx: 0,
                };
                let mut ex = Executor::new(ExecMode::Draw, sink, &mut state, &chain, &mut pipelines, &mut resources);
                // SAFETY: every IB range is inside a region mapped at its own address above.
                unsafe { ex.run(&range) };
                if std::env::var_os("OPGPU_DEBUG").is_some() {
                    eprintln!("debug: bound {:?}", state.derive_bound_shaders());
                    eprintln!("debug: PGM_LO_VS {:x?}", state.sh_regs.get(0x2C48));
                }
            }
            _ => {}
        }
    }
    Ok(submits)
}

pub fn summarize(rec: &Recorder) -> String {
    let lists = rec.lists.lock().unwrap();
    let mut out = format!("{} command list(s), {} flip(s)\n", lists.len(), rec.flips.lock().unwrap().len());
    for (i, l) in lists.iter().enumerate().take(4) {
        let names: Vec<String> = l.iter().map(|c| {
            let s = format!("{c:?}");
            s.split(|ch: char| ch == ' ' || ch == '{' || ch == '(').next().unwrap_or("?").to_string()
        }).collect();
        out += &format!("  list {i}: {}\n", names.join(" "));
    }
    out
}
