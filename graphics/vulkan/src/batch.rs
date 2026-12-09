// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause
//! Attachment work, recorded once per dependency interval. Imported publication
//! is predicated on every draw status being clear. On a shader refusal/fault,
//! replay only the completed prefix from retained LOAD/upload commands before
//! exposing any attachment bytes through the synchronous publication path.
use super::*;

// Only instantiated during profiling. The batch submission's fail-stop path
// exits without unwinding this owner if GPU completion is uncertain.
struct Timestamps {
    device: ash::Device,
    pool: vk::QueryPool,
}
impl Drop for Timestamps {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_query_pool(self.pool, None);
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct PhaseStats {
    pub command_lifecycle: super::CommandLifecycleStats,
    pub queued_draws: u64,
    pub vertex_prepasses: u64,
    pub render_passes: u64,
    pub attachment_copies: u64,
    pub merged_draws: u64,
    pub batches: u64,
    pub buffer_allocs: u64,
    /// Successful Buffer::new time, overlapping the existing host phase clocks.
    pub buffer_alloc_us: u64,
    pub command_buffers: u64,
    pub fence_waits: u64,
    pub recovery_waits: u64,
    pub staged_bytes: u64,
    /// GPU heap zero-fill bytes, including valid-prefix replay.
    pub cleared_bytes: u64,
    /// Input commands examined per recording, including valid-prefix replay.
    pub upload_commands: u64,
    pub clear_commands: u64,
    /// Subphase of staging_us spent detecting redundant writes.
    pub redundant_writes_us: u64,
    pub staging_us: u64,
    pub record_us: u64,
    pub wait_us: u64,
    /// Host time inside vkQueueSubmit, separate from fence waiting.
    pub queue_submit_us: u64,
    pub queue_submissions: u64,
    /// Bounded/Idle submissions flushed at a recording boundary to an idle queue.
    pub idle_submits: u64,
    /// Command-buffer seals seeing an idle/busy queue (OPGPU_PROFILE_SYNC only).
    pub seals_idle: u64,
    pub seals_busy: u64,
    /// Intervals resolved by joins, including already-signalled submissions.
    pub resolved_intervals: u64,
    /// GPU-only scratch returned after a signalled fence, without joining.
    pub signalled_scratch_bytes: u64,
    /// CPU gap from a completed fence to the next queue submission in a submit.
    /// Our queue has no work in flight in these intervals; overlaps CPU phases.
    pub queue_idle_us: u64,
    /// Sum of pre-pass and raster timestamp intervals (opt-in OPGPU_GPU_TIMESTAMPS).
    pub gpu_draw_ns: u64,
    /// Complete GPU intervals including uploads, copies and readback.
    pub gpu_batch_ns: u64,
    pub readback_us: u64,
}
#[derive(Default)]
pub(super) struct Batch {
    pub enabled: bool,
    pub executing_intervals: bool,
    pub heap: Option<(vk::Buffer, u64, usize)>,
    pub commands: Vec<Command>,
    recording: RecordingCharge,
    pub(super) sealed: Vec<std::sync::Arc<SealedInterval>>,
    join: Option<JoinGroup>,
    pub depth: Option<Objects>,
    pub owners: Vec<Objects>,
    pub framebuffers: preparation::Cache<
        preparation::FramebufferKey,
        (std::sync::Arc<preparation::RenderPass>, vk::Framebuffer),
        64,
    >,
    pub retired: Vec<CachedBuffer>,
    pub retired_targets: Vec<CachedTarget>,
    // Upload snapshots cancelled before execution or undone by prefix recovery.
    // The CPU mirror may already contain these bytes; force their next upload.
    invalid_uploads: Vec<(vk::Buffer, u64, usize)>,
    pub stats: PhaseStats,
    pub completed: Option<std::time::Instant>,
}
impl Batch {
    /// No recorded, sealed or joined (possibly in-flight) work on this lane.
    pub(super) fn quiescent(&self) -> bool {
        self.commands.is_empty() && self.sealed.is_empty() && self.join.is_none()
    }
    pub(super) fn recorded_commands(&self) -> impl Iterator<Item = &Command> {
        self.commands
            .iter()
            .chain(self.sealed.iter().flat_map(|i| &i.commands))
    }
    pub(super) fn references_targets(&self) -> bool {
        self.recorded_commands()
            .any(|c| matches!(c, Command::Load { .. } | Command::Draw { .. }))
    }
    pub(super) fn references_buffer(&self, buffer: vk::Buffer) -> bool {
        self.recorded_commands()
            .any(|c| c.references_buffer(buffer))
    }
    pub(super) fn submitted_references_buffer(&self, buffer: vk::Buffer) -> bool {
        self.sealed.iter().any(|i| {
            i.commands.iter().any(|c| c.references_buffer(buffer))
                && !matches!(*i.state.lock().unwrap(), IntervalState::Sealed)
        })
    }
}

// Pending commands remain owned by the submit, including their CPU LOAD/upload
// snapshots and publication capabilities. Retirement consults these references
// even after the active recording interval has been replaced.
pub(super) struct SealedInterval {
    commands: Vec<Command>,
    // Admission polls are frequent; warm intervals never rescan their draws.
    cold_pipelines: bool,
    pixels: usize,
    destinations: [Option<ImportedRange>; 2],
    depth_planes: Vec<(usize, ImportedRange, bool)>,
    held_depth: Option<(SurfaceResult, ImportedRange)>,
    retaining: bool,
    native: [Option<SurfaceResult>; 2],
    state: Mutex<IntervalState>,
}
// Empty command capacity is reusable only after the interval's last replay
// owner drops. Never move a pending command or its publication sources to idle.
fn command_storage() -> &'static Mutex<reuse::Pool<(), Vec<Command>>> {
    static POOL: std::sync::OnceLock<Mutex<reuse::Pool<(), Vec<Command>>>> =
        std::sync::OnceLock::new();
    POOL.get_or_init(|| Mutex::new(reuse::Pool::new(16 * 1024 * 1024, 64)))
}
fn recycle_commands(mut commands: Vec<Command>) {
    commands.clear();
    let bytes = commands.capacity() * std::mem::size_of::<Command>();
    if bytes != 0 {
        let mut pool = command_storage().lock().unwrap();
        drop(pool.put((), commands, bytes as u64));
        drop(pool.end_submit());
    }
}
impl Drop for SealedInterval {
    fn drop(&mut self) {
        recycle_commands(std::mem::take(&mut self.commands));
    }
}

#[derive(Default)]
struct RecordingScratch {
    pushes: Vec<[u8; 96]>,
    offsets: Vec<usize>,
    group_at: Vec<Option<usize>>,
}
fn recording_storage() -> &'static Mutex<reuse::Pool<(), RecordingScratch>> {
    static POOL: std::sync::OnceLock<Mutex<reuse::Pool<(), RecordingScratch>>> =
        std::sync::OnceLock::new();
    POOL.get_or_init(|| Mutex::new(reuse::Pool::new(4 * 1024 * 1024, 8)))
}
struct ScratchLease(RecordingScratch);
impl ScratchLease {
    fn new() -> Self {
        Self(
            recording_storage()
                .lock()
                .unwrap()
                .take(())
                .unwrap_or_default(),
        )
    }
}
impl Drop for ScratchLease {
    fn drop(&mut self) {
        let mut scratch = std::mem::take(&mut self.0);
        scratch.pushes.clear();
        scratch.offsets.clear();
        scratch.group_at.clear();
        let bytes = scratch.pushes.capacity() * 96
            + scratch.offsets.capacity() * std::mem::size_of::<usize>()
            + scratch.group_at.capacity() * std::mem::size_of::<Option<usize>>();
        let mut pool = recording_storage().lock().unwrap();
        drop(pool.put((), scratch, bytes as u64));
        drop(pool.end_submit());
    }
}

/// Draw status bits a shader records without failing its draw (S35): the
/// runtime names and reports them, and every other nonzero status fails the draw.
pub const DIAGNOSTIC_STATUS: u32 = 1 << 28;

/// Whether a draw's status word fails it.
pub fn draw_failed(status: u32) -> bool {
    status & !DIAGNOSTIC_STATUS != 0
}

pub struct BatchResult {
    pub flags: Vec<u32>,
    pub first_bad: Option<usize>,
    /// Original compiler error and its draw ordinal, retained through prefix
    /// recovery so transient failures are never retried as another creation.
    pub pipeline_error: Option<(usize, String)>,
    pub depth: Option<Vec<u8>>,
    pub colour_gpu: Option<SurfaceResult>,
    pub depth_gpu: Option<SurfaceResult>,
    pub colour_published: bool,
    pub depth_published: bool,
}
pub struct CompletedInterval {
    pub result: BatchResult,
    pub pixels: Vec<u8>,
    pub cancelled: bool,
}
fn empty_result() -> BatchResult {
    BatchResult {
        flags: vec![],
        first_bad: None,
        pipeline_error: None,
        depth: None,
        colour_gpu: None,
        depth_gpu: None,
        colour_published: false,
        depth_published: false,
    }
}
fn pipeline_error(commands: &[Command]) -> Option<(usize, String)> {
    commands
        .iter()
        .filter_map(|c| match c {
            Command::Draw { prepared, .. } => Some(prepared),
            _ => None,
        })
        .enumerate()
        .find_map(|(i, p)| {
            p.vertex_prepass
                .as_ref()
                .and_then(|v| v.pipeline.error())
                .or_else(|| p.pipeline.error())
                .map(|error| (i, error.to_owned()))
        })
}
enum SnapshotBuffer<'a> {
    Owned(Buffer<'a>),
    Borrowed(BufferView<'a>),
}
impl<'a> std::ops::Deref for SnapshotBuffer<'a> {
    type Target = Buffer<'a>;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Owned(b) => b,
            Self::Borrowed(b) => b,
        }
    }
}
impl std::ops::DerefMut for SnapshotBuffer<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Owned(b) => b,
            Self::Borrowed(b) => b,
        }
    }
}
fn interval_draws(interval: &SealedInterval) -> usize {
    interval
        .commands
        .iter()
        .filter(|c| matches!(c, Command::Draw { .. }))
        .count()
}
const MAX_INTERVALS: usize = 64;
const MAX_INTERVAL_DRAWS: usize = 1024;

// No Buffer<'_> borrows escape recording. The state owns scratch through GPU
// observation and processing; release always needs the live device explicitly.
enum IntervalState {
    Sealed,
    Recorded(Recording),
    Submitted(Recording, usize),
    Observed(Recording),
}
impl IntervalState {
    fn release(&mut self, gpu: &Vk) {
        if matches!(self, Self::Submitted(..)) {
            fatal_in_flight(vk::Result::NOT_READY);
        }
        match std::mem::replace(self, Self::Sealed) {
            Self::Recorded(mut r) | Self::Observed(mut r) => r.release(gpu),
            Self::Sealed => (),
            Self::Submitted(..) => unreachable!(),
        }
    }
}
struct StoredSnapshot {
    raw: CachedBuffer,
    owned: bool,
}
enum StagingReplay {
    Reserved(reuse::ReplayReservation),
    // Large intervals use transient, unpooled copy buffers for both attempts.
    Copy,
}
struct Recording {
    _objects: Objects,
    command: vk::CommandBuffer,
    in_flight: bool,
    backup: CachedBuffer,
    ranges: Vec<(vk::Buffer, u64, u64)>,
    snapshots: Vec<Option<StoredSnapshot>>,
    // Detile/retile temporaries have no host reader or recovery obligation.
    // The join keeps outputs, snapshots, staging and all command/texture owners.
    fence_scratch: Vec<CachedBuffer>,
    scratch: Vec<CachedBuffer>,
    // Contains per-draw launch/status slices. Keep the entire checkout until
    // this recording's recovery obligation ends, even after its fence signals.
    staging: CachedBuffer,
    replay: Option<StagingReplay>,
    readback: CachedBuffer,
    depth_readback: Option<CachedBuffer>,
    timing: Option<Timestamps>,
    surface_timer: Option<tiling::SurfaceTimer>,
    status_offset: usize,
    draw_count: usize,
    pipeline_prefix: Option<usize>,
    imported_colour: bool,
    imported_depth: bool,
    depth_pixels: Option<usize>,
    native_colour: Option<guest_surface::NativeSnapshot>,
    native_depth: Option<guest_surface::NativeSnapshot>,
    pixels: Vec<u8>,
}
impl Drop for Recording {
    fn drop(&mut self) {
        if self.in_flight {
            fatal_in_flight(vk::Result::NOT_READY);
        }
    }
}
impl Recording {
    fn release_fence_scratch(&mut self, gpu: &Vk) -> usize {
        assert!(!self.in_flight);
        let mut bytes = 0;
        for raw in self.fence_scratch.drain(..) {
            bytes += scratch_bytes(raw.size);
            unsafe { raw.release(&gpu.device) };
        }
        bytes
    }
    // Once process_batch has consumed these outputs, recovery needs only the
    // backup and LOAD snapshots. Return transient scratch before replay so a
    // warm pool can satisfy checkouts. Launch staging remains ticket-owned
    // until release, conservatively including the entire recovery obligation.
    fn release_transient(&mut self, gpu: &Vk) {
        assert!(!self.in_flight);
        self.release_fence_scratch(gpu);
        for raw in self
            .scratch
            .drain(..)
            .chain(std::iter::once(std::mem::take(&mut self.readback)))
            .chain(self.depth_readback.take())
        {
            if raw.buffer != vk::Buffer::null() {
                unsafe { raw.release(&gpu.device) };
            }
        }
    }
    fn save_outputs(&mut self, executed: &mut Execution<'_>) {
        self.scratch
            .extend(executed.colour_gpu.take().map(Buffer::into_cached));
        self.scratch
            .extend(executed.depth_gpu.take().map(Buffer::into_cached));
    }
    fn release(&mut self, gpu: &Vk) {
        if self.in_flight {
            fatal_in_flight(vk::Result::NOT_READY);
        }
        self.release_fence_scratch(gpu);
        // Release only after all fences have been observed, including recovery.
        self.replay.take();
        for raw in self
            .scratch
            .drain(..)
            .chain(std::iter::once(std::mem::take(&mut self.staging)))
            .chain(std::iter::once(std::mem::take(&mut self.backup)))
            .chain(std::iter::once(std::mem::take(&mut self.readback)))
            .chain(self.depth_readback.take())
            .chain(
                self.snapshots
                    .drain(..)
                    .flatten()
                    .filter(|s| s.owned)
                    .map(|s| s.raw),
            )
        {
            if raw.buffer != vk::Buffer::null() {
                unsafe {
                    raw.release(&gpu.device);
                }
            }
        }
    }
}
struct Submission {
    objects: Objects,
    first: usize,
    last: usize,
    timing: Option<(std::time::Instant, u64)>,
}
#[derive(Default)]
struct JoinGroup {
    status: CachedBuffer,
    next_status: usize,
    submissions: Vec<Submission>,
    stopped: bool,
    eager: bool,
    // None until an eager offer or a policy-aware consumer join selects it.
    policy: Option<EagerSubmit>,
}

/// Selected once per draw engine. The default admits two outstanding queue
/// submissions per join group (one executing, one queued). Pending intervals
/// coalesce until a slot frees. While recording a pending group, a drained
/// queue receives each ready prefix immediately; `idle` and unbounded `all`
/// remain A/B arms.
/// All policies remain subject to the separate live-recording budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EagerSubmit {
    Off,
    Idle,
    Bounded,
    All,
}
impl EagerSubmit {
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("0") => Self::Off,
            Some("all") => Self::All,
            Some("idle") => Self::Idle,
            _ => Self::Bounded,
        }
    }
    fn in_flight_limit(self) -> Option<usize> {
        match self {
            Self::Bounded => Some(2),
            _ => None,
        }
    }
}
impl Default for EagerSubmit {
    fn default() -> Self {
        super::environment::settings().eager_submit
    }
}
impl JoinGroup {
    fn release(&mut self, gpu: &Vk) {
        if self.submissions.iter().any(|s| s.objects.in_flight) {
            fatal_in_flight(vk::Result::NOT_READY);
        }
        self.submissions.clear();
        let status = std::mem::take(&mut self.status);
        if status.buffer != vk::Buffer::null() {
            unsafe {
                status.release(&gpu.device);
            }
        }
    }
}

struct Execution<'a> {
    earlier_failed: bool,
    flags: Vec<u32>,
    depth: Option<Vec<u8>>,
    colour_gpu: Option<Buffer<'a>>,
    depth_gpu: Option<Buffer<'a>>,
    native_colour: Option<guest_surface::NativeSnapshot>,
    native_depth: Option<guest_surface::NativeSnapshot>,
}
type LaunchWrites = Vec<(usize, LaunchSource)>;
enum LaunchSource {
    Shared(std::sync::Arc<[u8]>),
    Inline { bytes: [u8; 64], len: usize },
}
impl LaunchSource {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Shared(bytes) => bytes,
            Self::Inline { bytes, len } => &bytes[..*len],
        }
    }
}
/// Immutable launch recipe for one queued draw. Shared canonical payloads are
/// written directly to batch staging; only compiler-owned pointers are fixed up.
pub struct LaunchSnapshot {
    size: usize,
    pub address: u64,
    /// (pointer word offset, target byte offset), relative to the launch.
    pub fixups: Vec<(usize, usize)>,
    writes: LaunchWrites,
}
fn launch_storage() -> &'static Mutex<reuse::Pool<(), LaunchWrites>> {
    static POOL: std::sync::OnceLock<Mutex<reuse::Pool<(), LaunchWrites>>> =
        std::sync::OnceLock::new();
    POOL.get_or_init(|| Mutex::new(reuse::Pool::new(1024 * 1024, 64)))
}
impl Drop for LaunchSnapshot {
    fn drop(&mut self) {
        let mut writes = std::mem::take(&mut self.writes);
        writes.clear();
        let capacity = writes.capacity();
        if capacity != 0 {
            // Replay still owns every source until the final command drop.
            let mut pool = launch_storage().lock().unwrap();
            drop(pool.put(
                (),
                writes,
                (capacity * std::mem::size_of::<(usize, LaunchSource)>()) as u64,
            ));
            drop(pool.end_submit());
        }
    }
}
impl LaunchSnapshot {
    pub fn new(
        size: usize,
        address: u64,
        fixups: Vec<(usize, usize)>,
        profile: &PreparationProfile,
    ) -> Self {
        let reused = launch_storage().lock().unwrap().take(());
        profile.count(
            if reused.is_some() {
                PrepCounter::LaunchStorageHits
            } else {
                PrepCounter::LaunchStorageMisses
            },
            1,
        );
        Self {
            size,
            address,
            fixups,
            writes: reused.unwrap_or_default(),
        }
    }

    pub fn len(&self) -> usize {
        self.size
    }
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Retain the immutable source, with no private copy or zeroed launch image.
    pub fn write(&mut self, offset: usize, bytes: std::sync::Arc<[u8]>) {
        if !bytes.is_empty() {
            self.insert(offset, LaunchSource::Shared(bytes));
        }
    }

    /// Small per-draw SGPR/prefix values live in the reused recipe allocation.
    pub fn write_bytes(&mut self, offset: usize, source: &[u8]) {
        if source.len() <= 64 {
            if !source.is_empty() {
                let mut bytes = [0; 64];
                bytes[..source.len()].copy_from_slice(source);
                self.insert(
                    offset,
                    LaunchSource::Inline {
                        bytes,
                        len: source.len(),
                    },
                );
            }
        } else {
            self.write(offset, source.into());
        }
    }

    pub fn write_words(&mut self, offset: usize, words: &[u32]) {
        if words.len() <= 16 {
            let mut bytes = [0; 64];
            for (dst, word) in bytes.chunks_exact_mut(4).zip(words) {
                dst.copy_from_slice(&word.to_le_bytes());
            }
            self.write_bytes(offset, &bytes[..words.len() * 4]);
        } else {
            self.write(offset, words.iter().flat_map(|w| w.to_le_bytes()).collect());
        }
    }

    fn insert(&mut self, offset: usize, source: LaunchSource) {
        let at = self.writes.partition_point(|(off, _)| *off < offset);
        self.writes.insert(at, (offset, source));
    }

    #[cfg(test)]
    pub(crate) fn from_bytes(bytes: Vec<u8>, address: u64, fixups: Vec<(usize, usize)>) -> Self {
        let mut launch = Self::new(bytes.len(), address, fixups, &PreparationProfile::default());
        launch.write(0, bytes.into());
        launch
    }

    fn relocate_into(
        &self,
        bytes: &mut [u8],
        address: u64,
        push: &mut [u8; 96],
    ) -> Result<(), String> {
        if bytes.len() != self.size {
            return Err("draw launch destination extent".into());
        }
        let mut end = 0;
        for (at, source) in &self.writes {
            let source = source.bytes();
            let next = at
                .checked_add(source.len())
                .filter(|&n| n <= bytes.len())
                .ok_or("draw launch source extent")?;
            if *at < end {
                return Err("draw launch overlapping sources".into());
            }
            // Only status, unwritten SGPRs and alignment gaps need zeroing.
            bytes[end..*at].fill(0);
            bytes[*at..next].copy_from_slice(source);
            end = next;
        }
        bytes[end..].fill(0);
        for &(at, target) in &self.fixups {
            if at.checked_add(8).is_none_or(|n| n > bytes.len()) || target >= bytes.len() {
                return Err("draw launch relocation extent".into());
            }
            bytes[at..at + 8].copy_from_slice(&(address + target as u64).to_le_bytes());
        }
        for at in [8, 16, 24, 40, 48, 80, 88] {
            let old = u64::from_le_bytes(push[at..at + 8].try_into().unwrap());
            if old == 0 && at == 48 {
                continue;
            }
            let offset = old
                .checked_sub(self.address)
                .filter(|n| *n < bytes.len() as u64)
                .ok_or("draw launch push outside snapshot")?;
            push[at..at + 8].copy_from_slice(&(address + offset).to_le_bytes());
        }
        Ok(())
    }
}
pub(super) struct Prepared {
    pub blend: vk::PipelineColorBlendAttachmentState,
    /// Per-location guest blend states of an MRT pipeline (S35 MRT); None
    /// for the single colour attachment, which uses `blend`.
    pub mrt_blend: Option<std::sync::Arc<[vk::PipelineColorBlendAttachmentState]>>,
    pub blend_constants: [f32; 4],
    pub stencil_reference: [u32; 2],
    /// Dynamic depth bounds of a pipeline created with the bounds test on.
    pub depth_bounds: Option<[f32; 2]>,
    pub profile_key: u64,
    pub guest_key: u64,
    pub textures: Option<texture::Descriptors>,
    pub pipeline: pipeline::PipelineRef,
    pub layout: vk::PipelineLayout,
    pub viewport: vk::Viewport,
    pub scissor: vk::Rect2D,
    pub push: [u8; 96],
    pub count: u32,
    pub instances: u32,
    pub vertex_prepass: Option<VertexPrepass>,
    pub launch: Option<LaunchSnapshot>,
}
pub(super) struct VertexPrepass {
    pub device: ash::Device,
    pub output: CachedBuffer,
    pub pipeline: pipeline::PipelineRef,
    pub layout: vk::PipelineLayout,
    pub groups: u32,
    /// Dispatch rows: one per draw instance.
    pub instances: u32,
}
impl Drop for VertexPrepass {
    fn drop(&mut self) {
        unsafe {
            std::mem::take(&mut self.output).release(&self.device);
        }
    }
}
impl Prepared {
    /// Runs outside the render pass. Its exports are private and complete before
    /// rasterization; all three coefficient reads use these identical bits.
    pub unsafe fn record_vertex_prepass(&self, d: &ash::Device, cmd: vk::CommandBuffer) {
        unsafe {
            self.record_vertex_prepass_push(d, cmd, &self.push);
        }
    }
    unsafe fn record_vertex_prepass_push(
        &self,
        d: &ash::Device,
        cmd: vk::CommandBuffer,
        push: &[u8; 96],
    ) {
        if let Some(p) = &self.vertex_prepass {
            unsafe {
                let before = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::HOST_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::ALL_COMMANDS | vk::PipelineStageFlags::HOST,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::DependencyFlags::empty(),
                    &before,
                    &[],
                    &[],
                );
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, p.pipeline.handle());
                // VS images (S35 ln21): the prepass runs the VS, so it reads
                // the VS set; its layout lists the COMPUTE stage too.
                if let Some(textures) = &self.textures {
                    textures.bind_at(d, cmd, p.layout, vk::PipelineBindPoint::COMPUTE);
                }
                d.cmd_push_constants(
                    cmd,
                    p.layout,
                    vk::ShaderStageFlags::VERTEX
                        | vk::ShaderStageFlags::FRAGMENT
                        | vk::ShaderStageFlags::COMPUTE,
                    0,
                    push,
                );
                d.cmd_dispatch(cmd, p.groups, p.instances, 1);
                let after = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE)];
                d.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &after,
                    &[],
                    &[],
                );
            }
        }
    }
    pub unsafe fn record(
        &self,
        d: &ash::Device,
        blend: Option<&ash::ext::extended_dynamic_state3::Device>,
        cmd: vk::CommandBuffer,
    ) {
        unsafe {
            self.record_push(d, blend, cmd, &self.push);
        }
    }
    unsafe fn record_push(
        &self,
        d: &ash::Device,
        blend: Option<&ash::ext::extended_dynamic_state3::Device>,
        cmd: vk::CommandBuffer,
        push: &[u8; 96],
    ) {
        unsafe {
            if let Some(textures) = &self.textures {
                textures.bind(d, cmd, self.layout);
            }
            d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline.handle());
            // Set all three states on EVERY draw, including replays and draws
            // sharing a handle. Never inherit values from a preceding draw.
            if let (Some(blend), Some(states)) = (blend, &self.mrt_blend) {
                // Every location of the MRT pipeline, unused ones included.
                let enables: Vec<_> = states.iter().map(|b| b.blend_enable).collect();
                let equations: Vec<_> = states
                    .iter()
                    .map(|b| {
                        vk::ColorBlendEquationEXT::default()
                            .src_color_blend_factor(b.src_color_blend_factor)
                            .dst_color_blend_factor(b.dst_color_blend_factor)
                            .color_blend_op(b.color_blend_op)
                            .src_alpha_blend_factor(b.src_alpha_blend_factor)
                            .dst_alpha_blend_factor(b.dst_alpha_blend_factor)
                            .alpha_blend_op(b.alpha_blend_op)
                    })
                    .collect();
                let masks: Vec<_> = states.iter().map(|b| b.color_write_mask).collect();
                blend.cmd_set_color_blend_enable(cmd, 0, &enables);
                blend.cmd_set_color_blend_equation(cmd, 0, &equations);
                blend.cmd_set_color_write_mask(cmd, 0, &masks);
            } else if let Some(blend) = blend {
                let b = self.blend;
                blend.cmd_set_color_blend_enable(cmd, 0, &[b.blend_enable]);
                blend.cmd_set_color_blend_equation(
                    cmd,
                    0,
                    &[vk::ColorBlendEquationEXT::default()
                        .src_color_blend_factor(b.src_color_blend_factor)
                        .dst_color_blend_factor(b.dst_color_blend_factor)
                        .color_blend_op(b.color_blend_op)
                        .src_alpha_blend_factor(b.src_alpha_blend_factor)
                        .dst_alpha_blend_factor(b.dst_alpha_blend_factor)
                        .alpha_blend_op(b.alpha_blend_op)],
                );
                blend.cmd_set_color_write_mask(cmd, 0, &[b.color_write_mask]);
            }
            d.cmd_set_viewport(cmd, 0, &[self.viewport]);
            d.cmd_set_scissor(cmd, 0, &[self.scissor]);
            d.cmd_set_blend_constants(cmd, &self.blend_constants);
            d.cmd_set_stencil_reference(
                cmd,
                vk::StencilFaceFlags::FRONT,
                self.stencil_reference[0],
            );
            d.cmd_set_stencil_reference(cmd, vk::StencilFaceFlags::BACK, self.stencil_reference[1]);
            d.cmd_set_depth_bias(cmd, 0.0, 0.0, 0.0);
            if let Some([min, max]) = self.depth_bounds {
                d.cmd_set_depth_bounds(cmd, min, max);
            }
            d.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::VERTEX
                    | vk::ShaderStageFlags::FRAGMENT
                    | vk::ShaderStageFlags::COMPUTE,
                0,
                push,
            );
            d.cmd_draw(cmd, self.count, self.instances, 0, 0);
        }
    }
}
pub(super) enum Command {
    SurfaceConversion(guest_surface::Conversion),
    Clear {
        buffer: vk::Buffer,
        offset: u64,
        len: usize,
    },
    Upload {
        buffer: vk::Buffer,
        offset: u64,
        bytes: Vec<u8>,
    },
    Load {
        front: vk::Image,
        scratch: vk::Image,
        initialized: bool,
        clear: bool,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        tiling: Option<TransferPlan>,
    },
    DepthLoad {
        publication_required: bool,
        image: vk::Image,
        format: DepthFormat,
        pixels: Vec<u8>,
        tiling: Option<TransferPlan>,
        width: u32,
        height: u32,
    },
    Draw {
        prepared: Prepared,
        source: vk::Image,
        image: vk::Image,
        renderpass: vk::RenderPass,
        framebuffer: vk::Framebuffer,
        width: u32,
        height: u32,
        status: (vk::Buffer, u64),
        depth_image: Option<vk::Image>,
    },
}
impl Command {
    fn needs_pipeline_compile(&self) -> bool {
        match self {
            Self::Draw { prepared, .. } => {
                prepared.pipeline.needs_compile()
                    || prepared
                        .vertex_prepass
                        .as_ref()
                        .is_some_and(|p| p.pipeline.needs_compile())
            }
            _ => false,
        }
    }
    fn references_buffer(&self, buffer: vk::Buffer) -> bool {
        match self {
            Self::Upload { buffer: used, .. } | Self::Clear { buffer: used, .. } => *used == buffer,
            Self::Draw {
                status, prepared, ..
            } => {
                status.0 == buffer
                    || prepared
                        .vertex_prepass
                        .as_ref()
                        .is_some_and(|p| p.output.buffer == buffer)
                    || prepared
                        .textures
                        .as_ref()
                        .is_some_and(|t| t.references_buffer(buffer))
            }
            Self::SurfaceConversion(work) => work.references_buffer(buffer),
            _ => false,
        }
    }
    fn written_range(&self) -> Option<(vk::Buffer, u64, usize)> {
        match self {
            Self::Upload {
                buffer,
                offset,
                bytes,
            } => Some((*buffer, *offset, bytes.len())),
            Self::Clear {
                buffer,
                offset,
                len,
            } => Some((*buffer, *offset, *len)),
            _ => None,
        }
    }
}
// Include zero fills: cancelled or replayed writes must invalidate the CPU's
// residency bookkeeping regardless of whether staging held any payload.
fn upload_ranges(commands: &[Command]) -> impl Iterator<Item = (vk::Buffer, u64, usize)> + '_ {
    commands.iter().filter_map(Command::written_range)
}

// A mirror upload can be ignored only if an earlier retained write establishes
// exactly those bytes and no intervening write overlaps them. Private launch
// records ensure shaders cannot modify these mirror bytes. Legacy draws keep
// their old shared status word and therefore invalidate this knowledge.
fn redundant_writes(commands: &[Command]) -> Vec<bool> {
    indexed_redundant_writes(commands, || {})
}

// Count ordered-map operations in tests without a clock or production overhead.
fn indexed_redundant_writes(commands: &[Command], mut operation: impl FnMut()) -> Vec<bool> {
    use std::collections::BTreeMap;
    use std::ops::Bound::{Excluded, Unbounded};

    // Retained nonempty intervals never overlap. Empty writes can coexist at
    // their endpoints, so key by both bounds rather than just the start.
    let mut known: BTreeMap<vk::Buffer, BTreeMap<(u64, u64), &Command>> = BTreeMap::new();
    commands
        .iter()
        .map(|c| {
            let Some((buffer, lo, len)) = c.written_range() else {
                if matches!(c, Command::Draw { prepared, .. } if prepared.launch.is_none()) {
                    known.clear();
                }
                return false;
            };
            let hi = lo + len as u64;
            operation();
            let writes = known.entry(buffer).or_default();
            operation();
            // Only the predecessor can contain this range. Never join adjacent
            // writes or retain fragments: the old algorithm discards an entire
            // prior write on any overlap, even when some bytes remain intact.
            let redundant =
                writes
                    .range(..=(lo, u64::MAX))
                    .next_back()
                    .is_some_and(|(&(a, z), old)| {
                        if z < hi {
                            return false;
                        }
                        let prior = match old {
                            Command::Upload { bytes, .. } => {
                                Some(&bytes[(lo - a) as usize..(hi - a) as usize])
                            }
                            _ => None,
                        };
                        match (c, prior) {
                            (Command::Upload { bytes, .. }, Some(prior)) => bytes == prior,
                            (Command::Upload { bytes, .. }, None) => bytes.iter().all(|v| *v == 0),
                            (Command::Clear { .. }, Some(prior)) => prior.iter().all(|v| *v == 0),
                            _ => true,
                        }
                    });
            if !redundant {
                // Visit overlaps from right to left, then remove each once.
                // Across the batch there are at most N insertions/removals,
                // each O(log N), including disjoint and nested write streams.
                loop {
                    operation();
                    let overlap = writes
                        .range((Unbounded, Excluded((hi, 0))))
                        .next_back()
                        .map(|(&range, _)| range)
                        .filter(|&(_, z)| z > lo);
                    let Some(range) = overlap else { break };
                    operation();
                    writes.remove(&range);
                }
                operation();
                writes.insert((lo, hi), c);
            }
            redundant
        })
        .collect()
}

// Frozen pre-index implementation: compare every result bit, including empty
// ranges, Clear/Upload equivalence and legacy Draw knowledge resets.
#[cfg(test)]
fn redundant_writes_oracle(commands: &[Command]) -> Vec<bool> {
    let mut known: Vec<&Command> = Vec::new();
    commands
        .iter()
        .map(|c| {
            let Some((buffer, lo, len)) = c.written_range() else {
                if matches!(c, Command::Draw { prepared, .. } if prepared.launch.is_none()) {
                    known.clear();
                }
                return false;
            };
            let hi = lo + len as u64;
            let redundant = known.iter().any(|old| {
                let (b, a, n) = old.written_range().unwrap();
                if b != buffer || a > lo || a + (n as u64) < hi {
                    return false;
                }
                let prior = match old {
                    Command::Upload { bytes, .. } => {
                        Some(&bytes[(lo - a) as usize..(hi - a) as usize])
                    }
                    _ => None,
                };
                match (c, prior) {
                    (Command::Upload { bytes, .. }, Some(prior)) => bytes == prior,
                    (Command::Upload { bytes, .. }, None) => bytes.iter().all(|v| *v == 0),
                    (Command::Clear { .. }, Some(prior)) => prior.iter().all(|v| *v == 0),
                    _ => true,
                }
            });
            if !redundant {
                known.retain(|old| {
                    let (b, a, n) = old.written_range().unwrap();
                    b != buffer || a >= hi || a + n as u64 <= lo
                });
                known.push(c);
            }
            redundant
        })
        .collect()
}
fn compatible_draws(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (
            Command::Draw {
                prepared: pa,
                source: sa,
                image: ia,
                width: wa,
                height: ha,
                depth_image: da,
                ..
            },
            Command::Draw {
                prepared: pb,
                source: sb,
                image: ib,
                width: wb,
                height: hb,
                depth_image: db,
                ..
            },
        ) => {
            pa.launch.is_some()
                && pb.launch.is_some()
                && wa == wb
                && ha == hb
                && da == db
                && sa == ib
                && ia == sb
        }
        _ => false,
    }
}
/// Only immutable preparation can move before a pass. A real heap change or
/// attachment LOAD remains an ordering boundary, including on prefix recovery.
fn render_groups(commands: &[Command], redundant: &[bool]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut adjacent = false;
    for (i, c) in commands.iter().enumerate() {
        if redundant[i] {
            continue;
        }
        if matches!(c, Command::Draw { .. }) {
            if adjacent && compatible_draws(&commands[*groups.last().unwrap().last().unwrap()], c) {
                groups.last_mut().unwrap().push(i);
            } else {
                groups.push(vec![i]);
            }
            adjacent = true;
        } else {
            adjacent = false;
        }
    }
    groups
}

// Only bytes first overwritten after a draw need an initial-value snapshot.
// Prefix uploads and fills restore everything they initialized before draw 0.
fn backup_ranges(commands: &[Command]) -> Vec<(vk::Buffer, u64, u64)> {
    let mut initialized = RecordingSpans::default();
    let mut ranges = RecordingSpans::default();
    let mut drawn = false;
    for c in commands {
        drawn |= matches!(c, Command::Draw { .. });
        if let Some((buffer, offset, len)) = c.written_range() {
            if drawn {
                ranges.insert_uninitialized(&initialized, buffer, offset, offset + len as u64);
            } else {
                initialized.insert(buffer, offset, offset + len as u64);
            }
        }
    }
    ranges
        .spans
        .into_iter()
        .map(|((b, lo), hi)| (b, lo, hi))
        .collect()
}
// A cancelled interval never replays its initial uploads. Preserve every write,
// including its initial prefix, so reverse cancellation restores its entry state.
fn interval_backup_ranges(commands: &[Command]) -> Vec<(vk::Buffer, u64, u64)> {
    let mut ranges = RecordingSpans::default();
    for (buffer, offset, len) in commands.iter().filter_map(Command::written_range) {
        ranges.insert(buffer, offset, offset + len as u64);
    }
    ranges
        .spans
        .into_iter()
        .map(|((b, lo), hi)| (b, lo, hi))
        .collect()
}
// The interval budget bounds simultaneously live work, independent of whether
// a scratch allocation is supplied by the idle pool or newly created.
fn scratch_bytes(bytes: usize) -> usize {
    bytes.max(4)
}
pub(super) fn recording_limit(heap: u64) -> usize {
    (heap / 4).clamp(768 * 1024 * 1024, 1024 * 1024 * 1024) as usize
}
#[derive(Clone, Default)]
struct RecordingOwners {
    images: std::collections::HashSet<vk::Image>,
    buffers: std::collections::HashSet<vk::Buffer>,
    textures: std::collections::HashSet<usize>,
}
impl RecordingOwners {
    fn image(&mut self, image: vk::Image, bytes: usize) -> usize {
        if image != vk::Image::null() && self.images.insert(image) {
            bytes
        } else {
            0
        }
    }
}
// Disjoint indexed spans. Each insertion visits only intersecting spans, never
// every initial upload. The union length is maintained as writes are appended.
#[derive(Default)]
struct RecordingSpans {
    spans: std::collections::BTreeMap<(vk::Buffer, u64), u64>,
    bytes: usize,
}
impl RecordingSpans {
    fn insert(&mut self, buffer: vk::Buffer, mut lo: u64, mut hi: u64) {
        if lo == hi {
            return;
        }
        if let Some((&(b, a), &z)) = self.spans.range(..=(buffer, lo)).next_back() {
            if b == buffer && z >= lo {
                self.spans.remove(&(b, a));
                self.bytes -= (z - a) as usize;
                lo = a;
                hi = hi.max(z);
            }
        }
        while let Some((&(b, a), &z)) = self.spans.range((buffer, lo)..).next() {
            if b != buffer || a > hi {
                break;
            }
            self.spans.remove(&(b, a));
            self.bytes -= (z - a) as usize;
            hi = hi.max(z);
        }
        self.bytes += (hi - lo) as usize;
        self.spans.insert((buffer, lo), hi);
    }
    fn insert_uninitialized(&mut self, initial: &Self, buffer: vk::Buffer, mut lo: u64, hi: u64) {
        if let Some((&(b, _), &z)) = initial.spans.range(..=(buffer, lo)).next_back() {
            if b == buffer {
                lo = lo.max(z).min(hi);
            }
        }
        for (&(_, a), &z) in initial.spans.range((buffer, lo)..(buffer, hi)) {
            if lo < a {
                self.insert(buffer, lo, a);
            }
            lo = lo.max(z).min(hi);
        }
        if lo < hi {
            self.insert(buffer, lo, hi);
        }
    }
}
#[derive(Default)]
struct ActiveCharge {
    scanned: usize,
    bytes: usize,
    loads: [usize; 2], // faithful / retaining, selected once at sealing
    staging: usize,
    launches: usize,
    drawn: bool,
    initial: RecordingSpans,
    rollback: RecordingSpans,
}
impl ActiveCharge {
    fn total(&self, retaining: bool) -> usize {
        if self.scanned == 0 {
            return 0;
        }
        // Launch staging retains its existing size classes and replay reserve.
        let staging = self
            .staging
            .next_multiple_of(8)
            .saturating_add(self.launches)
            .max(8);
        self.bytes
            .saturating_add(self.loads[usize::from(retaining)])
            .saturating_add(scratch_bytes(self.rollback.bytes))
            .saturating_add(reuse::buffer_capacity(staging).unwrap_or(staging))
    }
}
#[derive(Default)]
struct RecordingCharge {
    sealed_bytes: usize,
    texture_bytes: usize,
    attachment_image_bytes: usize,
    seen: RecordingOwners,
    sealed_seen: RecordingOwners,
    sealed_classes: [usize; 2],
    active: ActiveCharge,
}
impl Vk {
    /// Seal only; queue submission and host completion belong to the consumer.
    pub fn seal_interval(
        &self,
        pixels: usize,
        destinations: [Option<ImportedRange>; 2],
        held_depth: Option<(SurfaceResult, ImportedRange)>,
        retaining: bool,
    ) -> Result<usize, String> {
        self.seal_interval_planes(pixels, destinations, Vec::new(), held_depth, retaining)
    }
    pub fn seal_interval_planes(
        &self,
        pixels: usize,
        destinations: [Option<ImportedRange>; 2],
        depth_planes: Vec<(usize, ImportedRange, bool)>,
        held_depth: Option<(SurfaceResult, ImportedRange)>,
        retaining: bool,
    ) -> Result<usize, String> {
        self.seal_interval_with_depth(
            pixels,
            destinations,
            depth_planes,
            held_depth,
            retaining,
            false,
        )
    }

    /// Retain a depth preimage without changing any publication destination.
    pub fn seal_interval_with_depth(
        &self,
        pixels: usize,
        destinations: [Option<ImportedRange>; 2],
        depth_planes: Vec<(usize, ImportedRange, bool)>,
        held_depth: Option<(SurfaceResult, ImportedRange)>,
        retaining: bool,
        retain_depth: bool,
    ) -> Result<usize, String> {
        self.seal_interval_with_attachments(
            pixels,
            destinations,
            depth_planes,
            held_depth,
            retaining,
            false,
            retain_depth,
        )
    }

    /// Keep immutable native preimages alongside eager guest publication.
    pub fn seal_interval_with_attachments(
        &self,
        pixels: usize,
        destinations: [Option<ImportedRange>; 2],
        depth_planes: Vec<(usize, ImportedRange, bool)>,
        held_depth: Option<(SurfaceResult, ImportedRange)>,
        retaining: bool,
        retain_colour: bool,
        retain_depth: bool,
    ) -> Result<usize, String> {
        let batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
        if batch.commands.is_empty() {
            return Ok(batch.sealed.len());
        }
        if batch.sealed.len() >= MAX_INTERVALS {
            return Err("interval recording budget requires completion".into());
        }
        let ordinal = batch.sealed.len();
        let plans: Vec<_> = if retaining || retain_colour || retain_depth {
            batch
                .commands
                .iter()
                .filter_map(|c| match c {
                    Command::Load {
                        tiling: Some(p), ..
                    } if retaining || retain_colour => Some((0, p.clone(), None)),
                    Command::DepthLoad {
                        tiling: Some(p),
                        format,
                        ..
                    } if retaining || retain_depth => Some((1, p.clone(), Some(*format))),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        drop(batch);
        let mut native = [None, None];
        let mut native_estimate = 0usize;
        for (plane, plan, format) in plans {
            let profile = &self.lane.preparation_profile;
            let started = profile.enabled().then(std::time::Instant::now);
            let reservation = if plane == 1 && !retaining {
                self.reserve_rendered_depth(&plan, format.unwrap())
            } else {
                self.reserve_native_surface(&plan, format)
            };
            if let Some(started) = started {
                profile.count(PrepCounter::NativeSurfaceReservations, 1);
                profile.count(
                    PrepCounter::NativeSurfaceReservationNs,
                    started.elapsed().as_nanos() as u64,
                );
            }
            match reservation {
                Ok(token) => {
                    native[plane] = Some(token);
                    native_estimate += scratch_bytes(plan.tiled_bytes())
                        + if retaining { plan.linear_bytes() } else { 0 };
                }
                Err(error) => {
                    for token in native.into_iter().flatten() {
                        self.discard_surface(token);
                    }
                    return Err(error);
                }
            }
        }
        // No ownership moves until every fallible native reservation succeeds.
        let mut batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
        self.update_recording_charge(&mut batch);
        let mut transferred_image_bytes = 0;
        for c in &batch.commands {
            if let Command::DepthLoad {
                image,
                width,
                height,
                format,
                ..
            } = c
            {
                if native[1]
                    .and_then(|token| {
                        self.native_image(SurfaceSource::Native(token))
                            .ok()
                            .flatten()
                    })
                    .is_some_and(|(retained, _, _)| {
                        retained == *image && *image != vk::Image::null()
                    })
                {
                    let bytes = *width as usize * *height as usize * format.bytes();
                    native_estimate += bytes;
                    transferred_image_bytes += bytes;
                }
            }
        }
        batch.recording.attachment_image_bytes = batch
            .recording
            .attachment_image_bytes
            .saturating_sub(transferred_image_bytes);
        let seen = &mut batch.recording.seen;
        let native_bytes: usize = native
            .iter()
            .flatten()
            .map(|&token| self.surface_recording_bytes(token, &mut seen.buffers, &mut seen.images))
            .sum();
        let charge = batch
            .recording
            .active
            .total(retaining)
            .saturating_sub(native_estimate)
            .saturating_add(native_bytes)
            .saturating_add(pixels);
        batch.recording.sealed_bytes = batch.recording.sealed_bytes.saturating_add(charge);
        batch.recording.sealed_seen = batch.recording.seen.clone();
        batch.recording.sealed_classes = [
            batch.recording.texture_bytes,
            batch.recording.attachment_image_bytes,
        ];
        batch.recording.active = ActiveCharge::default();
        let mut commands = std::mem::replace(
            &mut batch.commands,
            command_storage()
                .lock()
                .unwrap()
                .take(())
                .unwrap_or_default(),
        );
        if destinations[1].is_some() || !depth_planes.is_empty() {
            // Prefix replay drops speculative destinations. Preserve their
            // publication obligation in the immutable LOAD through recovery.
            for command in &mut commands {
                if let Command::DepthLoad {
                    publication_required,
                    ..
                } = command
                {
                    *publication_required = true;
                }
            }
        }
        if let Some(depth) = batch.depth.take() {
            batch.owners.push(depth);
        }
        batch.framebuffers.clear();
        batch.sealed.push(std::sync::Arc::new(SealedInterval {
            cold_pipelines: commands.iter().any(Command::needs_pipeline_compile),
            commands,
            pixels,
            destinations,
            depth_planes,
            held_depth,
            retaining,
            native,
            state: Mutex::new(IntervalState::Sealed),
        }));
        Ok(ordinal)
    }

    pub fn sealed_native_surfaces(&self, ordinal: usize) -> [Option<SurfaceResult>; 2] {
        self.lane.batch.lock().unwrap().sealed[ordinal].native
    }

    /// Poll admission for a sealed tail, including between seals. Results and
    /// publication bookkeeping belong to a join; a poll never observes status.
    pub fn eager_submission_ready(&self, policy: EagerSubmit) -> bool {
        let batch = self.lane.batch.lock().unwrap();
        if policy == EagerSubmit::Off || !batch.enabled || batch.executing_intervals {
            return false;
        }
        if !batch
            .sealed
            .last()
            .is_some_and(|i| matches!(*i.state.lock().unwrap(), IntervalState::Sealed))
        {
            return false;
        }
        // A cold eager prefix would compile alone before later draws (and
        // their vertex prepasses) are even prepared. Collect cold work until
        // the ordinary consumer join can compile the whole group together.
        // Warm intervals retain eager submission and overlap.
        if batch
            .sealed
            .iter()
            .any(|i| i.cold_pipelines && i.commands.iter().any(Command::needs_pipeline_compile))
        {
            return false;
        }
        let Some(group) = &batch.join else {
            return true;
        };
        if group.stopped {
            return false;
        }
        match policy {
            EagerSubmit::Off => false,
            EagerSubmit::Idle => self.group_idle(group),
            EagerSubmit::Bounded => {
                // Queue order makes one fence sufficient: if the Nth newest
                // unobserved owner signalled, fewer than N can still be busy.
                // Pressure reclamation may already have completed some owners.
                group
                    .submissions
                    .iter()
                    .rev()
                    .filter(|s| s.objects.in_flight)
                    .nth(policy.in_flight_limit().unwrap() - 1)
                    .is_none_or(|s| !self.submission_outstanding(s))
            }
            EagerSubmit::All => true,
        }
    }

    fn group_idle(&self, group: &JoinGroup) -> bool {
        // All submissions use the same queue. Its newest fence covers the
        // earlier prefix; an already observed owner needs no further poll.
        group
            .submissions
            .last()
            .is_none_or(|s| !self.submission_outstanding(s))
    }

    /// Eager recording is best effort. A failure stops this group until its
    /// ordinary join retries, so allocation pressure keeps the S1 error path.
    /// The runtime calls this only in faithful mode, after pinning its tokens.
    pub fn submit_sealed(&self, policy: EagerSubmit) -> usize {
        let _queue = self.submission.lock().unwrap();
        if !self.eager_submission_ready(policy) {
            return self.submitted_interval_count();
        }
        let (intervals, mut group) = {
            let mut batch = self.lane.batch.lock().unwrap();
            (batch.sealed.clone(), batch.join.take().unwrap_or_default())
        };
        group.policy = Some(policy);
        let recorded = (|| {
            self.prepare_group(&mut group)?;
            self.record_intervals(&intervals, &mut group)?;
            self.submit_recorded(&intervals, &mut group)
        })();
        if recorded.is_err() {
            for interval in &intervals {
                let mut state = interval.state.lock().unwrap();
                if matches!(*state, IntervalState::Recorded(_)) {
                    state.release(self);
                }
            }
            // Idle flushes may have submitted part of this offer already.
            // Preserve its status slices; only unsubmitted recordings roll back.
            group.next_status = intervals
                .iter()
                .take_while(|i| {
                    matches!(
                        *i.state.lock().unwrap(),
                        IntervalState::Submitted(..) | IntervalState::Observed(_)
                    )
                })
                .map(|i| interval_draws(i))
                .sum();
            group.stopped = true;
        }
        group.eager |= !group.submissions.is_empty();
        self.lane.batch.lock().unwrap().join = Some(group);
        self.submitted_interval_count()
    }

    pub fn submitted_interval_count(&self) -> usize {
        self.lane
            .batch
            .lock()
            .unwrap()
            .sealed
            .iter()
            .take_while(|i| {
                matches!(
                    *i.state.lock().unwrap(),
                    IntervalState::Submitted(..) | IntervalState::Observed(_)
                )
            })
            .count()
    }

    /// Diagnostic polling never observes an owner or reads guest bytes/status.
    pub fn outstanding_intervals(&self) -> usize {
        let batch = self.lane.batch.lock().unwrap();
        let Some(group) = &batch.join else { return 0 };
        group
            .submissions
            .iter()
            .filter(|s| self.submission_outstanding(s))
            .map(|s| s.last - s.first + 1)
            .sum()
    }

    fn outstanding_submissions(&self, group: &JoinGroup) -> usize {
        group
            .submissions
            .iter()
            .filter(|s| self.submission_outstanding(s))
            .count()
    }

    fn submission_outstanding(&self, submission: &Submission) -> bool {
        submission.objects.in_flight
            && match unsafe { self.device.get_fence_status(submission.objects.fence) } {
                Ok(ready) => !ready,
                Err(error) => fatal_in_flight(error),
            }
    }

    fn outstanding_interval_ranges(&self) -> Vec<(usize, usize)> {
        let batch = self.lane.batch.lock().unwrap();
        let Some(group) = &batch.join else {
            return vec![];
        };
        group
            .submissions
            .iter()
            .filter(|s| self.submission_outstanding(s))
            .map(|s| (s.first, s.last + 1))
            .collect()
    }

    fn prepare_group(&self, group: &mut JoinGroup) -> Result<(), String> {
        if group.status.buffer == vk::Buffer::null() {
            group.status = Buffer::scratch(
                self,
                MAX_INTERVALS * MAX_INTERVAL_DRAWS * 4,
                vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::STORAGE_BUFFER
                    | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            )?
            .into_cached();
        }
        Ok(())
    }

    pub(super) unsafe fn retire_buffer(&self, heap: CachedBuffer) {
        let mut batch = self.lane.batch.lock().expect("batch poisoned");
        if batch.references_buffer(heap.buffer) {
            // finish_batch holds these allocations through its submission fence
            // and any prefix replay. Cancellation releases unsubmitted users.
            batch.retired.push(heap);
        } else {
            batch.invalid_uploads.retain(|r| r.0 != heap.buffer);
            unsafe {
                heap.release(&self.device);
            }
        }
    }

    /// Imported faithful LOAD: one raw baseline, one raw readback and two
    /// linear conversion buffers. Empty CPU pixels allocate no upload snapshot.
    /// Scratch uses exact-sized pool entries, charged once for its live extent.
    pub fn attachment_recording_bytes(tiled: usize, linear: usize) -> usize {
        scratch_bytes(tiled)
            .saturating_mul(2)
            .saturating_add(scratch_bytes(linear))
    }
    pub fn recording_budget_bytes(&self) -> usize {
        recording_limit(*self.recording_heap_bytes.lock().unwrap())
    }
    pub fn recording_budget_accepts(&self, additional: usize) -> bool {
        let limit = self.recording_budget_bytes();
        if self.recorded_bytes().saturating_add(additional) <= limit {
            return true;
        }
        // Poll only under pressure. No waits, status reads, publication or
        // texture completion: those remain exclusively the ordinary join's job.
        self.release_signalled_scratch();
        self.recorded_bytes().saturating_add(additional) <= limit
    }
    fn release_signalled_scratch(&self) {
        let _queue = self.submission.lock().unwrap();
        let mut batch = self.lane.batch.lock().unwrap();
        let Batch { sealed, join, .. } = &mut *batch;
        let Some(group) = join else { return };
        let mut released = 0;
        for submission in &mut group.submissions {
            if self.submission_outstanding(submission) {
                continue;
            }
            // The status poll above observed success. Complete the owner here,
            // once, so its fence returns to the reuse cache; the later join
            // skips owners that are no longer in flight.
            if submission.objects.in_flight {
                submission.objects.completed();
            }
            for interval in &sealed[submission.first..=submission.last] {
                let mut state = interval.state.lock().unwrap();
                if matches!(*state, IntervalState::Submitted(..)) {
                    let IntervalState::Submitted(mut r, _) =
                        std::mem::replace(&mut *state, IntervalState::Sealed)
                    else {
                        unreachable!()
                    };
                    r.in_flight = false;
                    *state = IntervalState::Observed(r);
                }
                if let IntervalState::Observed(r) = &mut *state {
                    released += r.release_fence_scratch(self);
                }
            }
        }
        batch.recording.sealed_bytes = batch.recording.sealed_bytes.saturating_sub(released);
        batch.stats.signalled_scratch_bytes += released as u64;
    }
    pub fn recorded_bytes(&self) -> usize {
        let mut batch = self.lane.batch.lock().expect("batch poisoned");
        self.update_recording_charge(&mut batch);
        batch
            .recording
            .sealed_bytes
            .saturating_add(batch.recording.active.total(false))
    }
    /// Disjoint credit classes after allocation-identity deduplication. Retained
    /// native images/baselines are exclusively in the residency ceiling.
    pub fn recording_credit_bytes(&self) -> [usize; 3] {
        let total = self.recorded_bytes();
        let batch = self.lane.batch.lock().unwrap();
        let textures = batch.recording.texture_bytes;
        let images = batch.recording.attachment_image_bytes;
        [
            textures,
            images,
            total.saturating_sub(textures).saturating_sub(images),
        ]
    }
    fn update_recording_charge(&self, batch: &mut Batch) {
        let first = batch.sealed.is_empty();
        let charge = &mut batch.recording;
        let seen = &mut charge.seen;
        let active = &mut charge.active;
        for c in &batch.commands[active.scanned..] {
            active.scanned += 1;
            active.drawn |= matches!(c, Command::Draw { .. });
            if let Some((buffer, lo, len)) = c.written_range() {
                let hi = lo + len as u64;
                if !first {
                    active.rollback.insert(buffer, lo, hi);
                } else if active.drawn {
                    active
                        .rollback
                        .insert_uninitialized(&active.initial, buffer, lo, hi);
                } else {
                    active.initial.insert(buffer, lo, hi);
                }
            }
            match c {
                Command::Upload { bytes, .. } => {
                    active.bytes = active.bytes.saturating_add(bytes.len());
                    active.staging = active
                        .staging
                        .next_multiple_of(4)
                        .saturating_add(bytes.len());
                }
                Command::Load {
                    pixels,
                    tiling,
                    front,
                    scratch,
                    width,
                    height,
                    clear,
                    ..
                } => {
                    // An untiled non-clear LOAD carries exactly one linear image
                    // (load_target_data checks the extent per colour format).
                    // Private clears are BGRA8 depth-only scratch.
                    let linear = if tiling.is_none() && !*clear {
                        pixels.len()
                    } else {
                        *width as usize
                            * *height as usize
                            * tiling.as_ref().map_or(4, |p| p.colour.bytes())
                    };
                    let images = seen.image(*front, linear) + seen.image(*scratch, linear);
                    active.bytes = active.bytes.saturating_add(images);
                    charge.attachment_image_bytes += images;
                    for retaining in [false, true] {
                        let n = usize::from(retaining);
                        active.loads[n] = active.loads[n].saturating_add(
                            self.load_recording_bytes(pixels, tiling.as_ref(), linear, retaining),
                        );
                    }
                    active.staging = active
                        .staging
                        .next_multiple_of(4)
                        .saturating_add(pixels.len());
                }
                Command::DepthLoad {
                    pixels,
                    tiling,
                    image,
                    width,
                    height,
                    format,
                    ..
                } => {
                    let linear = *width as usize * *height as usize * format.bytes();
                    let images = seen.image(*image, linear);
                    active.bytes = active.bytes.saturating_add(images);
                    charge.attachment_image_bytes += images;
                    for retaining in [false, true] {
                        let n = usize::from(retaining);
                        active.loads[n] = active.loads[n].saturating_add(
                            self.load_recording_bytes(pixels, tiling.as_ref(), linear, retaining),
                        );
                    }
                    active.staging = active
                        .staging
                        .next_multiple_of(4)
                        .saturating_add(pixels.len());
                }
                Command::Draw { prepared, .. } => {
                    if let Some(l) = &prepared.launch {
                        active.bytes = active.bytes.saturating_add(l.len());
                        active.launches =
                            active.launches.saturating_add(l.len().next_multiple_of(8));
                    }
                    if let Some(p) = &prepared.vertex_prepass {
                        if seen.buffers.insert(p.output.buffer) {
                            active.bytes = active.bytes.saturating_add(p.output.size);
                        }
                    }
                    let textures = prepared
                        .textures
                        .as_ref()
                        .map_or(0, |t| t.pending_bytes(&mut seen.textures));
                    active.bytes = active.bytes.saturating_add(textures);
                    charge.texture_bytes += textures;
                    if let Some(textures) = &prepared.textures {
                        for source in textures.retained_sources() {
                            active.bytes =
                                active.bytes.saturating_add(self.surface_recording_bytes(
                                    source,
                                    &mut seen.buffers,
                                    &mut seen.images,
                                ));
                        }
                    }
                }
                Command::SurfaceConversion(work) => {
                    active.bytes = active
                        .bytes
                        .saturating_add(work.pending_bytes(&mut seen.buffers));
                }
                Command::Clear { .. } => (),
            }
        }
    }
    fn load_recording_bytes(
        &self,
        pixels: &[u8],
        plan: Option<&TransferPlan>,
        linear: usize,
        retaining: bool,
    ) -> usize {
        let mut bytes = pixels.len();
        if let Some(p) = plan {
            let tiled = p.tiled_bytes();
            let native = p
                .native_source()
                .and_then(|s| self.native_image(s).ok().flatten())
                .is_some();
            // Native reservation owns the sole baseline and image. Completion
            // borrows that baseline; it does not allocate another snapshot.
            if retaining || p.source.is_some() || !p.plane_sources.is_empty() {
                bytes = bytes.saturating_add(scratch_bytes(tiled));
            }
            // The ordered LOAD and STORE share one linear workspace. Native
            // inputs need it only for STORE; retaining needs it only for LOAD.
            if !native || !retaining {
                bytes = bytes.saturating_add(scratch_bytes(p.linear_bytes()));
            }
            if p.depth_clear.is_some() && (!native || !retaining) {
                bytes = bytes.saturating_add(scratch_bytes(tiled));
            }
            if retaining {
                bytes = bytes.saturating_add(linear); // one private native image
            } else {
                bytes = bytes.saturating_add(scratch_bytes(tiled));
            }
        } else if !retaining {
            bytes = bytes.saturating_add(scratch_bytes(linear));
        }
        bytes
    }

    pub fn discard_unfinished_draw(&self) -> bool {
        let mut batch = self.lane.batch.lock().expect("batch poisoned");
        let keep = batch
            .commands
            .iter()
            .rposition(|c| matches!(c, Command::Draw { .. }))
            .map_or(0, |i| i + 1);
        let changed = batch.commands.len() != keep;
        let uninitialized_load = batch.commands[keep..].iter().any(|c| {
            matches!(
                c,
                Command::Load {
                    initialized: false,
                    ..
                }
            )
        });
        let removed: Vec<_> = upload_ranges(&batch.commands[keep..]).collect();
        batch.invalid_uploads.extend(removed);
        batch.commands.truncate(keep);
        if changed {
            batch.recording.active = ActiveCharge::default();
            batch.recording.seen = batch.recording.sealed_seen.clone();
            [
                batch.recording.texture_bytes,
                batch.recording.attachment_image_bytes,
            ] = batch.recording.sealed_classes;
        }
        if !batch
            .commands
            .iter()
            .any(|c| matches!(c, Command::DepthLoad { .. }))
        {
            batch.framebuffers.clear();
            batch.depth = None;
        }
        drop(batch);
        if uninitialized_load {
            if let Some(target) = self.lane.target_cache.lock().unwrap().active.as_mut() {
                target.initialized = false;
            }
        }
        changed
    }

    pub fn take_invalidated_uploads(&self, heap: &Buffer<'_>) -> Vec<(usize, usize)> {
        let mut batch = self.lane.batch.lock().expect("batch poisoned");
        let mut invalid = Vec::new();
        batch.invalid_uploads.retain(|&(buffer, offset, len)| {
            if buffer == heap.buffer {
                invalid.push((offset as usize, len));
                false
            } else {
                true
            }
        });
        invalid
    }

    pub fn deferred(&self) -> bool {
        self.lane.batch.lock().expect("batch poisoned").enabled
    }
    pub fn set_deferred(&self, enabled: bool) {
        self.lane.batch.lock().expect("batch poisoned").enabled = enabled;
    }
    pub fn phase_stats(&self) -> PhaseStats {
        let mut stats = self.lane.batch.lock().expect("batch poisoned").stats;
        stats.buffer_allocs = self
            .lane
            .buffer_allocs
            .load(std::sync::atomic::Ordering::Relaxed);
        stats.buffer_alloc_us = self
            .lane
            .buffer_alloc_us
            .load(std::sync::atomic::Ordering::Relaxed);
        stats.command_lifecycle = *self.lane.command_profile.lock().unwrap();
        stats
    }
    // Submit end and device teardown must not strand an interval. The runtime
    // normally joins first; release builds defensively use discard on violation.
    pub(super) fn discard_intervals_at_boundary(&self) {
        let pending = {
            let batch = self.lane.batch.lock().unwrap();
            !batch.sealed.is_empty() || batch.join.is_some()
        };
        if pending {
            self.discard_batch();
        }
        debug_assert!(self.lane.batch.lock().unwrap().sealed.is_empty());
    }
    pub fn discard_batch(&self) {
        let _queue = self.submission.lock().unwrap();
        let (intervals, mut group) = {
            let mut b = self.lane.batch.lock().unwrap();
            (b.sealed.clone(), b.join.take().unwrap_or_default())
        };
        self.observe_intervals(&intervals, &mut group);
        // Discard deliberately reads no status and performs no recovery.
        for interval in &intervals {
            interval.state.lock().unwrap().release(self);
        }
        group.release(self);
        {
            let mut surfaces = self.lane.guest_surfaces.lock().unwrap();
            for token in intervals
                .iter()
                .flat_map(|i| i.native.into_iter().flatten())
            {
                surfaces.retire(token);
            }
        }
        let mut b = self.lane.batch.lock().expect("batch poisoned");
        let invalid: Vec<_> = b
            .recorded_commands()
            .filter_map(Command::written_range)
            .collect();
        b.invalid_uploads.extend(invalid);
        b.recording = RecordingCharge::default();
        b.commands.clear();
        b.sealed.clear();
        b.framebuffers.clear();
        b.owners.clear();
        b.depth = None;
        let targets = std::mem::take(&mut b.retired_targets);
        let retired = std::mem::take(&mut b.retired);
        for heap in retired {
            b.invalid_uploads.retain(|r| r.0 != heap.buffer);
            unsafe {
                heap.release(&self.device);
            }
        }
        drop(b);
        drop(intervals);
        let mut cache = self.lane.target_cache.lock().unwrap();
        if let Some(target) = cache.active.as_mut() {
            target.initialized = false;
        }
        for target in targets {
            self.recycle_target(&mut cache, target);
        }
        drop(cache);
        self.collect_published_surfaces();
    }

    /// Drain into one primary command buffer, including uploads, colour LOAD,
    /// draws, per-draw status capture and final readback, with one fence wait.
    /// On error, the extra wait replays only the good prefix. No speculative
    /// attachment result is ever published to the guest.
    pub fn finish_batch(&self, pixels: &mut [u8]) -> Result<BatchResult, String> {
        self.finish_batch_publishing(pixels, [None, None], None)
    }
    /// Destinations have already passed the runtime's publication MAP checks.
    /// GPU status predication permits publication in the draw command buffer;
    /// failures retain private outputs for the ordinary valid-prefix path.
    /// Held depth is already validated and publishes before the new LOADs.
    pub fn finish_batch_publishing(
        &self,
        pixels: &mut [u8],
        destinations: [Option<ImportedRange>; 2],
        held_depth: Option<(SurfaceResult, ImportedRange)>,
    ) -> Result<BatchResult, String> {
        self.finish_batch_mode(pixels, destinations, held_depth, false)
    }
    pub fn finish_batch_planes(
        &self,
        pixels: &mut [u8],
        colour: Option<ImportedRange>,
        depth_planes: Vec<(usize, ImportedRange, bool)>,
    ) -> Result<BatchResult, String> {
        if !self
            .lane
            .batch
            .lock()
            .map_err(|_| "batch poisoned")?
            .sealed
            .is_empty()
        {
            return Err("sealed intervals require complete_for_host_consumer".into());
        }
        self.seal_interval_planes(pixels.len(), [colour, None], depth_planes, None, false)?;
        let mut completed = self.complete_for_host_consumer()?;
        let Some(completed) = completed.pop() else {
            return Ok(empty_result());
        };
        pixels.copy_from_slice(&completed.pixels);
        Ok(completed.result)
    }
    /// The caller has proved that the interval has no unpublished Z/S/metadata
    /// writes. Keep LOAD, status and prefix recovery, but omit the depth STORE.
    /// Explicit publication destinations always override this hint.
    pub fn omit_unchanged_depth_publication(&self) {
        let mut batch = self.lane.batch.lock().expect("batch poisoned");
        for command in &mut batch.commands {
            if let Command::DepthLoad {
                publication_required,
                ..
            } = command
            {
                *publication_required = false;
            }
        }
    }
    /// Complete and validate a prefix, retaining its native attachment versions.
    /// None means admission was refused before consuming any commands. The
    /// caller must retry admission after reclaiming safe content, or finish
    /// through ordinary publication. Completion errors still propagate.
    pub fn finish_batch_retaining(&self) -> Result<Option<BatchResult>, String> {
        if !self
            .lane
            .batch
            .lock()
            .map_err(|_| "batch poisoned")?
            .sealed
            .is_empty()
        {
            return Err("sealed intervals require complete_for_host_consumer".into());
        }
        if self.seal_interval(0, [None, None], None, true).is_err() {
            return Ok(None);
        }
        Ok(Some(
            self.complete_for_host_consumer()?
                .pop()
                .map_or_else(empty_result, |completed| completed.result),
        ))
    }
    fn finish_batch_mode(
        &self,
        pixels: &mut [u8],
        destinations: [Option<ImportedRange>; 2],
        held_depth: Option<(SurfaceResult, ImportedRange)>,
        retaining: bool,
    ) -> Result<BatchResult, String> {
        if !self
            .lane
            .batch
            .lock()
            .map_err(|_| "batch poisoned")?
            .sealed
            .is_empty()
        {
            return Err("sealed intervals require complete_for_host_consumer".into());
        }
        self.seal_interval(pixels.len(), destinations, held_depth, retaining)?;
        let mut completed = self.complete_for_host_consumer()?;
        let Some(completed) = completed.pop() else {
            return Ok(empty_result());
        };
        pixels.copy_from_slice(&completed.pixels);
        Ok(completed.result)
    }

    /// Observe the complete speculative group, read status once, then restore
    /// and recover in ONE backward pass. Runtime resolution remains forward.
    pub fn complete_for_host_consumer(&self) -> Result<Vec<CompletedInterval>, String> {
        self.complete_for_host_consumer_inner(None)
    }

    /// Select recording-boundary submission even when no eager offer was
    /// admitted. The caller must pin every interval's surfaces through the join.
    pub fn complete_for_host_consumer_with_policy(
        &self,
        policy: EagerSubmit,
    ) -> Result<Vec<CompletedInterval>, String> {
        self.complete_for_host_consumer_inner(Some(policy))
    }

    fn complete_for_host_consumer_inner(
        &self,
        policy: Option<EagerSubmit>,
    ) -> Result<Vec<CompletedInterval>, String> {
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        self.lane.wait_attribution.lock().unwrap().join(
            self.submitted_interval_count(),
            self.outstanding_interval_ranges(),
        );
        let (intervals, enabled, owners, depth, retired, targets, mut group) = {
            let mut batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
            if !batch.commands.is_empty() {
                return Err("unsealed current interval".into());
            }
            batch.framebuffers.clear();
            let enabled = batch.enabled;
            batch.enabled = false;
            batch.executing_intervals = true;
            batch.recording = RecordingCharge::default();
            (
                batch.sealed.clone(),
                enabled,
                std::mem::take(&mut batch.owners),
                batch.depth.take(),
                std::mem::take(&mut batch.retired),
                std::mem::take(&mut batch.retired_targets),
                batch.join.take().unwrap_or_default(),
            )
        };
        if let Some(policy) = policy {
            group.policy = Some(policy);
        }
        let result = (|| {
            if intervals.is_empty() {
                return Ok(vec![]);
            }
            self.prepare_group(&mut group)?;
            let recorded = self.record_intervals(&intervals, &mut group);
            let mut completed = Vec::with_capacity(intervals.len());
            if recorded.is_err() {
                // An eager prefix may already have escaped. Observe all of it
                // before reading status, then resolve it backwards exactly once.
                // Only the unsubmitted tail uses the single-interval fallback.
                self.observe_intervals(&intervals, &mut group);
                let prefix = intervals
                    .iter()
                    .take_while(|i| matches!(*i.state.lock().unwrap(), IntervalState::Observed(_)))
                    .count();
                let offset: usize = intervals[..prefix].iter().map(|i| interval_draws(i)).sum();
                // Partial tail recordings never escaped. Return their scratch
                // and command pools before prefix recovery needs those resources.
                for interval in &intervals[prefix..] {
                    interval.state.lock().unwrap().release(self);
                }
                if prefix != 0 {
                    let flags = self.read_group_status(&mut group, offset)?;
                    for interval in intervals[..prefix].iter().rev() {
                        let mut state = interval.state.lock().unwrap();
                        let IntervalState::Observed(r) = &mut *state else {
                            unreachable!()
                        };
                        self.process_interval(interval, r, &flags, &mut completed)?;
                        state.release(self);
                    }
                    completed.reverse();
                }
                let _scope = self.wait_scope(
                    "interval_preparation_fallback",
                    "allocation_budget",
                    "none",
                    0,
                );
                let mut failed = completed.iter().any(|r| r.result.first_bad.is_some());
                let mut offset = offset;
                for (index, interval) in intervals.iter().enumerate().skip(prefix) {
                    if failed {
                        self.lane
                            .batch
                            .lock()
                            .unwrap()
                            .invalid_uploads
                            .extend(upload_ranges(&interval.commands));
                        completed.push(CompletedInterval {
                            result: BatchResult {
                                pipeline_error: pipeline_error(&interval.commands),
                                ..empty_result()
                            },
                            pixels: vec![],
                            cancelled: true,
                        });
                    } else {
                        let r = self.record_interval(interval, &group.status.view(self), offset)?;
                        *interval.state.lock().unwrap() = IntervalState::Recorded(r);
                        self.submit_recorded(&intervals, &mut group)?;
                        self.observe_intervals(&intervals, &mut group);
                        let flags =
                            self.read_group_status(&mut group, offset + interval_draws(interval))?;
                        let mut state = interval.state.lock().unwrap();
                        let IntervalState::Observed(r) = &mut *state else {
                            unreachable!()
                        };
                        self.process_interval(interval, r, &flags, &mut completed)?;
                        failed = completed
                            .last()
                            .is_some_and(|r| r.result.first_bad.is_some());
                        // Fallback exists precisely because combined recording
                        // exceeded available resources. Recycle this interval's
                        // scratch and command pool before recording the next;
                        // keep the immutable commands in Batch::sealed.
                        state.release(self);
                    }
                    offset += interval_draws(interval);
                    debug_assert_eq!(index + 1, completed.len());
                }
                return Ok(completed);
            }
            self.submit_recorded(&intervals, &mut group)?;
            self.observe_intervals(&intervals, &mut group);
            let count = group.next_status;
            let flags = self.read_group_status(&mut group, count)?;
            // Cancelled suffix backups overlap. Restore newest first, before
            // replaying the failing interval's valid prefix (Sol finding 1).
            for interval in intervals.iter().rev() {
                let mut state = interval.state.lock().unwrap();
                let IntervalState::Observed(r) = &mut *state else {
                    unreachable!()
                };
                self.process_interval(interval, r, &flags, &mut completed)?;
                state.release(self);
            }
            completed.reverse();
            Ok(completed)
        })();
        // Every fallible record/process exit reaches the same cleanup. There
        // can be no submitted owner left here, even on a second record failure.
        self.observe_intervals(&intervals, &mut group);
        let mut batch = self.lane.batch.lock().map_err(|_| "batch poisoned")?;
        batch.enabled = enabled;
        batch.executing_intervals = false;
        batch.stats.resolved_intervals += intervals.len() as u64;
        if result.is_err() {
            batch
                .invalid_uploads
                .extend(intervals.iter().flat_map(|i| upload_ranges(&i.commands)));
            if let Some(target) = self.lane.target_cache.lock().unwrap().active.as_mut() {
                target.initialized = false;
            }
        }
        for heap in &retired {
            batch.invalid_uploads.retain(|r| r.0 != heap.buffer);
        }
        drop(batch);
        let release = self.lane.preparation_profile.mark();
        if result.is_err() {
            let mut surfaces = self.lane.guest_surfaces.lock().unwrap();
            for token in intervals
                .iter()
                .flat_map(|i| i.native.into_iter().flatten())
            {
                surfaces.retire(token);
            }
        }
        for interval in &intervals {
            interval.state.lock().unwrap().release(self);
        }
        group.release(self);
        // Keep commands, image Arcs and retirement references visible until all
        // processing and explicit releases finish.
        self.lane.batch.lock().unwrap().sealed.clear();
        drop(intervals);
        drop(owners);
        drop(depth);
        {
            let mut cache = self.lane.target_cache.lock().unwrap();
            for target in targets {
                self.recycle_target(&mut cache, target);
            }
        }
        for heap in retired {
            unsafe {
                heap.release(&self.device);
            }
        }
        self.collect_published_surfaces();
        self.lane
            .preparation_profile
            .finish(release, PrepPhase::BatchRelease, 0);
        result
    }
    pub(super) fn compile_batch_pipelines<'a>(
        &self,
        commands: impl Iterator<Item = &'a Command>,
    ) -> Result<(), String> {
        let refs = commands
            .flat_map(|c| match c {
                Command::Draw { prepared, .. } => [
                    prepared.vertex_prepass.as_ref().map(|p| &p.pipeline),
                    Some(&prepared.pipeline),
                ],
                _ => [None, None],
            })
            .flatten();
        // SAFETY: all cache handles and recipes stay owned through the scoped
        // joins. Compiler errors are retained for ordered prefix recovery.
        unsafe {
            let _ = self
                .pipelines
                .lock()
                .map_err(|_| "pipeline cache poisoned")?
                .compile_pending(&self.device, refs);
            Ok(())
        }
    }
    fn record_intervals(
        &self,
        intervals: &[std::sync::Arc<SealedInterval>],
        group: &mut JoinGroup,
    ) -> Result<(), String> {
        self.compile_batch_pipelines(intervals.iter().flat_map(|i| i.commands.iter()))?;
        for interval in intervals {
            if matches!(*interval.state.lock().unwrap(), IntervalState::Sealed) {
                let count = interval_draws(interval);
                if count > MAX_INTERVAL_DRAWS
                    || group.next_status + count > MAX_INTERVALS * MAX_INTERVAL_DRAWS
                {
                    return Err("interval status capacity".into());
                }
                let recording =
                    self.record_interval(interval, &group.status.view(self), group.next_status)?;
                group.next_status += count;
                *interval.state.lock().unwrap() = IntervalState::Recorded(recording);
                // Logical sealing/admission precedes Vulkan recording, possibly
                // until the consumer joins. Test after this buffer ends, before
                // enqueueing it, so the fence still names the previous work.
                // Feed the ready prefix before recording another buffer. This
                // adds at most one non-blocking fence poll per command buffer,
                // never a draw-time poll or an additional wait.
                let submit_when_idle =
                    matches!(group.policy, Some(EagerSubmit::Bounded | EagerSubmit::Idle));
                let profile = self.lane.preparation_profile.enabled();
                if submit_when_idle || profile {
                    let idle = self.group_idle(group);
                    if profile {
                        let mut batch = self.lane.batch.lock().unwrap();
                        if idle {
                            batch.stats.seals_idle += 1;
                        } else {
                            batch.stats.seals_busy += 1;
                        }
                    }
                    if submit_when_idle && idle {
                        self.submit_recorded(intervals, group)?;
                        group.eager = true;
                        self.lane.batch.lock().unwrap().stats.idle_submits += 1;
                    }
                }
            }
        }
        Ok(())
    }
    fn submit_recorded(
        &self,
        intervals: &[std::sync::Arc<SealedInterval>],
        group: &mut JoinGroup,
    ) -> Result<(), String> {
        let selected: Vec<_> = intervals
            .iter()
            .enumerate()
            .filter_map(|(i, interval)| {
                let state = interval.state.lock().unwrap();
                if let IntervalState::Recorded(r) = &*state {
                    Some((i, r.command))
                } else {
                    None
                }
            })
            .collect();
        if selected.is_empty() {
            return Ok(());
        }
        // A consumer may have a sealed tail after eager admission hit its cap.
        // Observe only the oldest outstanding owner needed for a slot before
        // enqueueing it. Do not read status, recover, publish, or release group
        // resources here: those still require observation of the entire group.
        if let Some(limit) = group.policy.and_then(EagerSubmit::in_flight_limit) {
            while self.outstanding_submissions(group) >= limit {
                // Keep the oldest unobserved owner even if it has just
                // signalled. Skipping it via a second poll could unnecessarily
                // wait on a later busy owner after a slot has already freed.
                let owner = group
                    .submissions
                    .iter()
                    .position(|s| s.objects.in_flight)
                    .expect("outstanding submission has an unobserved owner");
                self.observe_submission(intervals, group, owner);
            }
        }
        let mut objects = Objects::new(self);
        objects.acquire_fence(self, "transfer fence")?;
        let n = group.submissions.len();
        let first = selected[0].0;
        let last = selected.last().unwrap().0;
        let commands: Vec<_> = selected.iter().map(|(_, cmd)| *cmd).collect();
        for (i, _) in selected {
            let mut state = intervals[i].state.lock().unwrap();
            let IntervalState::Recorded(mut r) =
                std::mem::replace(&mut *state, IntervalState::Sealed)
            else {
                unreachable!()
            };
            r.in_flight = true;
            *state = IntervalState::Submitted(r, n);
        }
        objects.in_flight = true;
        group.submissions.push(Submission {
            objects,
            first,
            last,
            timing: None,
        });
        let submission = &mut group.submissions[n];
        let submit = [vk::SubmitInfo::default().command_buffers(&commands)];
        match self.enqueue_commands(&submit, submission.objects.fence) {
            Ok(timing) => submission.timing = Some(timing),
            Err(error) => fatal_in_flight(error),
        }
        Ok(())
    }
    fn observe_intervals(
        &self,
        intervals: &[std::sync::Arc<SealedInterval>],
        group: &mut JoinGroup,
    ) {
        for n in (0..group.submissions.len()).rev() {
            self.observe_submission(intervals, group, n);
        }
    }
    fn observe_submission(
        &self,
        intervals: &[std::sync::Arc<SealedInterval>],
        group: &mut JoinGroup,
        n: usize,
    ) {
        let submissions = group.submissions.len();
        let submission = &mut group.submissions[n];
        if !submission.objects.in_flight {
            return;
        }
        let result = if n + 1 == submissions && !group.eager {
            self.observe_commands(
                submission.objects.fence,
                submission.timing.unwrap(),
                wait_attribution::Site::new(file!(), 1240),
            )
        } else {
            match unsafe { self.device.get_fence_status(submission.objects.fence) } {
                Ok(true) => Ok(()),
                Ok(false) => self.observe_commands(
                    submission.objects.fence,
                    submission.timing.unwrap(),
                    wait_attribution::Site::new(file!(), 1240),
                ),
                Err(e) => Err(e),
            }
        };
        if let Err(error) = result {
            fatal_in_flight(error);
        }
        submission.objects.completed();
        for interval in &intervals[submission.first..=submission.last] {
            let mut state = interval.state.lock().unwrap();
            if matches!(&*state, IntervalState::Submitted(_, owner) if *owner == n) {
                let IntervalState::Submitted(mut r, _) =
                    std::mem::replace(&mut *state, IntervalState::Sealed)
                else {
                    unreachable!()
                };
                r.in_flight = false;
                *state = IntervalState::Observed(r);
            }
        }
    }
    fn read_group_status(&self, group: &mut JoinGroup, count: usize) -> Result<Vec<u32>, String> {
        let mut bytes = vec![0; count * 4];
        group.status.view(self).read(0, &mut bytes)?;
        Ok(bytes
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
            .collect())
    }
    fn record_interval(
        &self,
        interval: &SealedInterval,
        status: &Buffer<'_>,
        offset: usize,
    ) -> Result<Recording, String> {
        let count = interval_draws(interval);
        if count > MAX_INTERVAL_DRAWS
            || offset
                .checked_add(count)
                .is_none_or(|n| n > MAX_INTERVALS * MAX_INTERVAL_DRAWS)
        {
            return Err("interval status capacity".into());
        }
        let commands = interval.commands.as_slice();
        let retaining = interval.retaining;
        let held_depth = interval.held_depth;
        let plan_mark = self.lane.preparation_profile.mark();
        if !commands.iter().any(|c| matches!(c, Command::Load { .. })) {
            return Err("batch missing retained target LOAD".into());
        }
        let ranges = if offset == 0 {
            backup_ranges(commands)
        } else {
            interval_backup_ranges(commands)
        };
        let size = ranges.iter().map(|(_, a, z)| z - a).sum::<u64>() as usize;
        let backup = Buffer::scratch_preparation(
            self,
            size.max(4),
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        // GPU LOAD snapshots are made once and reused unchanged by prefix
        // recovery. No imported destination is written by speculative draws.
        let mut snapshots: Vec<Option<SnapshotBuffer<'_>>> = commands
            .iter()
            .map(|c| {
                let plan = match c {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref()
                    }
                    _ => None,
                };
                plan.filter(|p| p.source.is_some() || !p.plane_sources.is_empty() || retaining)
                    .map(|p| {
                        let plane = usize::from(matches!(c, Command::DepthLoad { .. }));
                        if let Some(result) = interval.native[plane] {
                            return self
                                .borrow_surface_baseline(result)
                                .map(|b| SnapshotBuffer::Borrowed(BufferView(b)));
                        }
                        Buffer::scratch_preparation(
                            self,
                            p.tiled_bytes().next_multiple_of(4),
                            vk::BufferUsageFlags::TRANSFER_SRC
                                | vk::BufferUsageFlags::TRANSFER_DST
                                | vk::BufferUsageFlags::STORAGE_BUFFER
                                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                        )
                        .map(SnapshotBuffer::Owned)
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        let held_publication = held_depth
            .map(|(result, destination)| self.retained_publication(result, destination, false))
            .transpose()?;
        self.lane
            .preparation_profile
            .finish(plan_mark, PrepPhase::BatchPlan, 0);
        let mut recording = self.record_batch(
            commands,
            None,
            interval.pixels,
            &backup,
            &ranges,
            &snapshots,
            interval.destinations,
            held_publication.as_ref(),
            retaining,
            &interval.depth_planes,
            interval.native,
            status,
            offset,
            None,
        )?;
        recording.backup = backup.into_cached();
        recording.ranges = ranges;
        recording.snapshots = snapshots
            .drain(..)
            .map(|s| {
                s.map(|s| match s {
                    SnapshotBuffer::Owned(b) => StoredSnapshot {
                        raw: b.into_cached(),
                        owned: true,
                    },
                    SnapshotBuffer::Borrowed(mut b) => StoredSnapshot {
                        raw: b.take_cached(),
                        owned: false,
                    },
                })
            })
            .collect();
        recording
            .scratch
            .extend(held_publication.map(|p| p.into_scratch().into_cached()));
        recording.pixels = vec![0; interval.pixels];
        Ok(recording)
    }
    fn process_interval(
        &self,
        interval: &SealedInterval,
        recording: &mut Recording,
        flags: &[u32],
        completed: &mut Vec<CompletedInterval>,
    ) -> Result<(), String> {
        let commands = interval.commands.as_slice();
        let destinations = interval.destinations;
        let held_depth = interval.held_depth;
        let retaining = interval.retaining;
        let mut pixels = std::mem::take(&mut recording.pixels);
        let backup = recording.backup.view(self);
        let ranges = recording.ranges.clone();
        let mut snapshots: Vec<_> = recording
            .snapshots
            .iter()
            .map(|s| {
                s.as_ref()
                    .map(|s| SnapshotBuffer::Borrowed(s.raw.view(self)))
            })
            .collect();
        let offset = recording.status_offset;
        let count = recording.draw_count;
        let mut executed = self.process_batch(
            recording,
            commands,
            None,
            &mut pixels,
            retaining,
            interval.native,
            flags[offset..offset + count].to_vec(),
            flags[..offset].iter().any(|&v| draw_failed(v)),
        )?;
        let result = (|| {
            if executed.earlier_failed {
                if !ranges.is_empty() {
                    let _scope = wait_attribution::recovery_scope(&self.lane.wait_attribution);
                    self.lane.batch.lock().unwrap().stats.recovery_waits += 1;
                    self.commands_at(
                        wait_attribution::Site::new(file!(), 1336),
                        |d, cmd| unsafe {
                            d.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::ALL_COMMANDS,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::DependencyFlags::empty(),
                                &[vk::MemoryBarrier::default()
                                    .src_access_mask(
                                        vk::AccessFlags::MEMORY_READ
                                            | vk::AccessFlags::MEMORY_WRITE,
                                    )
                                    .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)],
                                &[],
                                &[],
                            );
                            let mut at = 0;
                            for &(buffer, lo, hi) in &ranges {
                                d.cmd_copy_buffer(
                                    cmd,
                                    backup.buffer,
                                    buffer,
                                    &[vk::BufferCopy {
                                        src_offset: at,
                                        dst_offset: lo,
                                        size: hi - lo,
                                    }],
                                );
                                at += hi - lo;
                            }
                        },
                    )?;
                }
                self.lane
                    .batch
                    .lock()
                    .unwrap()
                    .invalid_uploads
                    .extend(upload_ranges(commands));
                completed.push(CompletedInterval {
                    pixels: std::mem::take(&mut pixels),
                    result: BatchResult {
                        pipeline_error: pipeline_error(commands),
                        ..empty_result()
                    },
                    cancelled: true,
                });
                return Ok(());
            }
            let flags = executed.flags.clone();
            let first_bad = flags.iter().position(|&v| draw_failed(v));
            if let Some(bad) = first_bad {
                let _wait_scope = wait_attribution::recovery_scope(&self.lane.wait_attribution);
                let end = commands
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                    .nth(bad)
                    .unwrap()
                    .0;
                // Recovery includes uploads before the rejected draw. Anything
                // after it is undone, although the CPU mirror already advanced.
                let invalid: Vec<_> = upload_ranges(&commands[end..]).collect();
                self.lane
                    .batch
                    .lock()
                    .unwrap()
                    .invalid_uploads
                    .extend(invalid);
                self.lane.batch.lock().unwrap().stats.recovery_waits += 1;
                // Speculative outputs have been consumed and will be replaced
                // by replay. No GPU user remains after observe-all; keep only
                // the immutable backup/snapshots and ticket launch staging alive
                // until replay completes.
                recording.save_outputs(&mut executed);
                recording.release_transient(self);
                executed = self.execute_batch(
                    &commands,
                    Some(bad),
                    &mut pixels,
                    &backup,
                    &ranges,
                    &snapshots,
                    [None, None],
                    None,
                    retaining,
                    &[],
                    interval.native,
                    recording.replay.take(),
                )?;
                let source = commands
                    .iter()
                    .filter_map(|c| match c {
                        Command::Draw { source, .. } => Some(*source),
                        _ => None,
                    })
                    .nth(bad)
                    .unwrap();
                let mut target = self
                    .lane
                    .target_cache
                    .lock()
                    .map_err(|_| "target cache poisoned")?;
                let t = target.active.as_mut().ok_or("batch target missing")?;
                if t.front.image != source && t.scratch.image == source {
                    std::mem::swap(&mut t.front, &mut t.scratch);
                } else if t.front.image != source {
                    t.initialized = false;
                }
            }
            self.lane.batch.lock().unwrap().stats.batches += 1;
            let mut colour_gpu = interval.native[0];
            let mut depth_gpu = interval.native[1];
            let mut published = [false; 2];
            for (i, c) in commands.iter().enumerate() {
                let output = match c {
                    Command::Load { .. } => executed.colour_gpu.as_mut(),
                    Command::DepthLoad { .. } => executed.depth_gpu.as_mut(),
                    _ => None,
                };
                let native = match c {
                    Command::Load { .. } => executed.native_colour.take(),
                    Command::DepthLoad { .. } => executed.native_depth.take(),
                    _ => None,
                };
                if let Some(native) = native {
                    let token = self.retain_native_surface(
                        snapshots[i].as_mut().ok_or("native baseline missing")?,
                        native.image,
                        native.plan,
                        native.format,
                    )?;
                    if matches!(c, Command::Load { .. }) {
                        colour_gpu = Some(token)
                    } else {
                        depth_gpu = Some(token)
                    }
                }
                if let (Some(output), Some(baseline)) = (output, snapshots[i].as_mut()) {
                    let plane = usize::from(matches!(c, Command::DepthLoad { .. }));
                    if first_bad.is_none()
                        && (destinations[plane].is_some()
                            || (plane == 1 && !interval.depth_planes.is_empty()))
                    {
                        if let Some(token) = interval.native[plane] {
                            // Admission pressure preserves ordinary publication;
                            // conversion can still be regenerated on demand.
                            let _ = self.cache_eager_surface_output(token, output);
                        }
                        published[plane] = true;
                        self.imports.lock().unwrap().stats.published_bytes += destinations[plane]
                            .map_or(0, |r| r.len() as u64)
                            + if plane == 1 {
                                interval
                                    .depth_planes
                                    .iter()
                                    .map(|(_, r, _)| r.len() as u64)
                                    .sum()
                            } else {
                                0
                            };
                        continue;
                    }
                    // Reserved native versions already own this borrowed raw
                    // baseline. In read-only and recovered-prefix intervals,
                    // return that native version instead of transferring its
                    // baseline into a second independently freed byte result.
                    if interval.native[plane].is_some() {
                        continue;
                    }
                    let token = self.retain_surface(baseline, output);
                    if matches!(c, Command::Load { .. }) {
                        colour_gpu = Some(token);
                    } else {
                        depth_gpu = Some(token);
                    }
                }
            }
            if let Some((result, destination)) = held_depth {
                self.complete_surface_publication(result, destination);
            }
            completed.push(CompletedInterval {
                pixels: std::mem::take(&mut pixels),
                cancelled: false,
                result: BatchResult {
                    flags,
                    first_bad,
                    pipeline_error: pipeline_error(commands),
                    depth: executed.depth.take(),
                    colour_gpu,
                    depth_gpu,
                    colour_published: published[0],
                    depth_published: published[1],
                },
            });
            Ok(())
        })();
        recording.save_outputs(&mut executed);
        // retain_surface may transfer a baseline. Synchronize the raw owner
        // before dropping the non-owning views, also on bookkeeping errors.
        for (stored, view) in recording.snapshots.iter_mut().zip(&mut snapshots) {
            if let (Some(stored), Some(view)) = (stored, view) {
                stored.raw = view.take_cached();
            }
        }
        recording.pixels = pixels;
        result
    }
    fn execute_batch<'a>(
        &'a self,
        commands: &[Command],
        prefix: Option<usize>,
        pixels: &mut [u8],
        backup: &Buffer<'_>,
        ranges: &[(vk::Buffer, u64, u64)],
        snapshots: &[Option<SnapshotBuffer<'_>>],
        destinations: [Option<ImportedRange>; 2],
        held_publication: Option<&guest_surface::Publication<'_>>,
        retaining: bool,
        depth_planes: &[(usize, ImportedRange, bool)],
        reserved_native: [Option<SurfaceResult>; 2],
        replay: Option<StagingReplay>,
    ) -> Result<Execution<'a>, String> {
        let count = commands
            .iter()
            .filter(|c| matches!(c, Command::Draw { .. }))
            .count();
        let status = Buffer::scratch(
            self,
            (count * 4).max(4),
            vk::BufferUsageFlags::TRANSFER_DST
                | vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        )?;
        let mut recording = self.record_batch(
            commands,
            prefix,
            pixels.len(),
            backup,
            ranges,
            snapshots,
            destinations,
            held_publication,
            retaining,
            depth_planes,
            reserved_native,
            &status,
            0,
            replay,
        )?;
        let result = (|| {
            recording.in_flight = true;
            self.complete_commands(
                &[recording.command],
                wait_attribution::Site::new(file!(), 2881),
            )?;
            recording.in_flight = false;
            let mut bytes = vec![0; recording.draw_count * 4];
            let mut status = status;
            status.read(0, &mut bytes)?;
            let flags = bytes
                .chunks_exact(4)
                .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
                .collect();
            self.process_batch(
                &mut recording,
                commands,
                prefix,
                pixels,
                retaining,
                reserved_native,
                flags,
                false,
            )
        })();
        // A fence allocation error submitted nothing. Submission/wait errors
        // have already exited without unwinding any owner.
        recording.in_flight = false;
        recording.release(self);
        result
    }
    fn batch_staging(
        &self,
        size: usize,
        usage: vk::BufferUsageFlags,
        needs_replay: bool,
        replay: Option<StagingReplay>,
    ) -> Result<(Buffer<'_>, Option<StagingReplay>, bool), String> {
        match replay {
            Some(StagingReplay::Reserved(replay)) => {
                return Ok((
                    Buffer::staging_replay(self, size, usage, replay)?,
                    None,
                    false,
                ));
            }
            Some(StagingReplay::Copy) => return Ok((Buffer::new(self, size, usage)?, None, true)),
            None => (),
        }
        let copies = if needs_replay { 2 } else { 1 };
        let limit = reuse::MAX_STAGING_BYTES / copies;
        // Do not allocate a rounded 256 MiB BO only to discover that its
        // replay can never fit. Serial admission cannot fix this geometry.
        if reuse::buffer_capacity(size).is_some_and(|n| n as u64 <= limit) {
            let staging = Buffer::staging(self, size, usage)?;
            // Driver memory requirements can exceed the requested capacity.
            if staging.allocation.as_ref().unwrap().bytes <= limit {
                let replay = needs_replay
                    .then(|| staging.reserve_replay().map(StagingReplay::Reserved))
                    .transpose()?;
                return Ok((staging, replay, false));
            }
        }
        // Preserve the copy path's admission for large, otherwise valid
        // recordings. Exact-sized buffers are mapped only for assembly and
        // never retained idle. Keep the original owned through prefix replay.
        Ok((
            Buffer::new(self, size, usage)?,
            needs_replay.then_some(StagingReplay::Copy),
            true,
        ))
    }
    fn record_batch(
        &self,
        commands: &[Command],
        prefix: Option<usize>,
        pixel_len: usize,
        backup: &Buffer<'_>,
        ranges: &[(vk::Buffer, u64, u64)],
        snapshots: &[Option<SnapshotBuffer<'_>>],
        destinations: [Option<ImportedRange>; 2],
        held_publication: Option<&guest_surface::Publication<'_>>,
        retaining: bool,
        depth_planes: &[(usize, ImportedRange, bool)],
        reserved_native: [Option<SurfaceResult>; 2],
        status: &Buffer<'_>,
        status_offset: usize,
        replay: Option<StagingReplay>,
    ) -> Result<Recording, String> {
        self.compile_batch_pipelines(commands.iter())?;
        let pipeline_prefix = if prefix.is_none() {
            pipeline_error(commands).map(|(i, _)| i)
        } else {
            None
        };
        let total_count = commands
            .iter()
            .filter(|c| matches!(c, Command::Draw { .. }))
            .count();
        let stage_started = std::time::Instant::now();
        let end = prefix
            .or(pipeline_prefix)
            .and_then(|n| {
                commands
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                    .nth(n)
                    .map(|(i, _)| i)
            })
            .unwrap_or(commands.len());
        let commands = &commands[..end];
        let count = commands
            .iter()
            .filter(|c| matches!(c, Command::Draw { .. }))
            .count();
        let status_count = if pipeline_prefix.is_some() {
            total_count
        } else {
            count
        };
        let redundant_started = std::time::Instant::now();
        let redundant = redundant_writes(commands);
        let redundant_writes_us = redundant_started.elapsed().as_micros() as u64;
        let (upload_commands, clear_commands) = commands.iter().fold((0, 0), |(u, z), c| match c {
            Command::Upload { .. } => (u + 1, z),
            Command::Clear { .. } => (u, z + 1),
            _ => (u, z),
        });
        let groups = render_groups(commands, &redundant);
        let mut scratch = ScratchLease::new();
        let RecordingScratch {
            pushes,
            offsets,
            group_at,
        } = &mut scratch.0;
        group_at.resize(commands.len(), None);
        for (g, draws) in groups.iter().enumerate() {
            group_at[draws[0]] = Some(g);
        }
        // Disjoint status, indices, SGPRs and feedback for each draw. No
        // transfer is needed between draws sharing a render pass.
        let launch_size: usize = commands
            .iter()
            .filter_map(|c| match c {
                Command::Draw { prepared, .. } => prepared
                    .launch
                    .as_ref()
                    .map(|l| l.len().next_multiple_of(8)),
                _ => None,
            })
            .sum();
        {
            let mut batch = self.lane.batch.lock().unwrap();
            batch.stats.upload_commands += upload_commands;
            batch.stats.clear_commands += clear_commands;
            batch.stats.redundant_writes_us += redundant_writes_us;
            batch.stats.render_passes += groups.len() as u64;
            batch.stats.merged_draws += (count - groups.len()) as u64;
            batch.stats.attachment_copies += groups
                .iter()
                .filter(|g| {
                    let Command::Draw { source, .. } = &commands[g[0]] else {
                        unreachable!()
                    };
                    let Command::Draw { image, .. } = &commands[*g.last().unwrap()] else {
                        unreachable!()
                    };
                    source != image
                })
                .count() as u64;
        }
        self.lane.batch.lock().unwrap().stats.vertex_prepasses += commands.iter()
            .filter(|c| matches!(c, Command::Draw { prepared, .. } if prepared.vertex_prepass.is_some())).count() as u64;
        let mut size = 0usize;
        for c in commands {
            match c {
                Command::Clear { offset, len, .. } => {
                    if !offset.is_multiple_of(4) || !len.is_multiple_of(4) {
                        return Err("unaligned batch clear".into());
                    }
                }
                Command::Upload { bytes, offset, .. } => {
                    if !offset.is_multiple_of(4) || !bytes.len().is_multiple_of(4) {
                        return Err("unaligned batch upload".into());
                    }
                    size = size.next_multiple_of(4) + bytes.len();
                }
                Command::Load { pixels, .. } | Command::DepthLoad { pixels, .. } => {
                    size = size.next_multiple_of(4) + pixels.len()
                }
                _ => (),
            }
        }
        let compute_usage =
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        // Append launch records to the existing host-visible staging buffer.
        // Payload copies only read its prefix; shaders update disjoint status
        // words in the suffix. This needs no second allocation or mapping.
        let launch_start = size.next_multiple_of(8);
        let staging_size = (launch_start + launch_size).max(8);
        let usage =
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST | compute_usage;
        let (mut staging, replay, copy_staging) =
            self.batch_staging(staging_size, usage, prefix.is_none() && count != 0, replay)?;
        pushes.resize(commands.len(), [0; 96]);
        let staging_address = staging.address;
        offsets.reserve(commands.len());
        staging.initialize_scratch(|mapped| {
            let mut launch_at = launch_start;
            let mut at = 0usize;
            for (i, c) in commands.iter().enumerate() {
                at = at.next_multiple_of(4);
                offsets.push(at);
                match c {
                    Command::Draw { prepared, .. } => {
                        pushes[i] = prepared.push;
                        if let Some(launch) = &prepared.launch {
                            let end = launch_at + launch.len();
                            launch.relocate_into(
                                &mut mapped[launch_at..end],
                                staging_address + launch_at as u64,
                                &mut pushes[i],
                            )?;
                            mapped[end..end.next_multiple_of(8)].fill(0);
                            launch_at = end.next_multiple_of(8);
                        }
                    }
                    Command::Upload { bytes, .. }
                    | Command::Load { pixels: bytes, .. }
                    | Command::DepthLoad { pixels: bytes, .. } => {
                        mapped[at..at + bytes.len()].copy_from_slice(bytes);
                        at += bytes.len();
                    }
                    _ => (),
                }
            }
            Ok(())
        })?;
        if copy_staging {
            staging.finish_copy_staging();
        }
        self.lane
            .preparation_profile
            .count(PrepCounter::StagingCopyBytes, size as u64);
        self.lane
            .preparation_profile
            .count(PrepCounter::LaunchCopyBytes, launch_size as u64);
        self.lane.batch.lock().unwrap().stats.staged_bytes += (launch_start + launch_size) as u64;
        self.lane.batch.lock().unwrap().stats.cleared_bytes += commands
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                if redundant[i] {
                    return None;
                }
                if let Command::Clear { len, .. } = c {
                    Some(*len as u64)
                } else {
                    None
                }
            })
            .sum::<u64>();
        let (status_buffer, status_address) = (status.buffer, status.address());
        let imported_colour = commands.iter().find_map(|c| {
            if let Command::Load {
                tiling: Some(p), ..
            } = c
            {
                p.source.map(|_| p.tiled_bytes())
            } else {
                None
            }
        });
        let readback = Buffer::scratch(
            self,
            imported_colour
                .filter(|_| !retaining)
                .unwrap_or(pixel_len)
                .max(4)
                .next_multiple_of(4),
            vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC | compute_usage,
        )?;
        let depth = commands.iter().find_map(|c| {
            if let Command::DepthLoad {
                image,
                width,
                height,
                format,
                ..
            } = c
            {
                Some((*image, *width, *height, *format))
            } else {
                None
            }
        });
        let depth_format = depth.map(|(_, _, _, f)| f);
        let depth_readback_required = !retaining
            && (destinations[1].is_some()
                || !depth_planes.is_empty()
                || commands.iter().any(|c| {
                    matches!(
                        c,
                        Command::DepthLoad {
                            publication_required: true,
                            ..
                        }
                    )
                }));
        let mut depth_readback = depth
            .filter(|_| depth_readback_required)
            .map(|(_, w, h, format)| {
                Buffer::scratch(
                    self,
                    w as usize * h as usize * format.bytes(),
                    vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        let mut load_linear = Vec::with_capacity(commands.len());
        let mut load_dispatch = Vec::with_capacity(commands.len());
        let mut logical_inputs = Vec::with_capacity(commands.len());
        let mut load_clears = Vec::with_capacity(commands.len());
        let mut colour_output = None;
        let mut depth_output = None;
        for (i, c) in commands.iter().enumerate() {
            let plan = match c {
                Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => tiling.as_ref(),
                _ => None,
            };
            if let Some(plan) = plan {
                let native = plan
                    .native_source()
                    .map(|s| self.native_image(s))
                    .transpose()?
                    .flatten();
                let clear = if plan.attachment.is_some() {
                    None
                } else {
                    native
                        .as_ref()
                        .map_or(plan.depth_clear, |(_, p, _)| p.depth_clear)
                };
                let depth_bridge = matches!(
                    (c, native.as_ref()),
                    (
                        Command::DepthLoad {
                            format: DepthFormat::D32,
                            ..
                        },
                        Some((_, _, Some(DepthFormat::D32S8)))
                    )
                );
                let linear = (native.is_none() || depth_bridge)
                    .then(|| {
                        Buffer::scratch(
                            self,
                            plan.linear_bytes().next_multiple_of(4),
                            compute_usage
                                | vk::BufferUsageFlags::TRANSFER_SRC
                                | vk::BufferUsageFlags::TRANSFER_DST,
                        )
                    })
                    .transpose()?;
                // Fast-clear is logical input, distinct from the immutable raw
                // baseline used for CPU-wins publication and prefix recovery.
                let logical = clear
                    .filter(|_| native.is_none() || !retaining)
                    .map(|_| {
                        Buffer::scratch(
                            self,
                            plan.tiled_bytes().next_multiple_of(4),
                            compute_usage
                                | vk::BufferUsageFlags::TRANSFER_SRC
                                | vk::BufferUsageFlags::TRANSFER_DST,
                        )
                    })
                    .transpose()?;
                let dispatch = linear
                    .as_ref()
                    .filter(|_| native.is_none())
                    .map(|linear| {
                        self.surface_dispatch(
                            plan,
                            0,
                            logical
                                .as_ref()
                                .or(snapshots[i].as_ref().map(|b| &**b))
                                .map_or(staging.address() + offsets[i] as u64, |b| b.address()),
                            linear.address(),
                            0,
                        )
                    })
                    .transpose()?;
                if matches!(c, Command::Load { .. }) {
                    colour_output = Some((i, plan));
                } else {
                    depth_output = Some((i, plan));
                }
                load_linear.push(linear);
                load_dispatch.push(dispatch);
                logical_inputs.push(logical);
                load_clears.push(clear);
            } else {
                load_linear.push(None);
                load_dispatch.push(None);
                logical_inputs.push(None);
                load_clears.push(None);
            }
        }
        // LOAD consumes the linear workspace before rasterization; STORE can
        // overwrite it afterwards. Keep its original owner through replay.
        let colour_store = colour_output
            .filter(|(i, _)| !retaining && load_linear[*i].is_none())
            .map(|(_, p)| {
                Buffer::scratch(
                    self,
                    p.linear_bytes().next_multiple_of(4),
                    compute_usage | vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        let colour_linear = colour_output
            .filter(|_| !retaining)
            .and_then(|(i, _)| load_linear[i].as_ref().or(colour_store.as_ref()));
        let colour_tile = colour_output
            .filter(|_| !retaining)
            .map(|(_, p)| {
                self.surface_dispatch(
                    p,
                    1,
                    colour_linear.as_ref().unwrap().address(),
                    readback.address(),
                    0,
                )
            })
            .transpose()?;
        let depth_store = depth_output
            .filter(|(i, _)| depth_readback_required && load_linear[*i].is_none())
            .map(|(_, p)| {
                Buffer::scratch(
                    self,
                    p.linear_bytes().next_multiple_of(4),
                    compute_usage | vk::BufferUsageFlags::TRANSFER_DST,
                )
            })
            .transpose()?;
        let depth_linear = depth_output
            .filter(|_| depth_readback_required)
            .and_then(|(i, _)| load_linear[i].as_ref().or(depth_store.as_ref()));
        // The host-visible output contains guest-layout bytes, including padding.
        if let Some((_, p)) = depth_output.filter(|_| depth_readback_required) {
            depth_readback = Some(Buffer::scratch(
                self,
                p.tiled_bytes().next_multiple_of(4),
                compute_usage
                    | vk::BufferUsageFlags::TRANSFER_DST
                    | vk::BufferUsageFlags::TRANSFER_SRC,
            )?);
        }
        let depth_tile = depth_output
            .filter(|_| depth_readback_required)
            .map(|(_, p)| {
                self.surface_dispatch(
                    p,
                    1,
                    depth_linear.as_ref().unwrap().address(),
                    depth_readback.as_ref().unwrap().address(),
                    0,
                )
            })
            .transpose()?;
        let native = |plan: &TransferPlan,
                      format: Option<DepthFormat>|
         -> Result<guest_surface::NativeSnapshot, String> {
            let image = self.image_objects(
                plan.width,
                plan.height,
                format.map_or(plan.colour.vk(), |f| f.vk()),
                format.map_or(vk::ImageAspectFlags::COLOR, |f| f.aspect()),
                format.map_or(vk::ImageUsageFlags::COLOR_ATTACHMENT, |_| {
                    vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                }),
            )?;
            let mut plan = plan.clone();
            // Native reuse changes the cropped image only. Keep the original
            // full-allocation clear state through every retained generation.
            if let Some((_, source, _)) = plan
                .source
                .map(|s| self.native_image(s))
                .transpose()?
                .flatten()
            {
                plan.depth_clear = source.depth_clear;
            }
            plan.source = None;
            plan.attachment = None;
            plan.plane_sources.clear();
            Ok(guest_surface::NativeSnapshot {
                image,
                plan,
                format,
            })
        };
        let native_colour = colour_output
            .filter(|_| retaining && reserved_native[0].is_none())
            .map(|(_, p)| native(p, None))
            .transpose()?;
        let native_depth = depth_output
            .filter(|_| retaining && reserved_native[1].is_none())
            .map(|(_, p)| native(p, depth_format))
            .transpose()?;
        let native_colour_image = if let Some(result) = reserved_native[0] {
            Some(
                self.native_image(SurfaceSource::Native(result))?
                    .ok_or("reserved native colour")?
                    .0,
            )
        } else {
            native_colour.as_ref().map(|s| s.image.image)
        };
        let native_depth_image = if let Some(result) = reserved_native[1] {
            Some(
                self.native_image(SurfaceSource::Native(result))?
                    .ok_or("reserved native depth")?
                    .0,
            )
        } else {
            native_depth.as_ref().map(|s| s.image.image)
        };
        let native_sources: Vec<_> = commands
            .iter()
            .map(|c| match c {
                Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => tiling
                    .as_ref()
                    .and_then(|p| p.native_source())
                    .map(|s| self.native_image(s))
                    .transpose()
                    .map(Option::flatten),
                _ => Ok(None),
            })
            .collect::<Result<_, _>>()?;
        for (c, source) in commands.iter().zip(&native_sources) {
            if let Some((_, plan, format)) = source {
                let compatible = match c {
                    Command::Load { width, height, .. } => {
                        format.is_none() && (*width, *height) == (plan.width, plan.height)
                    }
                    Command::DepthLoad {
                        width,
                        height,
                        format: f,
                        tiling: Some(request),
                        ..
                    } => {
                        // Apply the same complete plan and crop validation as
                        // draw admission, including during valid-prefix replay.
                        request.validate_depth(*f, *width, *height)?;
                        self.validate_native_plan(request, Some(*f))?;
                        *format == Some(*f)
                            || (*format == Some(DepthFormat::D32S8) && *f == DepthFormat::D32)
                    }
                    _ => false,
                };
                if !compatible {
                    return Err("native LOAD view mismatch".into());
                }
            }
        }
        // Preserve depth-before-colour publication, including overlapping guest
        // ranges. Both dispatches gate every store on the complete status array.
        let mut publications = [
            (
                depth_output,
                depth_readback.as_ref(),
                destinations[1],
                false,
            ),
            (colour_output, Some(&readback), destinations[0], true),
        ]
        .into_iter()
        .map(
            |(output, buffer, destination, colour)| match (output, buffer, destination) {
                (Some((i, plan)), Some(buffer), Some(destination)) if plan.source.is_some() => {
                    if destination.len() != plan.tiled_bytes() {
                        return Err("batch publication extent".into());
                    }
                    Ok(Some(
                        self.surface_publication(
                            snapshots[i]
                                .as_ref()
                                .ok_or("publication baseline")?
                                .address(),
                            buffer.address(),
                            destination,
                            colour,
                            status_address,
                            (status_offset + status_count) as u32,
                        )?,
                    ))
                }
                (_, _, Some(_)) => Err("batch publication missing imported output".into()),
                _ => Ok(None),
            },
        )
        .collect::<Result<Vec<_>, String>>()?;
        if !depth_planes.is_empty() {
            let (i, plan) = depth_output.ok_or("depth plane output missing")?;
            let baseline = snapshots[i]
                .as_ref()
                .ok_or("depth plane baseline missing")?;
            let output = depth_readback
                .as_ref()
                .ok_or("depth plane output missing")?;
            for &(offset, destination, word_merge) in depth_planes {
                if !offset.is_multiple_of(4)
                    || offset
                        .checked_add(destination.len())
                        .is_none_or(|end| end > plan.tiled_bytes())
                {
                    return Err("depth plane publication extent".into());
                }
                let mut p = self.surface_publication(
                    baseline.address() + offset as u64,
                    output.address() + offset as u64,
                    destination,
                    false,
                    status_address,
                    (status_offset + status_count) as u32,
                )?;
                p.word_merge = word_merge;
                // Depth, stencil and metadata must precede colour.
                let at = publications.len().saturating_sub(1);
                publications.insert(at, Some(p));
            }
        }
        self.lane.batch.lock().unwrap().stats.staging_us +=
            stage_started.elapsed().as_micros() as u64;
        let requested = super::environment::settings().gpu_timestamps;
        if requested && self.timestamp_bits == 0 {
            return Err("GPU timestamps unavailable on graphics queue".into());
        }
        let timed = requested;
        let timing = if timed {
            Some(Timestamps {
                device: self.device.clone(),
                pool: unsafe {
                    self.device.create_query_pool(
                        &vk::QueryPoolCreateInfo::default()
                            .query_type(vk::QueryType::TIMESTAMP)
                            .query_count((count * 4 + 2) as u32),
                        None,
                    )
                }
                .map_err(err("draw timestamps"))?,
            })
        } else {
            None
        };
        let queries = timing.as_ref().map_or(vk::QueryPool::null(), |t| t.pool);
        let mut surface_timer = if timed {
            Some(self.surface_timer((commands.len() * 8 + count * 48 + 32) as u32)?)
        } else {
            None
        };
        let sources: Vec<_> = commands
            .iter()
            .map(|c| {
                let p = match c {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref()
                    }
                    _ => None,
                };
                p.map(|p| self.plan_source_len(p))
                    .transpose()
                    .map(Option::flatten)
            })
            .collect::<Result<_, _>>()?;
        let source_copies: Vec<_> = commands
            .iter()
            .map(|command| {
                let plan = match command {
                    Command::Load { tiling, .. } | Command::DepthLoad { tiling, .. } => {
                        tiling.as_ref()
                    }
                    _ => None,
                };
                plan.filter(|p| p.source.is_some() || !p.plane_sources.is_empty())
                    .map(|plan| {
                        let mut groups: std::collections::BTreeMap<
                            vk::Buffer,
                            Vec<vk::BufferCopy>,
                        > = std::collections::BTreeMap::new();
                        let copies = if let Some(source) = plan.source {
                            self.surface_copies(source)?
                        } else {
                            let mut copies = Vec::new();
                            for &(offset, range) in &plan.plane_sources {
                                for (buffer, mut region) in self.import_copies(&range)? {
                                    region.dst_offset += offset as u64;
                                    copies.push((buffer, region));
                                }
                            }
                            copies
                        };
                        for (buffer, region) in copies {
                            groups.entry(buffer).or_default().push(region);
                        }
                        Ok::<_, String>(groups.into_iter().collect::<Vec<_>>())
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        if prefix.is_none() {
            self.imports.lock().unwrap().stats.attachment_bytes +=
                sources.iter().flatten().map(|s| *s as u64).sum::<u64>();
        }
        let record = |d: &ash::Device, cmd: vk::CommandBuffer| unsafe {
            if let Some(t) = &surface_timer {
                t.reset(d, cmd);
            }
            if timed {
                d.cmd_reset_query_pool(cmd, queries, 0, (count * 4 + 2) as u32);
                d.cmd_write_timestamp(
                    cmd,
                    vk::PipelineStageFlags::TOP_OF_PIPE,
                    queries,
                    (count * 4) as u32,
                );
            }
            // This depth belongs to the preceding, already validated interval.
            // Publish before the new LOAD snapshots and shader reads, even if
            // this interval later fails. Recovery must not publish it twice.
            if let Some(publication) = held_publication {
                let _span =
                    tiling::SurfaceTimer::span(surface_timer.as_mut(), d, cmd, "held_publication");
                publication.record(d, cmd);
            }
            let setup_span =
                tiling::SurfaceTimer::span(surface_timer.as_mut(), d, cmd, "batch_setup_backup");
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::TRANSFER_READ
                        | vk::AccessFlags::TRANSFER_WRITE
                        | vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE,
                )];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::HOST | vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            let barrier = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE | vk::AccessFlags::MEMORY_READ)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &barrier,
                &[],
                &[],
            );
            let mut saved = 0;
            for &(buffer, lo, hi) in ranges {
                let region = vk::BufferCopy {
                    src_offset: if prefix.is_some() { saved } else { lo },
                    dst_offset: if prefix.is_some() { lo } else { saved },
                    size: hi - lo,
                };
                if prefix.is_some() {
                    d.cmd_copy_buffer(cmd, backup.buffer, buffer, &[region]);
                } else {
                    d.cmd_copy_buffer(cmd, buffer, backup.buffer, &[region]);
                }
                saved += hi - lo;
            }
            let barrier = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &barrier,
                &[],
                &[],
            );
            drop(setup_span);
            let mut seen_textures = std::collections::HashSet::new();
            let mut draw = 0;
            let mut final_image = vk::Image::null();
            let mut extent = (0, 0);
            for (i, c) in commands.iter().enumerate() {
                if redundant[i] {
                    continue;
                }
                if let Some(t) = surface_timer.as_mut() {
                    t.command = Some(i);
                }
                // Draw groups have individual spans below. A non-draw command
                // owns its complete operation, including source snapshots and
                // dependencies. RAII also ends the interval on early continue.
                let operation = match c {
                    Command::Load { clear: true, .. } => Some("target_clear"),
                    Command::Load { .. } | Command::DepthLoad { .. } => {
                        Some(if native_sources[i].is_some() {
                            "target_load_native"
                        } else if load_dispatch[i].is_some() {
                            "target_load_detile"
                        } else {
                            "target_load_upload"
                        })
                    }
                    Command::Clear { .. } => Some("buffer_clear"),
                    Command::Upload { .. } => Some("buffer_upload"),
                    Command::SurfaceConversion(_) => Some("surface_conversion"),
                    Command::Draw { .. } => None,
                };
                let _operation_span = operation.and_then(|role| {
                    tiling::SurfaceTimer::span(surface_timer.as_mut(), d, cmd, role)
                });
                match c {
                    Command::SurfaceConversion(work) => {
                        work.record_timed(d, cmd, surface_timer.as_mut())
                    }
                    Command::Upload { buffer, offset, .. }
                    | Command::Clear { buffer, offset, .. } => {
                        let len = c.written_range().unwrap().2;
                        if len == 0 {
                            continue;
                        }
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            )
                            .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)];
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &barrier,
                            &[],
                            &[],
                        );
                        if matches!(c, Command::Clear { .. }) {
                            d.cmd_fill_buffer(cmd, *buffer, *offset, len as u64, 0);
                        } else {
                            d.cmd_copy_buffer(
                                cmd,
                                staging.buffer,
                                *buffer,
                                &[vk::BufferCopy {
                                    src_offset: offsets[i] as u64,
                                    dst_offset: *offset,
                                    size: len as u64,
                                }],
                            );
                        }
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .dst_access_mask(
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            )];
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::DependencyFlags::empty(),
                            &barrier,
                            &[],
                            &[],
                        );
                    }
                    Command::Load {
                        front,
                        scratch,
                        initialized,
                        clear,
                        width,
                        height,
                        ..
                    } => {
                        image_barrier(
                            d,
                            cmd,
                            *front,
                            if *initialized {
                                vk::ImageLayout::GENERAL
                            } else {
                                vk::ImageLayout::UNDEFINED
                            },
                            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                            vk::AccessFlags::TRANSFER_WRITE,
                        );
                        if !initialized {
                            image_barrier(
                                d,
                                cmd,
                                *scratch,
                                vk::ImageLayout::UNDEFINED,
                                vk::AccessFlags::empty(),
                                vk::AccessFlags::MEMORY_WRITE,
                            );
                        }
                        if *clear {
                            let range = [vk::ImageSubresourceRange::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .level_count(1)
                                .layer_count(1)];
                            d.cmd_clear_color_image(
                                cmd,
                                *front,
                                vk::ImageLayout::GENERAL,
                                &vk::ClearColorValue { uint32: [0; 4] },
                                &range,
                            );
                            final_image = *front;
                            extent = (*width, *height);
                            continue;
                        }
                        if prefix.is_none() {
                            if source_copies[i].is_none() {
                                if let Some(snapshot) = &snapshots[i] {
                                    d.cmd_copy_buffer(
                                        cmd,
                                        staging.buffer,
                                        snapshot.buffer,
                                        &[vk::BufferCopy {
                                            src_offset: offsets[i] as u64,
                                            dst_offset: 0,
                                            size: snapshot.size as u64,
                                        }],
                                    );
                                    let barrier = [vk::MemoryBarrier::default()
                                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                        .dst_access_mask(
                                            vk::AccessFlags::SHADER_READ
                                                | vk::AccessFlags::TRANSFER_READ,
                                        )];
                                    d.cmd_pipeline_barrier(
                                        cmd,
                                        vk::PipelineStageFlags::TRANSFER,
                                        vk::PipelineStageFlags::COMPUTE_SHADER
                                            | vk::PipelineStageFlags::TRANSFER,
                                        vk::DependencyFlags::empty(),
                                        &barrier,
                                        &[],
                                        &[],
                                    );
                                }
                            }
                            if let (Some(copies), Some(snapshot)) =
                                (source_copies[i].as_ref(), snapshots[i].as_ref())
                            {
                                for (source, regions) in copies {
                                    d.cmd_copy_buffer(cmd, *source, snapshot.buffer, regions);
                                }
                                let b = [vk::MemoryBarrier::default()
                                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                    .dst_access_mask(
                                        vk::AccessFlags::SHADER_READ
                                            | vk::AccessFlags::TRANSFER_READ,
                                    )];
                                d.cmd_pipeline_barrier(
                                    cmd,
                                    vk::PipelineStageFlags::TRANSFER,
                                    vk::PipelineStageFlags::COMPUTE_SHADER
                                        | vk::PipelineStageFlags::TRANSFER,
                                    vk::DependencyFlags::empty(),
                                    &b,
                                    &[],
                                    &[],
                                );
                            }
                        }
                        if let Some((source, _, _)) = &native_sources[i] {
                            copy_native_image(
                                d,
                                cmd,
                                *source,
                                *front,
                                vk::ImageAspectFlags::COLOR,
                                *width,
                                *height,
                                false,
                            );
                            final_image = *front;
                            extent = (*width, *height);
                            continue;
                        }
                        let mut region = copy_region(*width, *height);
                        let source = if let Some(dispatch) = &load_dispatch[i] {
                            dispatch.record_timed(d, cmd, surface_timer.as_mut());
                            region[0].buffer_offset = 0;
                            load_linear[i].as_ref().unwrap().buffer
                        } else {
                            region[0].buffer_offset = offsets[i] as u64;
                            staging.buffer
                        };
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            source,
                            *front,
                            vk::ImageLayout::GENERAL,
                            &region,
                        );
                        final_image = *front;
                        extent = (*width, *height);
                    }
                    Command::DepthLoad {
                        image,
                        format,
                        width,
                        height,
                        ..
                    } => {
                        image_barrier_aspect(
                            d,
                            cmd,
                            *image,
                            format.aspect(),
                            vk::ImageLayout::UNDEFINED,
                            vk::AccessFlags::empty(),
                            vk::AccessFlags::TRANSFER_WRITE,
                        );
                        if prefix.is_none() {
                            if source_copies[i].is_none() {
                                if let Some(snapshot) = &snapshots[i] {
                                    d.cmd_copy_buffer(
                                        cmd,
                                        staging.buffer,
                                        snapshot.buffer,
                                        &[vk::BufferCopy {
                                            src_offset: offsets[i] as u64,
                                            dst_offset: 0,
                                            size: snapshot.size as u64,
                                        }],
                                    );
                                    let barrier = [vk::MemoryBarrier::default()
                                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                        .dst_access_mask(
                                            vk::AccessFlags::SHADER_READ
                                                | vk::AccessFlags::TRANSFER_READ,
                                        )];
                                    d.cmd_pipeline_barrier(
                                        cmd,
                                        vk::PipelineStageFlags::TRANSFER,
                                        vk::PipelineStageFlags::COMPUTE_SHADER
                                            | vk::PipelineStageFlags::TRANSFER,
                                        vk::DependencyFlags::empty(),
                                        &barrier,
                                        &[],
                                        &[],
                                    );
                                }
                            }
                            if let (Some(copies), Some(snapshot)) =
                                (source_copies[i].as_ref(), snapshots[i].as_ref())
                            {
                                for (source, regions) in copies {
                                    d.cmd_copy_buffer(cmd, *source, snapshot.buffer, regions);
                                }
                                let b = [vk::MemoryBarrier::default()
                                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                    .dst_access_mask(
                                        vk::AccessFlags::SHADER_READ
                                            | vk::AccessFlags::TRANSFER_READ,
                                    )];
                                d.cmd_pipeline_barrier(
                                    cmd,
                                    vk::PipelineStageFlags::TRANSFER,
                                    vk::PipelineStageFlags::COMPUTE_SHADER
                                        | vk::PipelineStageFlags::TRANSFER,
                                    vk::DependencyFlags::empty(),
                                    &b,
                                    &[],
                                    &[],
                                );
                            }
                        }
                        // Rebuild logical input on both initial execution and
                        // prefix replay; never expand the raw publication snapshot.
                        if let Some(logical) = &logical_inputs[i] {
                            let plan = depth_output.unwrap().1;
                            let snapshot = snapshots[i].as_ref();
                            d.cmd_copy_buffer(
                                cmd,
                                snapshot.map_or(staging.buffer, |b| b.buffer),
                                logical.buffer,
                                &[vk::BufferCopy {
                                    src_offset: if snapshot.is_some() {
                                        0
                                    } else {
                                        offsets[i] as u64
                                    },
                                    dst_offset: 0,
                                    size: plan.tiled_bytes() as u64,
                                }],
                            );
                            let transfer = [vk::MemoryBarrier::default()
                                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)];
                            d.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::DependencyFlags::empty(),
                                &transfer,
                                &[],
                                &[],
                            );
                            d.cmd_fill_buffer(
                                cmd,
                                logical.buffer,
                                0,
                                plan.layout.size_bytes(1),
                                load_clears[i].unwrap(),
                            );
                            let barrier = [vk::MemoryBarrier::default()
                                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                .dst_access_mask(
                                    vk::AccessFlags::SHADER_READ | vk::AccessFlags::TRANSFER_READ,
                                )];
                            d.cmd_pipeline_barrier(
                                cmd,
                                vk::PipelineStageFlags::TRANSFER,
                                vk::PipelineStageFlags::COMPUTE_SHADER
                                    | vk::PipelineStageFlags::TRANSFER,
                                vk::DependencyFlags::empty(),
                                &barrier,
                                &[],
                                &[],
                            );
                        }
                        if let Some((source, _, source_format)) = &native_sources[i] {
                            if *source_format == Some(DepthFormat::D32S8)
                                && *format == DepthFormat::D32
                            {
                                // Vulkan requires matching depth/stencil image
                                // formats for image copies. Bridge the tightly
                                // packed D32 aspect through the shared LOAD/STORE
                                // workspace, never through tiled guest memory.
                                let buffer = load_linear[i].as_ref().unwrap().buffer;
                                image_barrier_aspect(
                                    d,
                                    cmd,
                                    *source,
                                    DepthFormat::D32S8.aspect(),
                                    vk::ImageLayout::GENERAL,
                                    vk::AccessFlags::MEMORY_WRITE,
                                    vk::AccessFlags::TRANSFER_READ,
                                );
                                image_barrier_aspect(
                                    d,
                                    cmd,
                                    *image,
                                    format.aspect(),
                                    vk::ImageLayout::GENERAL,
                                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                                    vk::AccessFlags::TRANSFER_WRITE,
                                );
                                let regions = format.regions(*width, *height, 0);
                                d.cmd_copy_image_to_buffer(
                                    cmd,
                                    *source,
                                    vk::ImageLayout::GENERAL,
                                    buffer,
                                    &regions,
                                );
                                let barrier = [vk::MemoryBarrier::default()
                                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
                                d.cmd_pipeline_barrier(
                                    cmd,
                                    vk::PipelineStageFlags::TRANSFER,
                                    vk::PipelineStageFlags::TRANSFER,
                                    vk::DependencyFlags::empty(),
                                    &barrier,
                                    &[],
                                    &[],
                                );
                                d.cmd_copy_buffer_to_image(
                                    cmd,
                                    buffer,
                                    *image,
                                    vk::ImageLayout::GENERAL,
                                    &regions,
                                );
                                image_barrier_aspect(
                                    d,
                                    cmd,
                                    *image,
                                    format.aspect(),
                                    vk::ImageLayout::GENERAL,
                                    vk::AccessFlags::TRANSFER_WRITE,
                                    vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                                );
                                continue;
                            }
                            copy_native_image(
                                d,
                                cmd,
                                *source,
                                *image,
                                format.aspect(),
                                *width,
                                *height,
                                false,
                            );
                            continue;
                        }
                        let regions = format.regions(
                            *width,
                            *height,
                            if load_dispatch[i].is_some() {
                                0
                            } else {
                                offsets[i] as u64
                            },
                        );
                        let source = if let Some(dispatch) = &load_dispatch[i] {
                            dispatch.record_timed(d, cmd, surface_timer.as_mut());
                            load_linear[i].as_ref().unwrap().buffer
                        } else {
                            staging.buffer
                        };
                        d.cmd_copy_buffer_to_image(
                            cmd,
                            source,
                            *image,
                            vk::ImageLayout::GENERAL,
                            &regions,
                        );
                    }
                    Command::Draw { .. } => {
                        let Some(g) = group_at[i] else {
                            continue;
                        };
                        let indices = &groups[g];
                        let Command::Draw { source, .. } = &commands[indices[0]] else {
                            unreachable!()
                        };
                        // Stable-image draws stay in place. The reference and
                        // non-replayable paths alternate front/scratch: choose
                        // the final destination to preserve their commit parity.
                        let Command::Draw {
                            image,
                            renderpass,
                            framebuffer,
                            width,
                            height,
                            depth_image,
                            ..
                        } = &commands[*indices.last().unwrap()]
                        else {
                            unreachable!()
                        };
                        let texture_span = tiling::SurfaceTimer::span(
                            surface_timer.as_mut(),
                            d,
                            cmd,
                            "texture_upload",
                        );
                        for &index in indices {
                            let Command::Draw { prepared, .. } = &commands[index] else {
                                unreachable!()
                            };
                            if let Some(textures) = &prepared.textures {
                                textures.uploads_timed(
                                    d,
                                    cmd,
                                    &mut seen_textures,
                                    surface_timer.as_mut(),
                                );
                            }
                        }
                        drop(texture_span);
                        if source != image {
                            let _span = tiling::SurfaceTimer::span(
                                surface_timer.as_mut(),
                                d,
                                cmd,
                                "attachment_copy",
                            );
                            image_barrier(
                                d,
                                cmd,
                                *source,
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::TRANSFER_READ,
                            );
                            image_barrier(
                                d,
                                cmd,
                                *image,
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::TRANSFER_WRITE,
                            );
                            let sub = vk::ImageSubresourceLayers::default()
                                .aspect_mask(vk::ImageAspectFlags::COLOR)
                                .layer_count(1);
                            d.cmd_copy_image(
                                cmd,
                                *source,
                                vk::ImageLayout::GENERAL,
                                *image,
                                vk::ImageLayout::GENERAL,
                                &[vk::ImageCopy::default()
                                    .src_subresource(sub)
                                    .dst_subresource(sub)
                                    .extent(vk::Extent3D {
                                        width: *width,
                                        height: *height,
                                        depth: 1,
                                    })],
                            );
                        }
                        let barrier_span = tiling::SurfaceTimer::span(
                            surface_timer.as_mut(),
                            d,
                            cmd,
                            "draw_barriers",
                        );
                        image_barrier(
                            d,
                            cmd,
                            *image,
                            vk::ImageLayout::GENERAL,
                            vk::AccessFlags::MEMORY_WRITE,
                            vk::AccessFlags::COLOR_ATTACHMENT_READ
                                | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                        );
                        if let Some(depth) = depth_image {
                            image_barrier_aspect(
                                d,
                                cmd,
                                *depth,
                                depth_format
                                    .map_or(vk::ImageAspectFlags::DEPTH, |f: DepthFormat| {
                                        f.aspect()
                                    }),
                                vk::ImageLayout::GENERAL,
                                vk::AccessFlags::MEMORY_WRITE,
                                vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ
                                    | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE,
                            );
                        }
                        drop(barrier_span);
                        // Texture snapshots and guest reads are immutable until
                        // publication. All producers may run before this pass.
                        for (n, &index) in indices.iter().enumerate() {
                            if let Some(t) = surface_timer.as_mut() {
                                t.command = Some(index);
                            }
                            let Command::Draw { prepared, .. } = &commands[index] else {
                                unreachable!()
                            };
                            if timed {
                                d.cmd_write_timestamp(
                                    cmd,
                                    vk::PipelineStageFlags::TOP_OF_PIPE,
                                    queries,
                                    ((draw + n) * 4) as u32,
                                );
                            }
                            if prepared.vertex_prepass.is_some() {
                                let _span = tiling::SurfaceTimer::span(
                                    surface_timer.as_mut(),
                                    d,
                                    cmd,
                                    "vertex_prepass",
                                );
                                prepared.record_vertex_prepass_push(d, cmd, &pushes[index]);
                            }
                            if timed {
                                d.cmd_write_timestamp(
                                    cmd,
                                    if prepared.vertex_prepass.is_some() {
                                        vk::PipelineStageFlags::BOTTOM_OF_PIPE
                                    } else {
                                        vk::PipelineStageFlags::TOP_OF_PIPE
                                    },
                                    queries,
                                    ((draw + n) * 4 + 1) as u32,
                                );
                            }
                        }
                        // The pass and status capture belong to the whole group.
                        if let Some(t) = surface_timer.as_mut() {
                            t.command = Some(i);
                        }
                        let area = vk::Rect2D {
                            offset: vk::Offset2D::default(),
                            extent: vk::Extent2D {
                                width: *width,
                                height: *height,
                            },
                        };
                        if timed {
                            d.cmd_write_timestamp(
                                cmd,
                                vk::PipelineStageFlags::TOP_OF_PIPE,
                                queries,
                                (draw * 4 + 2) as u32,
                            );
                        }
                        let pass_span = tiling::SurfaceTimer::span(
                            surface_timer.as_mut(),
                            d,
                            cmd,
                            "render_pass",
                        );
                        d.cmd_begin_render_pass(
                            cmd,
                            &vk::RenderPassBeginInfo::default()
                                .render_pass(*renderpass)
                                .framebuffer(*framebuffer)
                                .render_area(area),
                            vk::SubpassContents::INLINE,
                        );
                        for (n, &index) in indices.iter().enumerate() {
                            let Command::Draw { prepared, .. } = &commands[index] else {
                                unreachable!()
                            };
                            if timed && n != 0 {
                                d.cmd_write_timestamp(
                                    cmd,
                                    vk::PipelineStageFlags::TOP_OF_PIPE,
                                    queries,
                                    ((draw + n) * 4 + 2) as u32,
                                );
                            }
                            prepared.record_push(
                                d,
                                self.dynamic_blend.as_ref(),
                                cmd,
                                &pushes[index],
                            );
                            if timed && n + 1 != indices.len() {
                                d.cmd_write_timestamp(
                                    cmd,
                                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                                    queries,
                                    ((draw + n) * 4 + 3) as u32,
                                );
                            }
                        }
                        d.cmd_end_render_pass(cmd);
                        drop(pass_span);
                        if timed {
                            d.cmd_write_timestamp(
                                cmd,
                                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                                queries,
                                ((draw + indices.len() - 1) * 4 + 3) as u32,
                            );
                        }
                        let _span = tiling::SurfaceTimer::span(
                            surface_timer.as_mut(),
                            d,
                            cmd,
                            "status_capture",
                        );
                        let barrier = [vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
                        d.cmd_pipeline_barrier(
                            cmd,
                            vk::PipelineStageFlags::ALL_COMMANDS,
                            vk::PipelineStageFlags::TRANSFER,
                            vk::DependencyFlags::empty(),
                            &barrier,
                            &[],
                            &[],
                        );
                        // Separate status words survive until the end of the
                        // pass. No per-draw status copy or reset splits the encoder.
                        let mut copies = Vec::new();
                        for (n, &index) in indices.iter().enumerate() {
                            let Command::Draw {
                                prepared,
                                status: (heap, offset),
                                ..
                            } = &commands[index]
                            else {
                                unreachable!()
                            };
                            let private = prepared.launch.is_some();
                            let region = vk::BufferCopy {
                                src_offset: if private {
                                    // Status need not be the first word for public backend callers.
                                    u64::from_le_bytes(pushes[index][8..16].try_into().unwrap())
                                        - staging.address
                                } else {
                                    *offset
                                },
                                dst_offset: ((status_offset + draw + n) * 4) as u64,
                                size: 4,
                            };
                            if private {
                                copies.push(region);
                            } else {
                                d.cmd_copy_buffer(cmd, *heap, status_buffer, &[region]);
                            }
                        }
                        if !copies.is_empty() {
                            d.cmd_copy_buffer(cmd, staging.buffer, status_buffer, &copies);
                        }
                        draw += indices.len();
                        final_image = *image;
                        extent = (*width, *height);
                    }
                }
            }
            if let Some(bad) = pipeline_prefix {
                // No failed pipeline is bound. Mark its private status so this
                // and subsequent intervals suppress publication. Prefix recovery
                // reports the retained error at the original draw ordinal.
                if bad + 1 < total_count {
                    d.cmd_fill_buffer(
                        cmd,
                        status_buffer,
                        ((status_offset + bad + 1) * 4) as u64,
                        ((total_count - bad - 1) * 4) as u64,
                        0,
                    );
                }
                d.cmd_fill_buffer(
                    cmd,
                    status_buffer,
                    ((status_offset + bad) * 4) as u64,
                    4,
                    pipeline::COMPILE_FAILURE,
                );
            }
            if let Some(t) = surface_timer.as_mut() {
                t.command = None;
            }
            let workspace = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_READ)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &workspace,
                &[],
                &[],
            );
            let readback_span =
                tiling::SurfaceTimer::span(surface_timer.as_mut(), d, cmd, "target_readback");
            if let Some(native) = native_colour_image {
                copy_native_image(
                    d,
                    cmd,
                    final_image,
                    native,
                    vk::ImageAspectFlags::COLOR,
                    extent.0,
                    extent.1,
                    prefix.is_none() || reserved_native[0].is_none(),
                );
            }
            if let (Some(native), Some((image, w, h, format))) = (
                native_depth_image
                    .filter(|&native| depth.is_none_or(|(image, ..)| native != image)),
                depth,
            ) {
                copy_native_image(
                    d,
                    cmd,
                    image,
                    native,
                    format.aspect(),
                    w,
                    h,
                    prefix.is_none() || reserved_native[1].is_none(),
                );
            }
            if !retaining && (pixel_len != 0 || imported_colour.is_some()) {
                image_barrier(
                    d,
                    cmd,
                    final_image,
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    final_image,
                    vk::ImageLayout::GENERAL,
                    colour_linear.as_ref().map_or(readback.buffer, |b| b.buffer),
                    &copy_region(extent.0, extent.1),
                );
            }
            if let (Some((image, w, h, format)), Some(readback)) = (depth, depth_readback.as_ref())
            {
                image_barrier_aspect(
                    d,
                    cmd,
                    image,
                    format.aspect(),
                    vk::ImageLayout::GENERAL,
                    vk::AccessFlags::MEMORY_WRITE,
                    vk::AccessFlags::TRANSFER_READ,
                );
                d.cmd_copy_image_to_buffer(
                    cmd,
                    image,
                    vk::ImageLayout::GENERAL,
                    depth_linear.as_ref().map_or(readback.buffer, |b| b.buffer),
                    &format.regions(w, h, 0),
                );
            }
            for ((output, dispatch), buffer) in [
                (colour_output, colour_tile.as_ref(), Some(&readback)),
                (depth_output, depth_tile.as_ref(), depth_readback.as_ref()),
            ]
            .into_iter()
            .map(|(a, b, c)| ((a, b), c))
            {
                if let (Some((i, plan)), Some(dispatch), Some(buffer)) = (output, dispatch, buffer)
                {
                    d.cmd_copy_buffer(
                        cmd,
                        logical_inputs[i]
                            .as_ref()
                            .or(snapshots[i].as_ref().map(|b| &**b))
                            .map_or(staging.buffer, |b| b.buffer),
                        buffer.buffer,
                        &[vk::BufferCopy {
                            src_offset: if logical_inputs[i].is_some() || snapshots[i].is_some() {
                                0
                            } else {
                                offsets[i] as u64
                            },
                            dst_offset: 0,
                            size: (plan.tiled_bytes() - plan.htile_bytes).next_multiple_of(4)
                                as u64,
                        }],
                    );
                    if plan.htile_bytes != 0 {
                        // Private output only: faults cannot expose speculative
                        // expansion. CPU publication follows recovered statuses.
                        d.cmd_fill_buffer(
                            cmd,
                            buffer.buffer,
                            (plan.tiled_bytes() - plan.htile_bytes) as u64,
                            plan.htile_bytes as u64,
                            0xfffc_000f,
                        );
                    }
                    let b = [vk::MemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(
                            vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE,
                        )];
                    d.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::PipelineStageFlags::COMPUTE_SHADER,
                        vk::DependencyFlags::empty(),
                        &b,
                        &[],
                        &[],
                    );
                    dispatch.record_timed(d, cmd, surface_timer.as_mut());
                }
            }
            drop(readback_span);
            for publication in publications.iter().flatten() {
                let _span =
                    tiling::SurfaceTimer::span(surface_timer.as_mut(), d, cmd, "publication");
                publication.record(d, cmd);
            }
            let host_span =
                tiling::SurfaceTimer::span(surface_timer.as_mut(), d, cmd, "host_barrier");
            let host = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &host,
                &[],
                &[],
            );
            drop(host_span);
            if timed {
                d.cmd_write_timestamp(
                    cmd,
                    vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                    queries,
                    (count * 4 + 1) as u32,
                );
            }
        };
        let (objects, command) = self.record_commands(record)?;
        let imported_depth =
            depth_output.is_some_and(|(_, p)| p.source.is_some() || !p.plane_sources.is_empty());
        let depth_pixels = depth
            .filter(|_| !imported_depth && depth_readback_required)
            .map(|(_, w, h, f)| {
                depth_output.map_or(w as usize * h as usize * f.bytes(), |(_, p)| {
                    p.tiled_bytes()
                })
            });
        let fence_scratch = load_linear
            .into_iter()
            .flatten()
            .chain(logical_inputs.into_iter().flatten())
            .chain(colour_store)
            .chain(depth_store)
            .map(Buffer::into_cached)
            .collect();
        let scratch = publications
            .into_iter()
            .flatten()
            .map(|p| p.into_scratch().into_cached())
            .collect();
        Ok(Recording {
            _objects: objects,
            command,
            in_flight: false,
            backup: CachedBuffer::default(),
            ranges: vec![],
            snapshots: vec![],
            fence_scratch,
            scratch,
            staging: staging.into_cached(),
            replay,
            readback: readback.into_cached(),
            depth_readback: depth_readback.map(Buffer::into_cached),
            timing,
            surface_timer,
            status_offset,
            draw_count: status_count,
            pipeline_prefix,
            imported_colour: imported_colour.is_some(),
            imported_depth,
            depth_pixels,
            native_colour,
            native_depth,
            pixels: vec![],
        })
    }
    fn process_batch<'a>(
        &'a self,
        recording: &mut Recording,
        commands: &[Command],
        prefix: Option<usize>,
        pixels: &mut [u8],
        retaining: bool,
        reserved_native: [Option<SurfaceResult>; 2],
        flags: Vec<u32>,
        earlier_failed: bool,
    ) -> Result<Execution<'a>, String> {
        let end = prefix
            .or(recording.pipeline_prefix)
            .and_then(|n| {
                commands
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                    .nth(n)
                    .map(|(i, _)| i)
            })
            .unwrap_or(commands.len());
        let commands = &commands[..end];
        let imported_colour = recording.imported_colour;
        let imported_depth = recording.imported_depth;
        let mut readback = Buffer::from_cached(self, std::mem::take(&mut recording.readback));
        let mut depth_readback = recording
            .depth_readback
            .take()
            .map(|b| Buffer::from_cached(self, b));
        if recording.timing.is_some() {
            // Recording several eager intervals may precede processing any of
            // them. Attribute plans here, alongside the actual timestamp batch.
            let redundant = redundant_writes(commands);
            let groups = render_groups(commands, &redundant);
            let mut group_at = vec![None; commands.len()];
            for (g, draws) in groups.iter().enumerate() {
                group_at[draws[0]] = Some(g);
            }
            for (i, c) in commands.iter().enumerate() {
                match c {
                    Command::Load { width, height, clear, tiling, .. } => crate::profile_eprintln!(
                        "opgpu: phase=gpu_operation_plan batch={} recovery={} command={i} operation=target_load aspect=colour extent={width}x{height} clear={clear} tiled={} imported={}",
                        self.phase_stats().batches, prefix.is_some(), tiling.is_some(),
                        tiling.as_ref().is_some_and(|p| p.source.is_some())),
                    Command::DepthLoad { width, height, format, tiling, .. } => crate::profile_eprintln!(
                        "opgpu: phase=gpu_operation_plan batch={} recovery={} command={i} operation=target_load aspect={format:?} extent={width}x{height} tiled={}",
                        self.phase_stats().batches, prefix.is_some(), tiling.is_some()),
                    Command::Draw { source, .. } => {
                        if let Some(g) = group_at[i] {
                            let indices = &groups[g];
                            let Command::Draw { image, width, height, .. } = &commands[*indices.last().unwrap()] else { unreachable!() };
                            crate::profile_eprintln!("opgpu: phase=gpu_operation_plan batch={} recovery={} command={i} operation=render_group draws={} attachment_copy={} extent={width}x{height}",
                                self.phase_stats().batches, prefix.is_some(), indices.len(), source != image);
                        }
                    }
                    _ => (),
                }
            }
        }
        if let Some(t) = &recording.surface_timer {
            t.finish_batch(self.phase_stats().batches, prefix.is_some())?;
        }
        if let Some(timing) = &recording.timing {
            let queries = timing.pool;
            let executed = recording.pipeline_prefix.unwrap_or(recording.draw_count);
            let mut ticks = vec![0u64; executed * 4 + 2];
            if !ticks.is_empty() {
                unsafe {
                    self.device.get_query_pool_results(
                        queries,
                        0,
                        &mut ticks,
                        vk::QueryResultFlags::TYPE_64,
                    )
                }
                .map_err(err("draw timestamp results"))?;
                let mask = u64::MAX >> (64 - self.timestamp_bits);
                let mut total = 0;
                for (draw, pair) in ticks[..executed * 4].chunks_exact(4).enumerate() {
                    let prepass_ns = ((pair[1].wrapping_sub(pair[0]) & mask) as f64
                        * self.limits.timestamp_period as f64)
                        as u64;
                    let raster_ns = ((pair[3].wrapping_sub(pair[2]) & mask) as f64
                        * self.limits.timestamp_period as f64)
                        as u64;
                    let ns = prepass_ns + raster_ns;
                    total += ns;
                    let (
                        command,
                        Command::Draw {
                            prepared,
                            width,
                            height,
                            ..
                        },
                    ) = commands
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                        .nth(draw)
                        .unwrap()
                    else {
                        unreachable!()
                    };
                    crate::profile_eprintln!(
                        "opgpu: phase=gpu_draw batch={} draw={draw} command={command} pipeline={:?} profile_key={:016x} guest_key={:016x} vertices={} instances={} extent={}x{} recovery={} gpu_ns={ns} prepass_ns={prepass_ns} raster_ns={raster_ns}",
                        self.phase_stats().batches,
                        prepared.pipeline,
                        prepared.profile_key,
                        prepared.guest_key,
                        prepared.count,
                        prepared.instances,
                        width,
                        height,
                        prefix.is_some()
                    );
                }
                let batch_ns = ((ticks[executed * 4 + 1].wrapping_sub(ticks[executed * 4]) & mask)
                    as f64
                    * self.limits.timestamp_period as f64) as u64;
                crate::profile_eprintln!(
                    "opgpu: phase=gpu_batch batch={} recovery={} draws={executed} gpu_ns={batch_ns}",
                    self.phase_stats().batches,
                    prefix.is_some()
                );
                let mut batch = self.lane.batch.lock().unwrap();
                batch.stats.gpu_draw_ns += total;
                batch.stats.gpu_batch_ns += batch_ns;
            }
        }
        for result in reserved_native.into_iter().flatten() {
            self.native_surface_rewritten(result);
        }
        for c in commands {
            if let Command::SurfaceConversion(work) = c {
                self.surface_conversion_completed(work.result);
            }
            if let Command::Draw { prepared, .. } = c {
                if let Some(textures) = &prepared.textures {
                    textures.completed();
                }
            }
        }
        let read_started = std::time::Instant::now();
        if !retaining && !imported_colour {
            readback.read(0, pixels)?;
        }
        let depth_pixels = if let Some(len) = recording.depth_pixels {
            let mut p = vec![0; len];
            depth_readback.as_mut().unwrap().read(0, &mut p)?;
            Some(p)
        } else {
            None
        };
        self.lane.batch.lock().unwrap().stats.readback_us +=
            read_started.elapsed().as_micros() as u64;
        let colour_gpu = if imported_colour && !retaining {
            Some(readback)
        } else {
            recording.readback = readback.into_cached();
            None
        };
        let depth_gpu = if imported_depth && !retaining {
            depth_readback
        } else {
            recording.depth_readback = depth_readback.map(Buffer::into_cached);
            None
        };
        Ok(Execution {
            earlier_failed,
            flags,
            depth: depth_pixels,
            colour_gpu,
            depth_gpu,
            native_colour: recording.native_colour.take(),
            native_depth: recording.native_depth.take(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ash::vk::Handle;
    #[test]
    fn unchanged_depth_omits_store_for_tiled_linear_and_replayed_loads() {
        use crate::lifetime_tests::{events, Event};
        for format in [DepthFormat::D16, DepthFormat::D32, DepthFormat::D32S8] {
            for tiled in [false, true] {
                for required in [false, true] {
                    let gpu = crate::lifetime_tests::gpu();
                    let tables = opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2);
                    let layout = |bytes| {
                        opgpu_tiling::Layout::new(
                            &tables,
                            opgpu_tiling::Surface {
                                tile_index: 5,
                                element_bytes: bytes,
                                pitch: 64,
                                height: 64,
                            },
                        )
                        .unwrap()
                    };
                    let plan = TransferPlan::depth_planes(
                        layout(if format == DepthFormat::D16 { 2 } else { 4 }),
                        (format == DepthFormat::D32S8).then(|| layout(1)),
                        16,
                        16,
                    )
                    .unwrap();
                    let bytes = if tiled {
                        plan.tiled_bytes()
                    } else {
                        16 * 16 * format.bytes()
                    };
                    let usage = vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                        | vk::BufferUsageFlags::TRANSFER_SRC
                        | vk::BufferUsageFlags::TRANSFER_DST;
                    let backup = Buffer::scratch(&gpu, 4, usage).unwrap();
                    let snapshots = vec![
                        None,
                        tiled.then(|| {
                            SnapshotBuffer::Owned(Buffer::scratch(&gpu, bytes, usage).unwrap())
                        }),
                    ];
                    let commands = vec![
                        Command::Load {
                            front: vk::Image::from_raw(10),
                            scratch: vk::Image::from_raw(11),
                            initialized: true,
                            clear: false,
                            width: 16,
                            height: 16,
                            pixels: vec![0; 16 * 16 * 4],
                            tiling: None,
                        },
                        Command::DepthLoad {
                            publication_required: required,
                            image: vk::Image::from_raw(12),
                            format,
                            width: 16,
                            height: 16,
                            pixels: vec![0; bytes],
                            tiling: tiled.then_some(plan),
                        },
                    ];
                    for prefix in [None, Some(0)] {
                        let before = events().len();
                        let tile_before = gpu.surface_stats().depth_tile_bytes;
                        let result = gpu
                            .execute_batch(
                                &commands,
                                prefix,
                                &mut [0; 16 * 16 * 4],
                                &backup,
                                &[],
                                &snapshots,
                                [None, None],
                                None,
                                false,
                                &[],
                                [None, None],
                                None,
                            )
                            .unwrap();
                        assert_eq!(result.depth.is_some(), required);
                        assert_eq!(
                            events()[before..]
                                .iter()
                                .any(|e| *e == Event::Object("image_readback", 12)),
                            required
                        );
                        assert!(events()[before..].contains(&Event::FenceComplete));
                        let tile_bytes = gpu.surface_stats().depth_tile_bytes - tile_before;
                        assert_eq!(tile_bytes != 0, required && tiled);
                    }
                }
            }
        }
    }
    #[test]
    fn explicit_depth_destination_overrides_unchanged_hint() {
        use crate::lifetime_tests::{events, Event};
        let gpu = crate::lifetime_tests::gpu();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: 4,
                pitch: 16,
                height: 16,
            },
        )
        .unwrap();
        let mut plan = TransferPlan::depth_planes(layout, None, 1, 1).unwrap();
        let usage = vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST
            | vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let bytes = plan.tiled_bytes();
        let mut baseline = Buffer::scratch(&gpu, bytes, usage).unwrap();
        let mut raw = Buffer::scratch(&gpu, bytes, usage).unwrap();
        baseline.write(0, &vec![0; bytes]).unwrap();
        raw.write(0, &vec![0; bytes]).unwrap();
        let source = gpu.retain_surface(&mut baseline, &mut raw);
        plan.source = Some(SurfaceSource::Retained(source));
        let backup = Buffer::scratch(&gpu, 4, usage).unwrap();
        let commands = || {
            vec![
                Command::Load {
                    front: vk::Image::from_raw(10),
                    scratch: vk::Image::from_raw(11),
                    initialized: true,
                    clear: false,
                    width: 1,
                    height: 1,
                    pixels: vec![0; 4],
                    tiling: None,
                },
                Command::DepthLoad {
                    publication_required: false,
                    image: vk::Image::from_raw(12),
                    format: DepthFormat::D32,
                    width: 1,
                    height: 1,
                    pixels: vec![],
                    tiling: Some(plan.clone()),
                },
            ]
        };
        let destination = host_import::admission_test_range(&gpu, bytes);
        let snapshots = vec![
            None,
            Some(SnapshotBuffer::Owned(
                Buffer::scratch(&gpu, bytes, usage).unwrap(),
            )),
        ];
        for separate_planes in [false, true] {
            let before = events().len();
            let destinations = [None, (!separate_planes).then_some(destination)];
            let planes = if separate_planes {
                vec![(0, destination, false)]
            } else {
                vec![]
            };
            let result = gpu
                .execute_batch(
                    &commands(),
                    None,
                    &mut [0; 4],
                    &backup,
                    &[],
                    &snapshots,
                    destinations,
                    None,
                    false,
                    &planes,
                    [None, None],
                    None,
                )
                .unwrap();
            assert!(result.depth_gpu.is_some());
            assert!(events()[before..].contains(&Event::Object("image_readback", 12)));
            gpu.lane.batch.lock().unwrap().commands.extend(commands());
            let ordinal = gpu
                .seal_interval_planes(4, destinations, planes, None, false)
                .unwrap();
            let sealed = gpu.lane.batch.lock().unwrap().sealed[ordinal].clone();
            // Recovery removes speculative destinations, but the explicit
            // request still requires a private result for ordered publication.
            let replay = gpu
                .execute_batch(
                    &sealed.commands,
                    Some(0),
                    &mut [0; 4],
                    &backup,
                    &[],
                    &snapshots,
                    [None, None],
                    None,
                    false,
                    &[],
                    [None, None],
                    None,
                )
                .unwrap();
            assert!(replay.depth_gpu.is_some());
            gpu.discard_batch();
        }
        gpu.discard_surface(source);
    }

    #[test]
    fn fast_clear_detiles_logical_input_and_replays_from_the_raw_snapshot() {
        fast_clear_case(DepthFormat::D32);
    }

    /// S35 ln19: Z_16 HTILE. The clear is the UNORM16 value in both halves
    /// of the 32-bit fill word; the raw baseline stays physical.
    #[test]
    fn d16_fast_clear_fills_the_unorm16_word_and_keeps_the_raw_snapshot() {
        fast_clear_case(DepthFormat::D16);
    }

    fn fast_clear_case(format: DepthFormat) {
        use crate::lifetime_tests::{events, Event};
        let d16 = format == DepthFormat::D16;
        let gpu = crate::lifetime_tests::gpu();
        let layout = opgpu_tiling::Layout::new(
            &opgpu_tiling::Tables::liverpool(opgpu_tiling::RowSize::Kib2),
            opgpu_tiling::Surface {
                tile_index: 5,
                element_bytes: if d16 { 2 } else { 4 },
                pitch: 64,
                height: 64,
            },
        )
        .unwrap();
        let mut plan = TransferPlan::depth_planes(layout, None, 16, 16).unwrap();
        let clear = if d16 { 0xc000_c000 } else { 0.75f32.to_bits() };
        plan.depth_clear = Some(clear);
        plan.htile_bytes = 16384;
        assert!(plan.validate_depth(format, 16, 16).is_ok());
        let zbytes = layout.size_bytes(1) as usize;
        let physical = if d16 {
            0x4000_4000u32
        } else {
            0.25f32.to_bits()
        };
        let mut raw = physical.to_le_bytes().repeat(zbytes / 4);
        raw.extend(vec![0; plan.htile_bytes]);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
            | vk::BufferUsageFlags::TRANSFER_SRC
            | vk::BufferUsageFlags::TRANSFER_DST;
        let mut snapshots = vec![
            None,
            Some(SnapshotBuffer::Owned(
                Buffer::scratch(&gpu, raw.len(), usage).unwrap(),
            )),
        ];
        let backup = Buffer::scratch(&gpu, 4, usage).unwrap();
        let commands = vec![
            Command::Load {
                front: vk::Image::from_raw(10),
                scratch: vk::Image::from_raw(11),
                initialized: true,
                clear: false,
                width: 16,
                height: 16,
                pixels: vec![17; 16 * 16 * 4],
                tiling: None,
            },
            Command::DepthLoad {
                publication_required: true,
                image: vk::Image::from_raw(12),
                format,
                pixels: raw.clone(),
                tiling: Some(plan),
                width: 16,
                height: 16,
            },
        ];
        for (count, prefix) in [None, Some(0)].into_iter().enumerate() {
            let executed = gpu
                .execute_batch(
                    &commands,
                    prefix,
                    &mut [0; 16 * 16 * 4],
                    &backup,
                    &[],
                    &snapshots,
                    [None, None],
                    None,
                    false,
                    &[],
                    [None, None],
                    None,
                )
                .unwrap();
            assert_eq!(
                events()
                    .iter()
                    .filter(|e| **e == Event::Object("surface_source", clear as u64))
                    .count(),
                count + 1,
                "real detile dispatch must read logical Z, also on prefix replay"
            );
            let output = executed.depth.unwrap();
            assert_eq!(&output[..zbytes], clear.to_le_bytes().repeat(zbytes / 4));
            assert_eq!(&output[zbytes..], 0xfffc_000fu32.to_le_bytes().repeat(4096));
            let mut baseline = vec![0; raw.len()];
            snapshots[1]
                .as_mut()
                .unwrap()
                .read(0, &mut baseline)
                .unwrap();
            assert_eq!(
                baseline, raw,
                "publication/recovery baseline must stay physical"
            );
        }
        drop((snapshots, backup));
        gpu.destroy_resource_pools();
    }
    pub(super) fn draw() -> Command {
        Command::Draw {
            prepared: Prepared {
                blend: Default::default(),
                mrt_blend: None,
                blend_constants: [0.; 4],
                stencil_reference: [0; 2],
                depth_bounds: None,
                profile_key: 0,
                guest_key: 0,
                textures: None,
                pipeline: pipeline::PipelineRef::Ready(vk::Pipeline::null()),
                layout: vk::PipelineLayout::null(),
                viewport: vk::Viewport::default(),
                scissor: vk::Rect2D::default(),
                push: [0; 96],
                count: 3,
                instances: 1,
                vertex_prepass: None,
                launch: None,
            },
            source: vk::Image::null(),
            image: vk::Image::null(),
            renderpass: vk::RenderPass::null(),
            framebuffer: vk::Framebuffer::null(),
            width: 1,
            height: 1,
            status: (vk::Buffer::null(), 0),
            depth_image: None,
        }
    }
    fn private_draw(reverse: bool, depth: bool) -> Command {
        let mut c = draw();
        if let Command::Draw {
            prepared,
            source,
            image,
            depth_image,
            ..
        } = &mut c
        {
            prepared.launch = Some(LaunchSnapshot::from_bytes(vec![0; 160], 1024, vec![]));
            *source = vk::Image::from_raw(if reverse { 2 } else { 1 });
            *image = vk::Image::from_raw(if reverse { 1 } else { 2 });
            *depth_image = depth.then(|| vk::Image::from_raw(3));
        }
        c
    }
    #[test]
    fn pass_groups_keep_heap_changes_depth_and_legacy_boundaries() {
        let commands = vec![
            clear(0, 16384),
            private_draw(false, false),
            clear(0, 16384),
            private_draw(true, false),
            // A subset upload of identical zero bytes is safe too.
            upload(64, 16, 0),
            private_draw(false, false),
            // A real guest/mirror change must finish the pass first.
            upload(64, 16, 7),
            private_draw(true, false),
            private_draw(false, true),
            private_draw(true, true),
            draw(),
            clear(0, 16384),
            private_draw(false, false),
        ];
        let redundant = redundant_writes(&commands);
        assert!(redundant[2] && redundant[4]);
        assert!(!redundant[6] && !redundant[11]);
        assert_eq!(
            render_groups(&commands, &redundant),
            vec![vec![1, 3, 5], vec![7], vec![8, 9], vec![10], vec![12]]
        );
        // Prefix recovery replans against its own final committed image. The
        // speculative group's choice of destination must not survive truncation.
        assert_eq!(
            render_groups(&commands[..4], &redundant[..4]),
            vec![vec![1, 3]]
        );
        assert_eq!(
            render_groups(&commands[..3], &redundant[..3]),
            vec![vec![1]]
        );
        let uncommitted = vec![private_draw(false, false), private_draw(false, false)];
        assert_eq!(
            render_groups(&uncommitted, &[false; 2]),
            vec![vec![0], vec![1]]
        );
    }
    #[test]
    fn redundant_uploads_require_exact_bytes_and_no_overlapping_write() {
        let commands = vec![
            upload(0, 32, 9),
            upload(8, 8, 9),
            upload(16, 8, 3),
            upload(8, 8, 9),
            clear(64, 32),
            upload(72, 8, 0),
            upload(72, 8, 1),
            clear(64, 32),
        ];
        assert_eq!(
            redundant_writes(&commands),
            vec![false, true, false, false, false, true, false, false]
        );
    }
    #[test]
    fn indexed_redundant_writes_match_frozen_oracle() {
        // Deterministic random streams exercise multiple buffers, touching and
        // overlapping ranges, equal/subset writes, zero lengths and both draw
        // kinds. Small domains deliberately make collisions frequent.
        let mut seed = 0x49_0006u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for stream in 0..256 {
            let mut commands = Vec::new();
            for _ in 0..512 {
                let kind = random() % 20;
                if kind < 2 {
                    commands.push(if kind == 0 {
                        draw()
                    } else {
                        private_draw(false, false)
                    });
                    continue;
                }
                let buffer = vk::Buffer::from_raw(1 + random() % 3);
                let offset = random() % 129;
                let len = (random() % 33) as usize;
                commands.push(if kind < 8 {
                    Command::Clear {
                        buffer,
                        offset,
                        len,
                    }
                } else {
                    let value = (random() % 3) as u8;
                    let mut bytes = vec![value; len];
                    if kind == 19 {
                        for b in &mut bytes {
                            *b = random() as u8;
                        }
                    }
                    Command::Upload {
                        buffer,
                        offset,
                        bytes,
                    }
                });
            }
            assert_eq!(
                redundant_writes(&commands),
                redundant_writes_oracle(&commands),
                "stream {stream}"
            );
        }
    }

    #[test]
    fn indexed_redundant_writes_preserve_empty_endpoints_and_whole_write_invalidation() {
        let commands = vec![
            clear(8, 0),
            upload(8, 8, 5), // Empty and nonempty writes share a start.
            upload(16, 0, 0),
            upload(12, 4, 5), // Redundant subset does not replace its container.
            clear(12, 4),     // Discards the whole [8, 16) prior write.
            upload(8, 4, 5),  // Must remain even though those bytes were untouched.
            clear(8, 0),
            upload(0, 16, 0),
            clear(16, 0),
            clear(4, 0),
            private_draw(false, false),
            clear(0, 16),
            draw(),
            clear(0, 16), // Legacy draw clears knowledge.
            clear(16, 8), // Adjacent writes cannot prove their union redundant.
            clear(0, 24),
        ];
        assert_eq!(
            redundant_writes(&commands),
            redundant_writes_oracle(&commands)
        );
        assert_eq!(
            redundant_writes(&commands),
            vec![
                false, false, true, true, false, false, true, false, true, true, false, true,
                false, false, false, false
            ]
        );
    }

    #[test]
    fn indexed_redundant_writes_bound_disjoint_upload_operations() {
        const N: usize = 50_000;
        let mut commands: Vec<_> = (0..N).map(|i| upload(i as u64 * 8, 4, 1)).collect();
        let mut operations = 0;
        let redundant = indexed_redundant_writes(&commands, || operations += 1);
        assert!(redundant.iter().all(|&r| !r));
        // Four ordered-map operations per disjoint write, each O(log N).
        assert!(
            operations <= 4 * N,
            "{operations} map operations for {N} uploads"
        );
        // A covering write removes each old interval once, rather than
        // repeatedly scanning them. Then its subset writes are redundant.
        commands.push(clear(0, N * 8));
        commands.extend((0..N).map(|i| upload(i as u64 * 8, 4, 0)));
        operations = 0;
        let redundant = indexed_redundant_writes(&commands, || operations += 1);
        assert!(!redundant[N]);
        assert!(redundant[N + 1..].iter().all(|&r| r));
        assert!(operations <= 8 * N + 4, "{operations} map operations");
    }

    #[test]
    fn cpu_recording_scratch_is_disjoint_and_returns_empty() {
        let mut first = ScratchLease::new();
        first.0.pushes.resize(32, [0xa5; 96]);
        first.0.offsets.extend([4, 8, 12]);
        first.0.group_at.extend([Some(7), None]);
        let mut pending = ScratchLease::new();
        pending.0.pushes.resize(32, [0x59; 96]);
        assert_ne!(first.0.pushes.as_ptr(), pending.0.pushes.as_ptr());
        drop(first);
        let reused = ScratchLease::new();
        assert!(reused.0.pushes.is_empty());
        assert!(reused.0.offsets.is_empty());
        assert!(reused.0.group_at.is_empty());
        assert!(pending.0.pushes.iter().all(|p| *p == [0x59; 96]));
    }

    #[test]
    fn final_interval_owner_recycles_empty_command_capacity() {
        let source: std::sync::Arc<[u8]> = vec![0xa5; 16].into();
        let mut command = private_draw(false, false);
        if let Command::Draw { prepared, .. } = &mut command {
            let mut launch = LaunchSnapshot::new(160, 1024, vec![], &PreparationProfile::default());
            launch.write(64, source.clone());
            prepared.launch = Some(launch);
        }
        let interval = std::sync::Arc::new(SealedInterval {
            commands: vec![command],
            cold_pipelines: false,
            pixels: 0,
            destinations: [None, None],
            depth_planes: vec![],
            held_depth: None,
            retaining: false,
            native: [None, None],
            state: Mutex::new(IntervalState::Sealed),
        });
        let replay = interval.clone();
        drop(interval);
        assert_eq!(std::sync::Arc::strong_count(&source), 2);
        drop(replay);
        assert_eq!(std::sync::Arc::strong_count(&source), 1);
        if let Some(recycled) = command_storage().lock().unwrap().take(()) {
            assert!(recycled.is_empty());
            assert!(recycled.capacity() >= 1);
        }
    }

    #[test]
    fn launch_sources_are_shared_and_replayed_with_clean_gaps() {
        let profile = PreparationProfile::default();
        let source: std::sync::Arc<[u8]> = vec![0xa5; 32].into();
        let mut launch = LaunchSnapshot::new(160, 1024, vec![(144, 152)], &profile);
        launch.write(64, source.clone());
        let LaunchSource::Shared(shared) = &launch.writes[0].1 else {
            panic!("shared source")
        };
        assert!(std::sync::Arc::ptr_eq(&source, shared));
        for base in [8192u64, 16384, 8192] {
            let mut push = [0; 96];
            for at in [8, 16, 24, 40, 80, 88] {
                push[at..at + 8].copy_from_slice(&1024u64.to_le_bytes());
            }
            let mut mapped = vec![0x59; 160];
            launch.relocate_into(&mut mapped, base, &mut push).unwrap();
            let mut expected = vec![0; 160];
            expected[64..96].copy_from_slice(&source);
            expected[144..152].copy_from_slice(&(base + 152).to_le_bytes());
            assert_eq!(mapped, expected);
        }
        drop(launch);
        let empty = LaunchSnapshot::new(160, 1024, vec![], &profile);
        assert!(empty.writes.is_empty());
        assert_eq!(std::sync::Arc::strong_count(&source), 1);
    }

    #[test]
    fn launch_recipe_matches_dense_image_for_sgprs_tables_feedback_and_replay() {
        let profile = PreparationProfile::default();
        let indices: std::sync::Arc<[u8]> = (0..24).collect();
        let table: std::sync::Arc<[u8]> = vec![0x31; 2496].into();
        // A 128 KiB root plus two 32 KiB L2 tables, as in a typical launch.
        let feedback: std::sync::Arc<[u8]> = vec![0; 196608].into();
        for prefix_words in [4, 20] {
            let words: Vec<_> = (0..prefix_words).map(|n| 0x12340000 + n).collect();
            let parameters = 168;
            let parameter_len = words.len() * 4 + table.len();
            let feedback_at = (parameters + parameter_len * 2).next_multiple_of(8);
            let len = feedback_at + feedback.len();
            let fixups = vec![
                (feedback_at, feedback_at + 131072),
                (feedback_at + 131072, feedback_at + 196000),
            ];
            let mut launch = LaunchSnapshot::new(len, 1024, fixups.clone(), &profile);
            // Deliberately write out of order. Adjacent shared/inline sources
            // have no overlap; unwritten SGPR slots and alignment stay zero.
            launch.write(feedback_at, feedback.clone());
            launch.write_words(80, &[13, 14]);
            launch.write(144, indices.clone());
            launch.write_bytes(16, &[0x59; 64]);
            let mut dense = vec![0; len];
            dense[16..80].fill(0x59);
            dense[80..84].copy_from_slice(&13u32.to_le_bytes());
            dense[84..88].copy_from_slice(&14u32.to_le_bytes());
            dense[144..168].copy_from_slice(&indices);
            for stage in 0..2 {
                let at = parameters + stage * parameter_len;
                launch.write_words(at, &words);
                launch.write(at + words.len() * 4, table.clone());
                for (dst, word) in dense[at..at + words.len() * 4]
                    .chunks_exact_mut(4)
                    .zip(&words)
                {
                    dst.copy_from_slice(&word.to_le_bytes());
                }
                dense[at + words.len() * 4..at + parameter_len].copy_from_slice(&table);
            }
            for address in [8192u64, 0x100000, 8192] {
                let mut push = [0; 96];
                push[..8].copy_from_slice(&777u64.to_le_bytes());
                for (at, offset) in [
                    (8, 0),
                    (16, 16),
                    (24, 80),
                    (40, 144),
                    (48, feedback_at),
                    (80, parameters),
                    (88, parameters + parameter_len),
                ] {
                    push[at..at + 8].copy_from_slice(&(1024 + offset as u64).to_le_bytes());
                }
                let mut mapped = vec![0xa5; len];
                launch
                    .relocate_into(&mut mapped, address, &mut push)
                    .unwrap();
                let mut expected = dense.clone();
                for &(at, target) in &fixups {
                    expected[at..at + 8].copy_from_slice(&(address + target as u64).to_le_bytes());
                }
                assert_eq!(mapped, expected);
                assert_eq!(&push[..8], &777u64.to_le_bytes());
            }
            assert!(
                feedback.iter().all(|&b| b == 0),
                "canonical metadata never receives host pointers"
            );
        }
        let mut malformed = LaunchSnapshot::new(32, 1024, vec![], &profile);
        malformed.write_bytes(0, &[1; 16]);
        malformed.write_bytes(8, &[2; 16]);
        assert!(malformed
            .relocate_into(&mut [0; 32], 8192, &mut [0; 96])
            .unwrap_err()
            .contains("overlapping"));
        let mut overflow = LaunchSnapshot::new(32, 1024, vec![], &profile);
        overflow.write_bytes(usize::MAX, &[1]);
        assert!(overflow
            .relocate_into(&mut [0; 32], 8192, &mut [0; 96])
            .unwrap_err()
            .contains("source extent"));
    }

    #[test]
    fn launch_relocation_only_changes_private_pointers() {
        let launch = LaunchSnapshot::from_bytes(vec![0; 160], 1024, vec![(144, 152)]);
        let mut push = [0; 96];
        for at in [8, 16, 24, 40, 48, 80, 88] {
            push[at..at + 8].copy_from_slice(&(1024u64 + at as u64).to_le_bytes());
        }
        for at in [0, 56, 64, 72] {
            push[at..at + 8].copy_from_slice(&777u64.to_le_bytes());
        }
        let mut relocated = vec![0; launch.len()];
        launch
            .relocate_into(&mut relocated, 8192, &mut push)
            .unwrap();
        for at in [8, 16, 24, 40, 48, 80, 88] {
            assert_eq!(
                u64::from_le_bytes(push[at..at + 8].try_into().unwrap()),
                8192 + at as u64
            );
        }
        for at in [0, 56, 64, 72] {
            assert_eq!(&push[at..at + 8], &777u64.to_le_bytes());
        }
        assert_eq!(&relocated[144..152], &8344u64.to_le_bytes());
        assert!(launch.writes[0].1.bytes().iter().all(|v| *v == 0));
        push[8..16].copy_from_slice(&999u64.to_le_bytes());
        assert!(launch
            .relocate_into(&mut relocated, 8192, &mut push)
            .is_err());
        let malformed = LaunchSnapshot::from_bytes(vec![0; 16], 1024, vec![(12, 0)]);
        assert!(malformed
            .relocate_into(&mut [0; 16], 8192, &mut push)
            .is_err());
    }
    fn upload(offset: u64, len: usize, value: u8) -> Command {
        Command::Upload {
            buffer: vk::Buffer::from_raw(1),
            offset,
            bytes: vec![value; len],
        }
    }
    fn clear(offset: u64, len: usize) -> Command {
        Command::Clear {
            buffer: vk::Buffer::from_raw(1),
            offset,
            len,
        }
    }
    fn apply_writes(bytes: &mut [u8], commands: &[Command]) {
        for c in commands {
            match c {
                Command::Upload {
                    offset,
                    bytes: data,
                    ..
                } => bytes[*offset as usize..*offset as usize + data.len()].copy_from_slice(data),
                Command::Clear { offset, len, .. } => {
                    bytes[*offset as usize..*offset as usize + len].fill(0)
                }
                _ => {}
            }
        }
    }
    #[test]
    fn cancelled_and_undone_uploads_invalidate_only_their_ranges() {
        let commands = vec![
            upload(0, 1024, 1),
            draw(),
            upload(2048, 16, 2),
            draw(),
            upload(4096, 16, 3),
            draw(),
        ];
        // Prefix recovery for draw 1 executes its preceding upload, but undoes
        // later uploads. Do not force another full initial mirror upload.
        let end = commands
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c, Command::Draw { .. }))
            .nth(1)
            .unwrap()
            .0;
        assert_eq!(
            upload_ranges(&commands[end..]).collect::<Vec<_>>(),
            [(vk::Buffer::from_raw(1), 4096, 16)]
        );
        // Byte oracle: after recovery, the CPU has the final input image but
        // the GPU has only the recovered prefix (including pre-rejection
        // uploads). Applying precisely the invalid ranges must reconcile them.
        let apply = |bytes: &mut [u8], commands: &[Command]| {
            for c in commands {
                if let Command::Upload {
                    offset,
                    bytes: data,
                    ..
                } = c
                {
                    bytes[*offset as usize..*offset as usize + data.len()].copy_from_slice(data);
                }
            }
        };
        let mut canonical = vec![0; 5000];
        apply(&mut canonical, &commands);
        let mut recovered = vec![0; 5000];
        apply(&mut recovered, &commands[..end]);
        assert_ne!(recovered, canonical);
        for (_, off, len) in upload_ranges(&commands[end..]) {
            let off = off as usize;
            recovered[off..off + len].copy_from_slice(&canonical[off..off + len]);
        }
        assert_eq!(recovered, canonical);
        // Admission failure after preparation cancels only the unfinished tail.
        let tail = vec![upload(8192, 16, 4), upload(16384, 4, 0)];
        assert_eq!(
            upload_ranges(&tail).collect::<Vec<_>>(),
            [
                (vk::Buffer::from_raw(1), 8192, 16),
                (vk::Buffer::from_raw(1), 16384, 4)
            ]
        );
    }

    #[test]
    fn rollback_restores_original_inputs_even_when_later_draws_overwrite_shared_ranges() {
        let commands = vec![
            upload(0, 8, 1),
            draw(),
            upload(16, 0, 0), // Empty stage records never become zero-size GPU copies.
            upload(4, 8, 2),
            upload(20, 8, 3),
            draw(),
            upload(24, 8, 4),
            draw(),
        ];
        let ranges = backup_ranges(&commands);
        assert_eq!(
            ranges,
            [
                (vk::Buffer::from_raw(1), 8, 12),
                (vk::Buffer::from_raw(1), 20, 32)
            ]
        );
        let initial = vec![7; 64];
        let apply = |bytes: &mut Vec<u8>, limit: usize| {
            let mut n = 0;
            for c in &commands {
                match c {
                    Command::Draw { .. } => {
                        if n == limit {
                            break;
                        }
                        n += 1;
                    }
                    Command::Upload {
                        offset,
                        bytes: data,
                        ..
                    } => {
                        bytes[*offset as usize..*offset as usize + data.len()].copy_from_slice(data)
                    }
                    _ => (),
                }
            }
        };
        for prefix in 0..3 {
            let mut expected = initial.clone();
            apply(&mut expected, prefix);
            let mut actual = initial.clone();
            apply(&mut actual, usize::MAX);
            for &(_, lo, hi) in &ranges {
                actual[lo as usize..hi as usize]
                    .copy_from_slice(&initial[lo as usize..hi as usize]);
            }
            apply(&mut actual, prefix);
            assert_eq!(actual, expected, "prefix={prefix}");
        }
    }
    #[test]
    fn zero_fills_preserve_prefix_replay_and_cancelled_write_invalidation() {
        let commands = vec![
            clear(0, 8),
            upload(4, 4, 1),
            draw(),
            clear(4, 12),
            upload(20, 8, 2),
            draw(),
            upload(0, 4, 3),
            clear(24, 12),
            draw(),
        ];
        let ranges = backup_ranges(&commands);
        assert_eq!(
            ranges,
            [
                (vk::Buffer::from_raw(1), 8, 16),
                (vk::Buffer::from_raw(1), 20, 36)
            ]
        );
        let initial = vec![0xa5; 64];
        for prefix in 0..3 {
            let end = commands
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c, Command::Draw { .. }))
                .nth(prefix)
                .unwrap()
                .0;
            let mut expected = initial.clone();
            apply_writes(&mut expected, &commands[..end]);
            let mut recovered = initial.clone();
            apply_writes(&mut recovered, &commands);
            for &(_, lo, hi) in &ranges {
                recovered[lo as usize..hi as usize]
                    .copy_from_slice(&initial[lo as usize..hi as usize]);
            }
            apply_writes(&mut recovered, &commands[..end]);
            assert_eq!(recovered, expected, "prefix={prefix}");
            // Reconcile the CPU's final canonical bytes after cancelling the
            // suffix. A cancelled fill invalidates residency just like a copy.
            let mut canonical = initial.clone();
            apply_writes(&mut canonical, &commands);
            for (_, offset, len) in upload_ranges(&commands[end..]) {
                let at = offset as usize;
                recovered[at..at + len].copy_from_slice(&canonical[at..at + len]);
            }
            assert_eq!(recovered, canonical, "invalidation prefix={prefix}");
        }
        let tail = [clear(4096, 16384), upload(32, 4, 7)];
        assert_eq!(
            upload_ranges(&tail).collect::<Vec<_>>(),
            [
                (vk::Buffer::from_raw(1), 4096, 16384),
                (vk::Buffer::from_raw(1), 32, 4)
            ]
        );
    }
}

// All versions use GENERAL. Native sources remain immutable through recovery.
pub(super) unsafe fn copy_native_image(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    source: vk::Image,
    destination: vk::Image,
    aspects: vk::ImageAspectFlags,
    width: u32,
    height: u32,
    uninitialized: bool,
) {
    unsafe {
        image_barrier_aspect(
            d,
            cmd,
            source,
            aspects,
            vk::ImageLayout::GENERAL,
            vk::AccessFlags::MEMORY_WRITE,
            vk::AccessFlags::TRANSFER_READ,
        );
        image_barrier_aspect(
            d,
            cmd,
            destination,
            aspects,
            if uninitialized {
                vk::ImageLayout::UNDEFINED
            } else {
                vk::ImageLayout::GENERAL
            },
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
            vk::AccessFlags::TRANSFER_WRITE,
        );
        let regions: Vec<_> = [
            vk::ImageAspectFlags::COLOR,
            vk::ImageAspectFlags::DEPTH,
            vk::ImageAspectFlags::STENCIL,
        ]
        .into_iter()
        .filter(|a| aspects.contains(*a))
        .map(|aspect| {
            let sub = vk::ImageSubresourceLayers::default()
                .aspect_mask(aspect)
                .layer_count(1);
            vk::ImageCopy::default()
                .src_subresource(sub)
                .dst_subresource(sub)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
        })
        .collect();
        d.cmd_copy_image(
            cmd,
            source,
            vk::ImageLayout::GENERAL,
            destination,
            vk::ImageLayout::GENERAL,
            &regions,
        );
        image_barrier_aspect(
            d,
            cmd,
            destination,
            aspects,
            vk::ImageLayout::GENERAL,
            vk::AccessFlags::TRANSFER_WRITE,
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
        );
    }
}

#[cfg(test)]
#[path = "interval_contract_tests.rs"]
pub(crate) mod interval_contract_tests;

#[cfg(test)]
mod recording_budget_tests {
    use super::*;
    #[test]
    fn attachment_charge_matches_exact_scratch_allocations() {
        let tiled = 2048 * 1088 * 4;
        let linear = 1920 * 1088 * 4;
        assert_eq!(
            Vk::attachment_recording_bytes(tiled, linear),
            2 * tiled + linear
        );
        assert_eq!(scratch_bytes(0), 4);
        for bytes in [17, tiled, linear] {
            assert_eq!(reuse::scratch_capacity(bytes), Some(bytes));
            assert_eq!(scratch_bytes(bytes), bytes);
        }
        // Nine colour+depth intervals no longer reserve power-of-two slack.
        let interval = Vk::attachment_recording_bytes(tiled, linear) * 2;
        assert!(9 * interval < recording_limit(16 * 1024 * 1024 * 1024));
    }
    #[test]
    fn indexed_rollback_spans_match_a_bytewise_oracle_for_fragmented_overwrites() {
        use ash::vk::Handle;
        let mut seed = 17u64;
        for _ in 0..64 {
            let mut initial = RecordingSpans::default();
            let mut rollback = RecordingSpans::default();
            let mut all = RecordingSpans::default();
            let mut initialized = [[false; 256]; 3];
            let mut required = initialized;
            let mut written = initialized;
            for index in 0..256 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let b = ((seed >> 32) % 3) as usize;
                let lo = ((seed >> 40) % 256) as usize;
                let hi = (lo + ((seed >> 24) % 40) as usize).min(256);
                let buffer = vk::Buffer::from_raw(b as u64 + 1);
                all.insert(buffer, lo as u64, hi as u64);
                if index < 100 {
                    initial.insert(buffer, lo as u64, hi as u64);
                } else {
                    rollback.insert_uninitialized(&initial, buffer, lo as u64, hi as u64);
                }
                for at in lo..hi {
                    written[b][at] = true;
                    if index < 100 {
                        initialized[b][at] = true;
                    } else {
                        required[b][at] |= !initialized[b][at];
                    }
                }
                for (spans, expected) in [(&rollback, &required), (&all, &written)] {
                    let mut actual = [[false; 256]; 3];
                    for (&(buffer, a), &z) in &spans.spans {
                        actual[buffer.as_raw() as usize - 1][a as usize..z as usize].fill(true);
                    }
                    assert_eq!(&actual, expected);
                    assert_eq!(
                        spans.bytes,
                        expected.iter().flatten().filter(|&&v| v).count()
                    );
                }
            }
        }
    }
    #[test]
    fn heap_fraction_has_a_portable_floor_and_a_hard_cap() {
        assert_eq!(recording_limit(0), 768 * 1024 * 1024);
        assert_eq!(recording_limit(3 * 1024 * 1024 * 1024), 768 * 1024 * 1024);
        assert_eq!(recording_limit(64 * 1024 * 1024 * 1024), 1024 * 1024 * 1024);
    }
}

#[cfg(test)]
#[path = "interval_tests.rs"]
mod interval_tests;
