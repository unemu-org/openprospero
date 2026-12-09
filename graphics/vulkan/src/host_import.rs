// SPDX-License-Identifier: BSD-2-Clause
//! Retained coherent MAP_SHARED imports, plus a public-device capability probe.
use super::*;
use std::os::fd::AsRawFd;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SharedAliasContract {
    MoltenVk,
    Radv,
}

pub(super) fn shared_alias_contract(
    apple_silicon_macos: bool,
    driver: vk::DriverId,
    vendor: u32,
    device_type: vk::PhysicalDeviceType,
    external_host: bool,
    setting: Option<&std::ffi::OsStr>,
) -> Result<SharedAliasContract, &'static str> {
    if setting == Some(std::ffi::OsStr::new("off")) {
        return Err("host_import_off");
    }
    if !external_host {
        return Err("external_host_extension_missing");
    }
    if device_type != vk::PhysicalDeviceType::INTEGRATED_GPU {
        return Err("unsupported_shared_alias_platform");
    }
    if apple_silicon_macos && driver == vk::DriverId::MOLTENVK && vendor == 0x106b {
        Ok(SharedAliasContract::MoltenVk)
    } else if driver == vk::DriverId::MESA_RADV && vendor == 0x1002 {
        // Mesa's radv_GetMemoryHostPointerPropertiesEXT admits non-WC GTT;
        // radv_amdgpu_winsys_bo_from_ptr imports the user's pages.
        // HOST_CACHED plus the startup alias probe is required:
        // Vulkan's coherent flag alone does not cover separate mmap aliases.
        Ok(SharedAliasContract::Radv)
    } else {
        Err("unsupported_shared_alias_platform")
    }
}

pub(super) const IMPORT_USAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::from_raw(
    vk::BufferUsageFlags::TRANSFER_SRC.as_raw()
        | vk::BufferUsageFlags::TRANSFER_DST.as_raw()
        | vk::BufferUsageFlags::STORAGE_BUFFER.as_raw()
        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS.as_raw(),
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportBackend {
    HostPointer,
    DmaBuf,
}

// Contract selection (including the kill switch) precedes transport selection.
pub(super) fn select_import_backend(
    contract: Option<SharedAliasContract>,
    host_pointer: bool,
    dma_buf: bool,
) -> Option<ImportBackend> {
    match contract {
        Some(SharedAliasContract::Radv) if dma_buf => Some(ImportBackend::DmaBuf),
        Some(_) if host_pointer => Some(ImportBackend::HostPointer),
        _ => None,
    }
}

pub(super) fn imported_memory_type(
    memory: &vk::PhysicalDeviceMemoryProperties,
    buffer_bits: u32,
    pointer_bits: u32,
    contract: SharedAliasContract,
) -> Option<u32> {
    let mask = buffer_bits & pointer_bits;
    let coherent = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
    let find = |flags| {
        (0..memory.memory_type_count).find(|&i| {
            mask & (1 << i) != 0
                && memory.memory_types[i as usize]
                    .property_flags
                    .contains(flags)
        })
    };
    find(coherent | vk::MemoryPropertyFlags::HOST_CACHED).or_else(|| {
        (contract == SharedAliasContract::MoltenVk)
            .then(|| find(coherent))
            .flatten()
    })
}

struct Mapping {
    ptr: *mut libc::c_void,
    len: usize,
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}
impl Vk {
    /// Called only during construction, before the Device can be shared.
    pub(super) fn initialize_host_import(&mut self) -> Result<(), String> {
        if !self.supports_host_import() {
            return Ok(());
        }
        let result = match self.host_import_probe() {
            Err(e) if self.import_contract == Some(SharedAliasContract::MoltenVk) => {
                return Err(format!("required host import probe: {e}"));
            }
            result => result,
        };
        // A probe never counts as guest work, on success or on a safe failure.
        // Unconfirmed GPU completion retains the existing fail-stop (_exit(70)).
        {
            let mut imports = self.imports.lock().unwrap();
            imports.destroy(&self.device);
            *imports = Default::default();
        }
        *self.lane.batch.lock().unwrap() = Batch::default();
        self.lane.wait_attribution.lock().unwrap().begin_submit();
        match result {
            Ok(report) => {
                crate::profile_eprintln!("opgpu: phase=host_import_probe {report}");
                crate::profile_eprintln!("opgpu: phase=host_import_contract enabled=true reason=alias_probe_passed contract={:?}", self.import_contract);
            }
            Err(reason) => {
                let device = std::sync::Arc::get_mut(&mut self.shared)
                    .expect("host import probe before sharing Device");
                device.external_host = None;
                #[cfg(target_os = "linux")]
                {
                    device.dma_import = None;
                }
                device.import_alignment = 0;
                device.import_contract = None;
                crate::profile_eprintln!("opgpu: phase=host_import_contract enabled=false reason=alias_probe_failed detail={reason:?}");
            }
        }
        Ok(())
    }

    pub fn host_import_probe(&self) -> Result<String, String> {
        if !self.supports_host_import() {
            return Ok("supported=false".into());
        }
        let alignment = self.import_alignment as usize;
        let length = (64 * 1024usize).next_multiple_of(alignment);
        #[cfg(target_os = "linux")]
        if self.dma_import.is_some() {
            let file = crate::udmabuf::sealed_memfd(length)?;
            return self.probe_shared_file(file, length);
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "opgpu-host-import-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
        file.set_len(length as u64).map_err(|e| e.to_string())?;
        self.probe_shared_file(file.into(), length)
    }

    pub(super) fn probe_shared_file(
        &self,
        file: std::os::fd::OwnedFd,
        length: usize,
    ) -> Result<String, String> {
        let alignment = self.import_alignment;
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err("probe shared mmap".into());
        }
        let mapping = Mapping { ptr, len: length };
        let source = SharedRegion {
            file: std::sync::Arc::new(file),
            region_offset: 0,
            region_len: length as u64,
            offset: 0,
            len: length,
        };
        // Exercise the production importer, with a distinct MAP_SHARED CPU alias
        // exactly as vhost uses, including the contract's memory-type checks.
        let imported = self.import_shared(&source).ok_or_else(|| {
            format!(
                "no usable coherent host import: {:?}",
                self.host_import_fallbacks()
            )
        })?;
        let (buffer, offset) = self.imported_buffer(&imported)?;
        let mut copy = Buffer::new(
            self,
            length,
            vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
        )?;
        let _queue = self.submission.lock().map_err(|_| "queue poisoned")?;
        // Cover many cache lines and every page, rather than a single word.
        let pattern: Vec<u8> = (0..length / 4)
            .flat_map(|i| (0x7391a6c2u32 ^ (i as u32).wrapping_mul(0x9e3779b9)).to_le_bytes())
            .collect();
        for (i, &byte) in pattern.iter().enumerate() {
            unsafe { std::ptr::write_volatile(mapping.ptr.cast::<u8>().add(i), byte) };
        }
        self.commands(|d, cmd| unsafe {
            let b = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::HOST,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &b,
                &[],
                &[],
            );
            d.cmd_copy_buffer(
                cmd,
                buffer,
                copy.buffer,
                &[vk::BufferCopy {
                    src_offset: offset,
                    dst_offset: 0,
                    size: length as u64,
                }],
            );
            let b = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &b,
                &[],
                &[],
            );
        })?;
        let mut bytes = vec![0; length];
        copy.read(0, &mut bytes)?;
        if bytes != pattern {
            return Err("GPU did not read shared CPU writes".into());
        }
        for byte in &mut bytes {
            *byte = !*byte;
        }
        copy.write(0, &bytes)?;
        self.commands(|d, cmd| unsafe {
            let b = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::HOST_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::HOST,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &b,
                &[],
                &[],
            );
            d.cmd_copy_buffer(
                cmd,
                copy.buffer,
                buffer,
                &[vk::BufferCopy {
                    src_offset: 0,
                    dst_offset: offset,
                    size: length as u64,
                }],
            );
            let b = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &b,
                &[],
                &[],
            );
        })?;
        for (i, &byte) in bytes.iter().enumerate() {
            if unsafe { std::ptr::read_volatile(mapping.ptr.cast::<u8>().add(i)) } != byte {
                return Err(format!(
                    "GPU writes did not reach shared CPU mapping at byte {i}"
                ));
            }
        }
        Ok(format!("supported=true alignment={alignment} coherent=true shared_mmap_read_write=true round_trip_bytes={length} buffer_device_address=true device_address_low_bits={}",imported.address()&16383))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires supported host import; bounded fragmented-view churn and fence-safe retirement"]
    fn fragmented_import_view_churn_is_bounded_and_retires_after_fences() {
        let gpu = Vk::new().unwrap();
        if !gpu.supports_host_import() {
            crate::profile_eprintln!("SKIP unsupported host import platform");
            return;
        }
        let path = std::env::temp_dir().join(format!("opgpu-view-churn-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(65536).unwrap();
        let file: std::os::fd::OwnedFd = file.into();
        #[cfg(target_os = "linux")]
        let file = if gpu.dma_import.is_some() {
            crate::udmabuf::sealed_memfd(65536).unwrap()
        } else {
            file
        };
        exercise_fragmented_windows(&gpu, file);
    }

    fn exercise_fragmented_windows(gpu: &Vk, file: std::os::fd::OwnedFd) {
        let source = SharedRegion {
            file: std::sync::Arc::new(file),
            region_offset: 0,
            region_len: 32768,
            offset: 0,
            len: 4096,
        };
        for round in 0..3 {
            let mut last = None;
            for i in 0..MAX_VIEWS + 64 {
                let first_offset = (i % 1024) * 4;
                let mut a = source.clone();
                a.offset = (i / 1024 * 4096 + first_offset) as u64;
                a.len = 4096 - first_offset;
                let mut b = source.clone();
                b.region_offset = 32768;
                b.offset = 32768;
                let parts = [
                    gpu.import_shared(&a).unwrap(),
                    gpu.import_shared(&b).unwrap(),
                ];
                let range = gpu.join_imports(&parts, first_offset).unwrap();
                if i < MAX_VIEWS {
                    last = Some(range.expect("view admitted within budget"));
                } else {
                    assert!(range.is_none(), "overflow must use mirror");
                }
            }
            let last = last.unwrap();
            let stats = gpu.host_import_stats();
            assert_eq!(stats.active_views, MAX_VIEWS as u64);
            assert!(stats.active_translation_bytes <= MAX_VIEW_BYTES as u64);
            // Submit a real GPU read of the last table, wait for its fence,
            // then retire. Uncertain completion takes the production fail-stop.
            let (table, size) = {
                let imports = gpu.imports.lock().unwrap();
                let v = &imports.views[last.index];
                (v.table.buffer, v.table.size)
            };
            let mut readback = Buffer::new(&gpu, size, vk::BufferUsageFlags::TRANSFER_DST).unwrap();
            {
                let _queue = gpu.submission.lock().unwrap();
                gpu.commands(|d, cmd| unsafe {
                    d.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::HOST,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::DependencyFlags::empty(),
                        &[vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::HOST_WRITE)
                            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)],
                        &[],
                        &[],
                    );
                    d.cmd_copy_buffer(
                        cmd,
                        table,
                        readback.buffer,
                        &[vk::BufferCopy {
                            src_offset: 0,
                            dst_offset: 0,
                            size: size as u64,
                        }],
                    );
                    d.cmd_pipeline_barrier(
                        cmd,
                        vk::PipelineStageFlags::TRANSFER,
                        vk::PipelineStageFlags::HOST,
                        vk::DependencyFlags::empty(),
                        &[vk::MemoryBarrier::default()
                            .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                            .dst_access_mask(vk::AccessFlags::HOST_READ)],
                        &[],
                        &[],
                    );
                })
                .unwrap();
            }
            let mut bytes = vec![0; size];
            readback.read(0, &mut bytes).unwrap();
            assert_eq!(u64::from_le_bytes(bytes[..8].try_into().unwrap()), 4092);
            gpu.retire_import_views();
            assert!(gpu.validate_import(&last).is_err());
            let stats = gpu.host_import_stats();
            assert_eq!(stats.active_views, 0);
            assert_eq!(stats.active_translation_bytes, 0);
            assert_eq!(stats.retired_views, (round + 1) * MAX_VIEWS as u64);
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires Linux RADV APU, memfd and /dev/udmabuf; every page, both directions"]
    fn dma_buf_memfd_round_trip() {
        let gpu = Vk::new().unwrap();
        assert!(
            gpu.dma_import.is_some(),
            "dma-buf startup probe failed; inspect diagnostics"
        );
        assert_eq!(gpu.host_import_stats().regions, 0);
        assert_eq!(gpu.phase_stats().command_buffers, 0);
        let length = (64 * 1024usize).next_multiple_of(gpu.import_alignment as usize);
        let report = gpu
            .probe_shared_file(crate::udmabuf::sealed_memfd(length).unwrap(), length)
            .unwrap();
        assert!(report.contains("shared_mmap_read_write=true"));
        assert_eq!(gpu.host_import_stats().regions, 1);
        assert_eq!(gpu.phase_stats().command_buffers, 2);
        crate::profile_eprintln!("dma_buf_memfd_round_trip {report}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires Linux RADV APU and /dev/udmabuf; fragmented windows, bounded churn, completed fences"]
    fn dma_buf_fragmented_windows_and_retirement() {
        let gpu = Vk::new().unwrap();
        assert!(
            gpu.dma_import.is_some(),
            "dma-buf startup probe failed; inspect diagnostics"
        );
        exercise_fragmented_windows(&gpu, crate::udmabuf::sealed_memfd(65536).unwrap());
        assert_eq!(gpu.host_import_stats().regions, 2);
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires Linux RADV APU; diagnose anonymous versus memfd external-host userptr imports"]
    fn radv_host_pointer_anonymous_vs_memfd() {
        // Bypass only the startup probe, so its expected shared-file failure
        // cannot hide the external-host extension from this diagnostic.
        let gpu = Vk::new_with_import_probe(false).unwrap();
        assert_eq!(gpu.import_contract, Some(SharedAliasContract::Radv));
        assert!(gpu.external_host.is_some());
        // Use the physical external-host limit even when dma-buf was selected.
        let pd = unsafe { gpu.instance.enumerate_physical_devices().unwrap()[0] };
        let mut host = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut host);
        unsafe {
            gpu.instance
                .get_physical_device_properties2(pd, &mut properties);
        }
        let alignment = (host.min_imported_host_pointer_alignment as usize)
            .max(crate::udmabuf::page_size().unwrap());
        assert!(alignment.is_power_of_two());
        let len = (65536usize).next_multiple_of(alignment);
        let file = crate::udmabuf::sealed_memfd(len).unwrap();
        let attempt = |shared: bool| {
            let reserved = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len + alignment,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            assert_ne!(reserved, libc::MAP_FAILED);
            let aligned = (reserved as usize + alignment - 1) & !(alignment - 1);
            let prefix = aligned - reserved as usize;
            let suffix = alignment - prefix;
            unsafe {
                if prefix != 0 {
                    libc::munmap(reserved, prefix);
                }
                if suffix != 0 {
                    libc::munmap((aligned + len) as *mut _, suffix);
                }
            }
            let mapping = Mapping {
                ptr: aligned as *mut _,
                len,
            };
            if shared {
                assert_eq!(
                    unsafe {
                        libc::mmap(
                            mapping.ptr,
                            len,
                            libc::PROT_READ | libc::PROT_WRITE,
                            libc::MAP_SHARED | libc::MAP_FIXED,
                            file.as_raw_fd(),
                            0,
                        )
                    },
                    mapping.ptr
                );
            }
            for i in (0..len).step_by(crate::udmabuf::page_size().unwrap()) {
                unsafe {
                    std::ptr::write_volatile(mapping.ptr.cast::<u8>().add(i), 0x57);
                }
            }
            gpu.create_pointer_import(mapping.ptr, len)
                .map(|buffer| unsafe { buffer.destroy(&gpu.device) })
        };
        let anonymous = attempt(false);
        let shared = attempt(true);
        crate::profile_eprintln!(
            "radv_host_pointer anonymous={anonymous:?} memfd_shared={shared:?} bytes={len}"
        );
        assert!(
            anonymous.is_ok(),
            "anonymous host pointer should import: {anonymous:?}"
        );
        assert!(
            shared
                .as_ref()
                .is_err_and(|e| e.contains("ERROR_INVALID_EXTERNAL_HANDLE")),
            "expected memfd userptr rejection; recheck ANONONLY hypothesis: {shared:?}"
        );
    }

    #[test]
    fn backend_selection_respects_contract_and_transport_availability() {
        use ImportBackend::*;
        use SharedAliasContract::*;
        assert_eq!(select_import_backend(Some(Radv), true, true), Some(DmaBuf));
        assert_eq!(select_import_backend(Some(Radv), false, true), Some(DmaBuf));
        assert_eq!(
            select_import_backend(Some(Radv), true, false),
            Some(HostPointer)
        );
        assert_eq!(select_import_backend(Some(Radv), false, false), None);
        assert_eq!(
            select_import_backend(Some(MoltenVk), true, true),
            Some(HostPointer)
        );
        assert_eq!(select_import_backend(Some(MoltenVk), false, true), None);
        for host in [false, true] {
            for dma in [false, true] {
                assert_eq!(select_import_backend(None, host, dma), None);
            }
        }
        let off = shared_alias_contract(
            false,
            vk::DriverId::MESA_RADV,
            0x1002,
            vk::PhysicalDeviceType::INTEGRATED_GPU,
            true,
            Some(std::ffi::OsStr::new("off")),
        )
        .ok();
        assert_eq!(select_import_backend(off, true, true), None);
    }

    #[test]
    #[ignore = "requires Vulkan; evaluate installed driver's file-backed coherent host import"]
    fn shared_host_memory_import_capability_and_alias_probe() {
        let gpu = Vk::new().unwrap();
        assert_eq!(
            gpu.phase_stats().command_buffers,
            0,
            "startup probe must not count as guest work"
        );
        assert_eq!(
            gpu.host_import_stats().regions,
            0,
            "startup probe must not count as guest import use"
        );
        let report = gpu
            .host_import_probe()
            .expect("required host import alias probe");
        crate::profile_eprintln!("host_import device={:?} {report}", gpu.name);
    }

    #[test]
    #[ignore = "requires admitted Vulkan host import; strict startup alias probe and imported-buffer round trip"]
    fn shared_host_memory_import_round_trip() {
        let gpu = Vk::new().unwrap();
        assert!(
            gpu.supports_host_import(),
            "host import disabled on {:?}; inspect startup diagnostics and OPGPU_HOST_IMPORT",
            gpu.name
        );
        assert_eq!(gpu.host_import_stats().regions, 0);
        assert_eq!(gpu.phase_stats().command_buffers, 0);
        let report = gpu.host_import_probe().expect("imported-buffer round trip");
        assert!(report.contains("supported=true"));
        assert!(report.contains("shared_mmap_read_write=true"));
        assert_eq!(gpu.host_import_stats().regions, 1);
        assert_eq!(gpu.phase_stats().command_buffers, 2);
        crate::profile_eprintln!("host_import_round_trip device={:?} {report}", gpu.name);
    }
}
/// Retained physical backing metadata. The caller obtains this only after MAP
/// translation; it carries no GPU VA permissions. All arithmetic is rechecked.
#[derive(Clone, Debug)]
pub struct SharedRegion {
    pub file: std::sync::Arc<std::os::fd::OwnedFd>,
    pub region_offset: u64,
    pub region_len: u64,
    pub offset: u64,
    pub len: usize,
}
/// Read-only admission result. An unprobed window is not a successful import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedImportStatus {
    Imported { address: u64 },
    EligibleUnknown,
    Copy,
}
/// Opaque reference into this Vk's retained imports. Never dereferenced by CPU.
/// `window` names the import window of a direct range (0 for a fragmented
/// view): a released slot can be reused, so the index alone is not identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImportedRange {
    owner: u64,
    index: usize,
    window: u64,
    offset: u64,
    len: usize,
    address: u64,
    fragmented: bool,
    epoch: u64,
}
impl ImportedRange {
    pub fn address(&self) -> u64 {
        self.address
    }
    /// The import window of a direct range; `None` for a fragmented view.
    pub fn window(&self) -> Option<u64> {
        (!self.fragmented).then_some(self.window)
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn is_word_aligned(&self) -> bool {
        if self.fragmented {
            self.offset & 3 == 0
        } else {
            self.address & 3 == 0
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct HostImportStats {
    pub read_view_hits: u64,
    pub read_view_misses: u64,
    pub regions: u64,
    pub fallback_regions: u64,
    pub imported_bytes: u64,
    pub selected_bytes: u64,
    pub attachment_bytes: u64,
    pub texture_bytes: u64,
    pub fallback_requests: u64,
    pub published_bytes: u64,
    pub fragmented_views: u64,
    pub translation_bytes: u64,
    pub active_views: u64,
    pub active_translation_bytes: u64,
    pub retired_views: u64,
    /// Totals of windows released while the device lives (`regions` and
    /// `imported_bytes` count live windows only).
    pub released_windows: u64,
    pub released_bytes: u64,
}
/// A holder of raw device addresses into an import window (a shader mirror)
/// keeps a pin. A pinned window is never released; the pin needs no device.
#[derive(Clone, Debug)]
pub struct ImportPin(std::sync::Arc<PinInner>);
#[derive(Debug)]
struct PinInner {
    window: u64,
    address: u64,
    len: u64,
}
impl ImportPin {
    pub fn window(&self) -> u64 {
        self.0.window
    }
    /// First device address of the window.
    pub fn address(&self) -> u64 {
        self.0.address
    }
    pub fn contains(&self, address: u64) -> bool {
        address >= self.0.address && address - self.0.address < self.0.len
    }
}
/// Result of one release round at a completed submit boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportRelease {
    pub windows: u64,
    pub bytes: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostImportFallbackStats {
    pub requests: u64,
    pub bytes: u64,
}
struct Entry {
    id: u64,
    file: std::sync::Arc<std::os::fd::OwnedFd>,
    start: u64,
    end: u64,
    buffer: Option<CachedBuffer>,
    mapping: Option<Mapping>,
    failure: Option<&'static str>,
    // Imported windows only. The entry's own reference is one strong count.
    pin: Option<ImportPin>,
    // `Imports::serial` of the last lookup or validation (LRU age).
    last_use: u64,
}
impl Entry {
    fn pinned(&self) -> bool {
        self.pin
            .as_ref()
            .is_some_and(|p| std::sync::Arc::strong_count(&p.0) > 1)
    }
}
struct View {
    len: usize,
    table: CachedBuffer,
    parts: Vec<ImportedRange>,
    first_offset: usize,
    // Distinct entry slots of `parts`, to age them on a cached hit.
    windows: Vec<usize>,
}
#[derive(Hash, PartialEq, Eq)]
struct ReadViewKey {
    segments: Vec<(u32, u64, usize)>,
    first_offset: usize,
    // Table order preserves overlapping-region precedence. Arc identity, not
    // an fd number that may be recycled, names each current physical owner.
    regions: Vec<(u32, u64, usize, u64, u64, u64, usize)>,
}
impl ReadViewKey {
    fn new(
        segments: &[(u32, u64, usize)],
        first_offset: usize,
        regions: &[(u32, u64, SharedRegion)],
    ) -> Self {
        Self {
            segments: segments.to_vec(),
            first_offset,
            regions: regions
                .iter()
                .map(|(id, base, r)| {
                    (
                        *id,
                        *base,
                        std::sync::Arc::as_ptr(&r.file) as usize,
                        r.region_offset,
                        r.region_len,
                        r.offset,
                        r.len,
                    )
                })
                .collect(),
        }
    }
}
struct ReadView {
    range: ImportedRange,
    // Retain all table identities so a freed Arc's pointer cannot be reused
    // while its key remains cached, even for an unrelated table region.
    _owners: Vec<std::sync::Arc<std::os::fd::OwnedFd>>,
}
#[derive(Default)]
pub(super) struct Imports {
    // Slots; a released window leaves `None` until a new window reuses it.
    entries: Vec<Option<Entry>>,
    free: Vec<usize>,
    // (shared file identity, start, end) -> slot. The entry retains the Arc,
    // so the pointer cannot name another file while the key exists.
    by_window: std::collections::HashMap<(usize, u64, u64), usize>,
    next_window: u64,
    // Completed submit boundaries (`Vk::end_submit`).
    serial: u64,
    pub(super) stats: HostImportStats,
    fallbacks: std::collections::BTreeMap<&'static str, HostImportFallbackStats>,
    views: Vec<View>,
    view_epoch: u64,
    view_keys: std::collections::BTreeMap<(usize, Vec<ImportedRange>), usize>,
    read_views: std::collections::HashMap<ReadViewKey, ReadView>,
}
// Hard bounds include all views used by the current command interval. Never
// evict a table while queued LOADs, textures, publication or recovery can use it.
const MAX_VIEWS: usize = 1024;
const MAX_VIEW_BYTES: usize = 16 * 1024 * 1024;
fn view_fits(count: usize, bytes: usize, added: usize) -> bool {
    count < MAX_VIEWS && added <= MAX_VIEW_BYTES.saturating_sub(bytes)
}
/// Import window size. One readable page pins its whole window, and on RADV
/// every window is a GTT BO validated with each submission (global BO list),
/// so a sparse guest layout in 256 MiB windows pinned far more than it used
/// (S35 ln22: 24 windows, 6 GiB, out of GTT). MoltenVK keeps 256 MiB: unified
/// memory has no separate GTT limit and fewer buffers mean less per-encoder
/// residency work.
pub(super) const WINDOW_BYTES: u64 = 256 * 1024 * 1024;
pub(super) const RADV_WINDOW_BYTES: u64 = 64 * 1024 * 1024;
/// Completed submits a window must go unused before release is considered.
pub const RELEASE_AGE: u64 = 64;
/// Release only under pressure: an unconstrained host keeps every window.
fn release_candidate(entry: &Entry, serial: u64, pressure: bool) -> bool {
    pressure
        && entry.buffer.is_some()
        && !entry.pinned()
        && serial.saturating_sub(entry.last_use) >= RELEASE_AGE
}
impl Imports {
    fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index).and_then(Option::as_ref)
    }
    fn touch(&mut self, index: usize) {
        let serial = self.serial;
        if let Some(e) = self.entries.get_mut(index).and_then(Option::as_mut) {
            e.last_use = serial;
        }
    }
    fn insert(&mut self, entry: Entry) -> usize {
        let key = (
            std::sync::Arc::as_ptr(&entry.file) as usize,
            entry.start,
            entry.end,
        );
        let index = if let Some(index) = self.free.pop() {
            self.entries[index] = Some(entry);
            index
        } else {
            self.entries.push(Some(entry));
            self.entries.len() - 1
        };
        self.by_window.insert(key, index);
        index
    }
    fn next_window_id(&mut self) -> u64 {
        self.next_window += 1;
        self.next_window
    }
    /// Remove every release candidate. The caller retires all views first
    /// and destroys the returned windows after GPU completion.
    fn take_releasable(&mut self, pressure: bool) -> Vec<Entry> {
        let serial = self.serial;
        let mut released = Vec::new();
        for index in 0..self.entries.len() {
            if !self.entries[index]
                .as_ref()
                .is_some_and(|e| release_candidate(e, serial, pressure))
            {
                continue;
            }
            let entry = self.entries[index].take().unwrap();
            self.by_window.remove(&(
                std::sync::Arc::as_ptr(&entry.file) as usize,
                entry.start,
                entry.end,
            ));
            self.free.push(index);
            let bytes = entry.end - entry.start;
            self.stats.regions -= 1;
            self.stats.imported_bytes -= bytes;
            self.stats.released_windows += 1;
            self.stats.released_bytes += bytes;
            released.push(entry);
        }
        released
    }
    fn releasable(&self, pressure: bool) -> bool {
        self.entries
            .iter()
            .flatten()
            .any(|e| release_candidate(e, self.serial, pressure))
    }
    fn make_view_table<T>(
        &mut self,
        bytes: usize,
        len: usize,
        make: impl FnOnce() -> Result<T, String>,
    ) -> Option<T> {
        if !view_fits(
            self.views.len(),
            self.stats.active_translation_bytes as usize,
            bytes,
        ) {
            self.fallback("fragmented_view_budget", len, "retire at completed submit");
            return None;
        }
        match make() {
            Ok(table) => Some(table),
            Err(e) => {
                self.fallback("fragmented_view_allocation", len, &e);
                None
            }
        }
    }
    fn retire_views(&mut self, mut destroy: impl FnMut(CachedBuffer)) {
        self.read_views.clear();
        self.view_keys.clear();
        for view in self.views.drain(..) {
            destroy(view.table);
            self.stats.retired_views += 1;
        }
        self.stats.active_views = 0;
        self.stats.active_translation_bytes = 0;
        self.view_epoch = self
            .view_epoch
            .checked_add(1)
            .expect("import view epoch overflow");
    }

    fn fallback(&mut self, reason: &'static str, bytes: usize, detail: &str) {
        self.stats.fallback_requests += 1;
        let count = self.fallbacks.entry(reason).or_default();
        count.requests += 1;
        count.bytes += bytes as u64;
        if count.requests == 1 {
            crate::profile_eprintln!("opgpu: phase=host_import_fallback reason={reason} request_bytes={bytes} detail={detail:?}");
        }
    }
    pub fn destroy(&mut self, device: &ash::Device) {
        self.retire_views(|table| unsafe { table.destroy(device) });
        self.by_window.clear();
        self.free.clear();
        for e in self.entries.drain(..).flatten() {
            unsafe { e.destroy(device) };
        }
    }
}
impl Entry {
    /// # Safety
    /// No pending GPU work may use the window. The buffer and its memory are
    /// destroyed before the CPU alias is unmapped.
    unsafe fn destroy(self, device: &ash::Device) {
        if let Some(b) = self.buffer {
            unsafe { b.destroy(device) };
        }
        drop(self.mapping);
    }
}
// The mmap is retained, never exposed as a Rust reference, and unmapped only
// after completed submissions and buffer/memory destruction. Guest access is
// through separate shared mappings under the admitted, probed platform
// contract; Vulkan supplies execution dependencies, not portable alias coherence.
unsafe impl Send for Mapping {}
impl Vk {
    /// Reuse only address assembly. The runtime must freshly resolve and check
    /// every physical span before this lookup; guest contents are never cached.
    pub fn cached_read_import(
        &self,
        segments: &[(u32, u64, usize)],
        first_offset: usize,
        regions: &[(u32, u64, SharedRegion)],
    ) -> Option<ImportedRange> {
        let key = ReadViewKey::new(segments, first_offset, regions);
        let mut imports = self.imports.lock().unwrap();
        if let Some(range) = imports.read_views.get(&key).map(|v| v.range) {
            imports.stats.read_view_hits += 1;
            imports.stats.selected_bytes += range.len as u64;
            if range.fragmented {
                for i in 0..imports.views[range.index].windows.len() {
                    let window = imports.views[range.index].windows[i];
                    imports.touch(window);
                }
            } else {
                imports.touch(range.index);
            }
            Some(range)
        } else {
            imports.stats.read_view_misses += 1;
            None
        }
    }
    pub fn cache_read_import(
        &self,
        segments: &[(u32, u64, usize)],
        first_offset: usize,
        regions: Vec<(u32, u64, SharedRegion)>,
        range: ImportedRange,
    ) -> Result<(), String> {
        self.validate_import(&range)?;
        let key = ReadViewKey::new(segments, first_offset, &regions);
        let view = ReadView {
            range,
            _owners: regions.into_iter().map(|(_, _, r)| r.file).collect(),
        };
        let mut imports = self.imports.lock().unwrap();
        if imports.read_views.len() >= 128 {
            imports.read_views.clear();
        }
        imports.read_views.insert(key, view);
        Ok(())
    }
    /// Retire at a completed submit boundary, after invalidating caller caches.
    /// Cached fragmented ranges become invalid, including texture descriptors.
    /// Returned handles carry an epoch so stale public handles fail validation.
    /// Raw addresses must never be cached independently of checked ranges.
    pub fn retire_import_views(&self) {
        let _queue = self.submission.lock().expect("queue poisoned");
        let mut batch = self.lane.batch.lock().expect("batch poisoned");
        assert!(
            batch.commands.is_empty(),
            "retirement with queued import users"
        );
        // All submissions are synchronous (uncertain completion fail-stops).
        // Release the completed interval's recovery/texture owners as well.
        batch.completed = None;
        self.imports.lock().unwrap().retire_views(|table| unsafe {
            table.destroy(&self.device);
        });
    }
    /// Count one completed submit boundary for window ages.
    pub(super) fn age_import_windows(&self) {
        self.imports.lock().unwrap().serial += 1;
    }
    fn import_pressure(&self) -> bool {
        self.memory_scale_ppm
            .load(std::sync::atomic::Ordering::Relaxed)
            < crate::memory_budget::FULL_SCALE_PPM
    }
    /// Cheap check for the runtime's submit boundary: the live memory plan is
    /// constrained and some window is unpinned and unused for `RELEASE_AGE`
    /// submits. Only then is a release round (and its cache flush) worth it.
    pub fn import_release_pending(&self) -> bool {
        self.import_pressure() && self.imports.lock().unwrap().releasable(true)
    }
    /// Tests only: install a memory scale as a constrained (or relaxed) plan
    /// would, until the next plan refresh. Host tests cannot shrink the heap.
    #[doc(hidden)]
    pub fn override_memory_scale_for_tests(&self, scale_ppm: u64) {
        self.memory_scale_ppm
            .store(scale_ppm, std::sync::atomic::Ordering::Relaxed);
    }
    /// Pin the window of a direct range. A pinned window is never released.
    pub fn pin_import(&self, range: &ImportedRange) -> Option<ImportPin> {
        if range.owner != self.import_owner() || range.fragmented {
            return None;
        }
        let imports = self.imports.lock().unwrap();
        imports
            .entry(range.index)
            .filter(|e| e.id == range.window)
            .and_then(|e| e.pin.clone())
    }
    /// Release unpinned windows unused for `RELEASE_AGE` submits, under
    /// memory pressure only, at a completed submit boundary.
    ///
    /// The caller is the draw engine at the end of a submit, after
    /// `end_submit` observed every interval, with no resident target, held
    /// depth or pending draw and after dropping its imported texture cache
    /// entries (the same point as `retire_import_views`). Shader mirrors pin
    /// what they reference. Nothing here waits: work that is not observed
    /// makes the round a no-op.
    pub fn release_idle_import_windows(&self) -> ImportRelease {
        if !self.import_pressure() {
            return ImportRelease::default();
        }
        // Lock order: submission -> textures (released) -> batch -> imports.
        let _queue = self.submission.lock().expect("queue poisoned");
        // An image whose GPU conversion was recorded but never observed would
        // replay its stored dispatch, with a window address, on its next use.
        if self
            .textures
            .lock()
            .expect("texture cache poisoned")
            .pending_gpu_conversions()
        {
            return ImportRelease::default();
        }
        let batch = self.lane.batch.lock().expect("batch poisoned");
        if !batch.quiescent() {
            return ImportRelease::default();
        }
        let (released, live) = {
            let mut imports = self.imports.lock().unwrap();
            let released = imports.take_releasable(true);
            if !released.is_empty() {
                // Views and cached read views may name released windows.
                imports.retire_views(|table| unsafe { table.destroy(&self.device) });
            }
            (released, imports.stats)
        };
        drop(batch);
        let result = ImportRelease {
            windows: released.len() as u64,
            bytes: released.iter().map(|e| e.end - e.start).sum(),
        };
        // SAFETY: the lane is quiescent (every interval observed, nothing
        // recorded), no pin exists and the caller holds no range into these
        // windows; the queue lock keeps new work out until they are gone.
        for entry in released {
            unsafe { entry.destroy(&self.device) };
        }
        if result.windows != 0 {
            crate::profile_eprintln!("opgpu: phase=host_import_release windows={} bytes={} live_windows={} live_bytes={} released_windows_total={} released_bytes_total={}",
                result.windows, result.bytes, live.regions, live.imported_bytes, live.released_windows, live.released_bytes);
        }
        result
    }
    pub fn host_import_stats(&self) -> HostImportStats {
        self.imports.lock().unwrap().stats
    }
    pub fn record_host_import_fallback(&self, reason: &'static str, bytes: usize) {
        self.imports.lock().unwrap().fallback(reason, bytes, "");
    }
    pub fn host_import_fallbacks(
        &self,
    ) -> std::collections::BTreeMap<&'static str, HostImportFallbackStats> {
        self.imports.lock().unwrap().fallbacks.clone()
    }
    pub fn supports_host_import(&self) -> bool {
        #[cfg(target_os = "linux")]
        let dma = self.dma_import.is_some();
        #[cfg(not(target_os = "linux"))]
        let dma = false;
        (self.external_host.is_some() || dma) && self.import_alignment != 0
    }
    /// Inspect admission arithmetic and retained windows without probing the
    /// driver, creating imports, or updating cache entries or counters.
    pub fn shared_import_status(&self, source: &SharedRegion) -> SharedImportStatus {
        if !self.supports_host_import() {
            return SharedImportStatus::Copy;
        }
        let Ok((start, stop)) = import_window(
            source,
            self.import_alignment.max(16384),
            self.import_window_bytes(),
        ) else {
            return SharedImportStatus::Copy;
        };
        let imports = self.imports.lock().unwrap();
        let key = (std::sync::Arc::as_ptr(&source.file) as usize, start, stop);
        let entry = imports
            .by_window
            .get(&key)
            .and_then(|&index| imports.entry(index));
        match entry {
            None => SharedImportStatus::EligibleUnknown,
            Some(e) => e
                .buffer
                .as_ref()
                .filter(|_| e.failure.is_none())
                .and_then(|b| b.address.checked_add(source.offset - start))
                .map_or(SharedImportStatus::Copy, |address| {
                    SharedImportStatus::Imported { address }
                }),
        }
    }
    /// Import a bounded aligned window once. Failed windows are retained as
    /// negative cache entries; unsupported/unalignable ranges use the mirror.
    pub fn import_shared(&self, source: &SharedRegion) -> Option<ImportedRange> {
        let (start, stop) = match import_window(
            source,
            self.import_alignment.max(16384),
            self.import_window_bytes(),
        ) {
            Ok(window) => window,
            Err(reason) => {
                self.record_host_import_fallback(reason, source.len);
                return None;
            }
        };
        let mut imports = self.imports.lock().unwrap();
        let key = (std::sync::Arc::as_ptr(&source.file) as usize, start, stop);
        let index = match imports.by_window.get(&key) {
            Some(&index) => index,
            None => {
                let made = self.create_shared_import(&source.file, start, (stop - start) as usize);
                let id = imports.next_window_id();
                let (buffer, mapping, failure, pin) = match made {
                    Ok((b, m)) => {
                        imports.stats.regions += 1;
                        imports.stats.imported_bytes += stop - start;
                        crate::profile_eprintln!("opgpu: phase=host_import_window result=imported window_offset={start} window_bytes={} request_offset={} request_bytes={} device_address_low_bits={} live_windows={} live_bytes={}",stop-start,source.offset,source.len,b.address&16383,imports.stats.regions,imports.stats.imported_bytes);
                        let pin = ImportPin(std::sync::Arc::new(PinInner {
                            window: id,
                            address: b.address,
                            len: stop - start,
                        }));
                        (Some(b), m, None, Some(pin))
                    }
                    Err(reason) => {
                        imports.stats.fallback_regions += 1;
                        let category = match reason.as_str() {
                            "host import unavailable" => "external_host_unavailable",
                            "no coherent imported memory type" => "no_coherent_memory_type",
                            "no cached coherent imported memory type"
                            | "no cached coherent dma-buf memory type" => {
                                "no_cached_coherent_memory_type"
                            }
                            r if r.starts_with("udmabuf incompatible memfd seals") => {
                                "udmabuf_memfd_seals"
                            }
                            r if r.starts_with("UDMABUF_CREATE") => "udmabuf_create_failed",
                            "host import shared mmap" | "host import reservation" => {
                                "host_mapping_failed"
                            }
                            "host import exceeds shared file" => "shared_file_extent",
                            "host import allocation alignment" => "allocation_alignment",
                            _ => "driver_import_failed",
                        };
                        // Count each selection below, including negative cache hits.
                        if !imports.fallbacks.contains_key(category) {
                            crate::profile_eprintln!("opgpu: phase=host_import_window result=fallback reason={category} window_offset={start} window_bytes={} detail={reason:?}",stop-start);
                        }
                        (None, None, Some(category), None)
                    }
                };
                let last_use = imports.serial;
                imports.insert(Entry {
                    id,
                    file: source.file.clone(),
                    start,
                    end: stop,
                    buffer,
                    mapping,
                    failure,
                    pin,
                    last_use,
                })
            }
        };
        imports.touch(index);
        let entry = imports.entry(index).expect("indexed import window");
        if let Some(reason) = entry.failure {
            imports.fallback(reason, source.len, "cached_window_failure");
            return None;
        }
        let window = entry.id;
        let b = entry
            .buffer
            .as_ref()
            .expect("successful import owns a buffer");
        let address = match b.address.checked_add(source.offset - start) {
            Some(address) => address,
            None => {
                imports.fallback("device_address_overflow", source.len, "");
                return None;
            }
        };
        imports.stats.selected_bytes += source.len as u64;
        Some(ImportedRange {
            owner: self.import_owner(),
            index,
            window,
            offset: source.offset - start,
            len: source.len,
            address,
            fragmented: false,
            epoch: 0,
        })
    }
    /// Join checked MAP fragments with an immutable 4 KiB address table. The
    /// table contains an initial byte offset followed by physical frame BDAs.
    /// Only metadata is uploaded; guest bytes stay in their shared mappings.
    pub fn join_imports(
        &self,
        parts: &[ImportedRange],
        first_offset: usize,
    ) -> Result<Option<ImportedRange>, String> {
        if first_offset >= 4096 || parts.is_empty() {
            return Err("import view offset/parts".into());
        }
        for part in parts {
            self.imported_buffer(part)?;
        }
        let first = parts[0];
        let mut contiguous = first;
        let mut whole = true;
        for part in &parts[1..] {
            if part.index != first.index
                || part.window != first.window
                || part.owner != first.owner
                || part.offset != first.offset + contiguous.len as u64
                || part.address != first.address + contiguous.len as u64
            {
                whole = false;
                break;
            }
            contiguous.len += part.len;
        }
        if whole {
            return Ok(Some(contiguous));
        }
        let Some(frames) = import_frames(parts, first_offset) else {
            self.record_host_import_fallback(
                "subpage_physical_fragments",
                parts.iter().map(|p| p.len).sum(),
            );
            return Ok(None);
        };
        let len = parts.iter().map(|p| p.len).sum();
        let key = (first_offset, parts.to_vec());
        let mut imports = self.imports.lock().map_err(|_| "imports poisoned")?;
        let index = if let Some(&index) = imports.view_keys.get(&key) {
            index
        } else {
            let bytes: Vec<_> = std::iter::once(first_offset as u64)
                .chain(frames)
                .flat_map(u64::to_le_bytes)
                .collect();
            let Some(mut table) = imports.make_view_table(bytes.len(), len, || {
                let mut table = Buffer::new(
                    self,
                    bytes.len(),
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                        | vk::BufferUsageFlags::TRANSFER_SRC,
                )?;
                table.write(0, &bytes)?;
                Ok(table)
            }) else {
                return Ok(None);
            };
            let cached = CachedBuffer {
                buffer: std::mem::replace(&mut table.buffer, vk::Buffer::null()),
                memory: std::mem::replace(&mut table.memory, vk::DeviceMemory::null()),
                mapped: std::mem::take(&mut table.mapped),
                size: table.size,
                address: table.address,
                generation: 0,
                allocation: table.allocation.take(),
            };
            let index = imports.views.len();
            let mut windows: Vec<usize> = parts.iter().map(|p| p.index).collect();
            windows.sort_unstable();
            windows.dedup();
            imports.views.push(View {
                len,
                table: cached,
                parts: parts.to_vec(),
                first_offset,
                windows,
            });
            imports.view_keys.insert(key, index);
            imports.stats.fragmented_views += 1;
            imports.stats.translation_bytes += bytes.len() as u64;
            imports.stats.active_translation_bytes += bytes.len() as u64;
            imports.stats.active_views += 1;
            index
        };
        Ok(Some(ImportedRange {
            owner: self.import_owner(),
            index,
            window: 0,
            offset: first_offset as u64,
            len,
            address: imports.views[index].table.address | 1,
            fragmented: true,
            epoch: imports.view_epoch,
        }))
    }
    pub(super) fn validate_import(&self, range: &ImportedRange) -> Result<(), String> {
        if range.owner != self.import_owner() {
            return Err("foreign host import".into());
        }
        if range.fragmented {
            let imports = self.imports.lock().map_err(|_| "imports poisoned")?;
            let view = imports
                .views
                .get(range.index)
                .ok_or("missing import view")?;
            if range.epoch != imports.view_epoch
                || range.address != view.table.address | 1
                || range.offset != view.first_offset as u64
                || range.len != view.len
            {
                return Err("import view extent".into());
            }
            Ok(())
        } else {
            self.imported_buffer(range).map(|_| ())
        }
    }
    pub(super) fn import_copies(
        &self,
        range: &ImportedRange,
    ) -> Result<Vec<(vk::Buffer, vk::BufferCopy)>, String> {
        self.validate_import(range)?;
        let parts = if range.fragmented {
            self.imports.lock().map_err(|_| "imports poisoned")?.views[range.index]
                .parts
                .clone()
        } else {
            vec![*range]
        };
        let mut destination = 0;
        let mut copies: Vec<(vk::Buffer, vk::BufferCopy)> = Vec::new();
        for part in parts {
            let (buffer, offset) = self.imported_buffer(&part)?;
            // Merge adjacent physical pieces to avoid a command per 4 KiB.
            if let Some((_, region)) = copies.last_mut().filter(|(b, r)| {
                *b == buffer
                    && r.src_offset + r.size == offset
                    && r.dst_offset + r.size == destination
            }) {
                region.size += part.len as u64;
            } else {
                copies.push((
                    buffer,
                    vk::BufferCopy {
                        src_offset: offset,
                        dst_offset: destination,
                        size: part.len as u64,
                    },
                ));
            }
            destination += part.len as u64;
        }
        Ok(copies)
    }
    fn import_owner(&self) -> u64 {
        self.identity
    }
    pub(super) fn imported_buffer(
        &self,
        range: &ImportedRange,
    ) -> Result<(vk::Buffer, u64), String> {
        if range.owner != self.import_owner() || range.fragmented {
            return Err("foreign host import".into());
        }
        let mut cache = self.imports.lock().map_err(|_| "imports poisoned")?;
        // A released window's slot may hold another window: match the id.
        let b = cache
            .entry(range.index)
            .filter(|e| e.id == range.window)
            .and_then(|e| e.buffer.as_ref())
            .ok_or("missing host import")?;
        if range
            .offset
            .checked_add(range.len as u64)
            .is_none_or(|end| end > b.size as u64)
        {
            return Err("host import range".into());
        }
        let buffer = b.buffer;
        cache.touch(range.index);
        Ok((buffer, range.offset))
    }
    fn import_window_bytes(&self) -> u64 {
        match self.import_contract {
            Some(SharedAliasContract::Radv) => RADV_WINDOW_BYTES,
            _ => WINDOW_BYTES,
        }
    }
    fn create_shared_import(
        &self,
        file: &std::os::fd::OwnedFd,
        offset: u64,
        len: usize,
    ) -> Result<(CachedBuffer, Option<Mapping>), String> {
        #[cfg(target_os = "linux")]
        if let Some(importer) = &self.dma_import {
            return self
                .create_dma_import(importer, file, offset, len)
                .map(|b| (b, None));
        }
        self.create_host_import(file, offset, len)
            .map(|(b, m)| (b, Some(m)))
    }

    fn create_host_import(
        &self,
        file: &std::os::fd::OwnedFd,
        offset: u64,
        len: usize,
    ) -> Result<(CachedBuffer, Mapping), String> {
        if self.external_host.is_none() {
            return Err("host import unavailable".into());
        }
        // mmap replacement/trimming also needs the OS page alignment, even
        // when a driver reports a smaller host-pointer alignment.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page_size <= 0 {
            return Err("host import page size".into());
        }
        let alignment = (self.import_alignment as usize).max(page_size as usize);
        if !alignment.is_power_of_two() || len % alignment != 0 || offset % alignment as u64 != 0 {
            return Err("host import allocation alignment".into());
        }
        if offset > i64::MAX as u64 || len == 0 || len.checked_add(alignment).is_none() {
            return Err("host import extent".into());
        }
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe { libc::fstat(file.as_raw_fd(), st.as_mut_ptr()) } != 0 {
            return Err("host import fstat".into());
        }
        let st = unsafe { st.assume_init() };
        if st.st_size < 0
            || offset
                .checked_add(len as u64)
                .is_none_or(|end| end > st.st_size as u64)
        {
            return Err("host import exceeds shared file".into());
        }
        // Reserve our own address interval, then replace only pages we own.
        // The vhost mapping's virtual address does not constrain this alias.
        let reserve_len = len + alignment;
        let reserved = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                reserve_len,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if reserved == libc::MAP_FAILED {
            return Err("host import reservation".into());
        }
        let aligned = (reserved as usize + alignment - 1) & !(alignment - 1);
        let prefix = aligned - reserved as usize;
        let suffix = reserve_len - prefix - len;
        unsafe {
            if prefix != 0 {
                libc::munmap(reserved, prefix);
            }
            if suffix != 0 {
                libc::munmap((aligned + len) as *mut _, suffix);
            }
        }
        let mapping = Mapping {
            ptr: aligned as *mut _,
            len,
        };
        let ptr = unsafe {
            libc::mmap(
                mapping.ptr,
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_FIXED,
                file.as_raw_fd(),
                offset as libc::off_t,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err("host import shared mmap".into());
        }
        let cached = self.create_pointer_import(ptr, len)?;
        Ok((cached, mapping))
    }

    // Private raw-pointer entry: caller retains the mapping until GPU completion
    // and after buffer/memory destruction. Production uses create_host_import.
    fn create_pointer_import(
        &self,
        ptr: *mut libc::c_void,
        len: usize,
    ) -> Result<CachedBuffer, String> {
        let ext = self
            .external_host
            .as_ref()
            .ok_or("host import unavailable")?;
        let handle = vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT;
        let mut properties = vk::MemoryHostPointerPropertiesEXT::default();
        unsafe {
            (ext.fp().get_memory_host_pointer_properties_ext)(
                self.device.handle(),
                handle,
                ptr,
                &mut properties,
            )
            .result()
        }
        .map_err(err("host pointer properties"))?;
        let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle);
        let buffer = unsafe {
            self.device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(len as u64)
                    .usage(IMPORT_USAGE)
                    .push_next(&mut external),
                None,
            )
        }
        .map_err(err("host buffer"))?;
        let mut imported = Buffer {
            vk: self,
            buffer,
            memory: vk::DeviceMemory::null(),
            mapped: 0,
            size: len,
            address: 0,
            generation: 0,
            recycle: false,
            context_slot: None,
            allocation: None,
        };
        let req = unsafe { self.device.get_buffer_memory_requirements(buffer) };
        if req.size > len as u64 {
            return Err("host import allocation alignment".into());
        }
        let contract = self.import_contract.ok_or("host import unavailable")?;
        let ty = imported_memory_type(
            &self.memory,
            req.memory_type_bits,
            properties.memory_type_bits,
            contract,
        )
        .ok_or(if contract == SharedAliasContract::Radv {
            "no cached coherent imported memory type"
        } else {
            "no coherent imported memory type"
        })?;
        crate::profile_eprintln!("opgpu: phase=host_import_memory memory_type={ty} flags={:?} buffer_type_bits={:#x} pointer_type_bits={:#x}", self.memory.memory_types[ty as usize].property_flags, req.memory_type_bits, properties.memory_type_bits);
        let mut host = vk::ImportMemoryHostPointerInfoEXT::default()
            .handle_type(handle)
            .host_pointer(ptr);
        let mut flags =
            vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        imported.memory = unsafe {
            self.device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(len as u64)
                    .memory_type_index(ty)
                    .push_next(&mut host)
                    .push_next(&mut flags),
                None,
            )
        }
        .map_err(err("import host memory"))?;
        unsafe { self.device.bind_buffer_memory(buffer, imported.memory, 0) }
            .map_err(err("bind host memory"))?;
        imported.address = unsafe {
            self.bda
                .get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer))
        };
        if imported.address == 0 {
            return Err("host import BDA unavailable".into());
        }
        let cached = CachedBuffer {
            buffer: imported.buffer,
            memory: imported.memory,
            mapped: 0,
            size: len,
            address: imported.address,
            generation: 0,
            allocation: None,
        };
        imported.buffer = vk::Buffer::null();
        imported.memory = vk::DeviceMemory::null();
        Ok(cached)
    }
}

// A range may span many MAPs/regions/windows, but every translated 4 KiB
// subpage must have one physical base. Sub-word physical fragmentation retains
// the CPU fallback instead of inventing contiguous storage.
fn import_frames(parts: &[ImportedRange], first_offset: usize) -> Option<Vec<u64>> {
    let mut frames = Vec::new();
    let mut logical = first_offset;
    for part in parts {
        if part.fragmented || part.len == 0 {
            return None;
        }
        let mut used = 0;
        while used < part.len {
            let within = logical & 4095;
            let frame = part
                .address
                .checked_add(used as u64)?
                .checked_sub(within as u64)?;
            if frame & 3 != 0 {
                return None;
            }
            let page = logical / 4096;
            if page == frames.len() {
                frames.push(frame);
            } else if frames.get(page) != Some(&frame) {
                return None;
            }
            let n = (4096 - within).min(part.len - used);
            logical = logical.checked_add(n)?;
            used += n;
        }
    }
    Some(frames)
}

/// Pure admission arithmetic, shared by the real importer and CPU regressions.
fn import_window(
    source: &SharedRegion,
    alignment: u64,
    window_bytes: u64,
) -> Result<(u64, u64), &'static str> {
    if !alignment.is_power_of_two() || window_bytes % alignment != 0 {
        return Err("invalid_import_alignment");
    }
    if source.len == 0 {
        return Err("empty_import_range");
    }
    let region_end = source
        .region_offset
        .checked_add(source.region_len)
        .ok_or("region_extent_overflow")?;
    let end = source
        .offset
        .checked_add(source.len as u64)
        .ok_or("import_range_overflow")?;
    if source.offset < source.region_offset || end > region_end {
        return Err("import_range_outside_region");
    }
    let begin = source
        .region_offset
        .checked_add(alignment - 1)
        .ok_or("region_alignment_overflow")?
        & !(alignment - 1);
    let limit = region_end & !(alignment - 1);
    if source.offset < begin || end > limit {
        return Err("unaligned_region_edge");
    }
    // A fixed grid from the aligned region start: every page belongs to
    // exactly one window, so two live buffers never alias the same page.
    let window = window_bytes.max(alignment);
    let start = begin + (source.offset - begin) / window * window;
    let stop = start
        .checked_add(window)
        .ok_or("window_extent_overflow")?
        .min(limit);
    if end > stop {
        return Err("crosses_import_window");
    }
    Ok((start, stop))
}

#[cfg(test)]
mod window_tests {
    use super::*;

    fn startup_probe_driver_failure_gpu(
        contract: SharedAliasContract,
    ) -> std::mem::ManuallyDrop<Vk> {
        unsafe extern "system" fn reject_pointer(
            _: vk::Device,
            _: vk::ExternalMemoryHandleTypeFlags,
            _: *const libc::c_void,
            _: *mut vk::MemoryHostPointerPropertiesEXT<'_>,
        ) -> vk::Result {
            vk::Result::ERROR_INVALID_EXTERNAL_HANDLE
        }
        unsafe extern "system" fn lookup(
            _: vk::Device,
            name: *const std::ffi::c_char,
        ) -> vk::PFN_vkVoidFunction {
            if unsafe { std::ffi::CStr::from_ptr(name) } == c"vkGetMemoryHostPointerPropertiesEXT" {
                Some(unsafe {
                    std::mem::transmute::<
                        vk::PFN_vkGetMemoryHostPointerPropertiesEXT,
                        unsafe extern "system" fn(),
                    >(reject_pointer)
                })
            } else {
                None
            }
        }
        let mut gpu = crate::lifetime_tests::gpu();
        // Typed ash callbacks only: no Vulkan loader or instance creation.
        let instance = unsafe {
            ash::Instance::load_with(
                |name| {
                    if name == c"vkGetDeviceProcAddr" {
                        lookup as *const () as *const _
                    } else {
                        std::ptr::null()
                    }
                },
                vk::Instance::null(),
            )
        };
        let device = std::sync::Arc::get_mut(&mut gpu.shared).unwrap();
        device.external_host = Some(ash::ext::external_memory_host::Device::new(
            &instance,
            &device.device,
        ));
        device.import_alignment = 4096;
        device.import_contract = Some(contract);
        gpu
    }

    #[test]
    fn startup_probe_driver_failure_is_required_for_moltenvk() {
        let mut gpu = startup_probe_driver_failure_gpu(SharedAliasContract::MoltenVk);
        assert!(gpu.supports_host_import());
        let error = gpu.initialize_host_import().unwrap_err();
        assert!(error.contains("required host import probe"), "{error}");
        assert!(error.contains("driver_import_failed"), "{error}");
    }

    #[test]
    fn startup_probe_driver_failure_disables_import_and_clears_probe_state() {
        let mut gpu = startup_probe_driver_failure_gpu(SharedAliasContract::Radv);
        assert!(gpu.supports_host_import());
        gpu.initialize_host_import().unwrap();
        assert!(!gpu.supports_host_import());
        assert!(gpu.external_host.is_none());
        assert!(gpu.import_contract.is_none());
        assert_eq!(gpu.import_alignment, 0);
        assert!(gpu.imports.lock().unwrap().entries.is_empty());
        assert!(gpu.host_import_fallbacks().is_empty());
        assert_eq!(gpu.host_import_stats().fallback_requests, 0);
        assert_eq!(gpu.phase_stats().command_buffers, 0);
        assert_eq!(gpu.host_import_probe().unwrap(), "supported=false");
    }

    #[test]
    fn shared_alias_contract_admits_only_supported_integrated_devices() {
        use vk::{DriverId as D, PhysicalDeviceType as T};
        let cases = [
            (
                true,
                D::MOLTENVK,
                0x106b,
                T::INTEGRATED_GPU,
                Some(SharedAliasContract::MoltenVk),
            ),
            (false, D::MOLTENVK, 0x106b, T::INTEGRATED_GPU, None),
            (true, D::MOLTENVK, 0x1002, T::INTEGRATED_GPU, None),
            (true, D::MOLTENVK, 0x106b, T::DISCRETE_GPU, None),
            (
                false,
                D::MESA_RADV,
                0x1002,
                T::INTEGRATED_GPU,
                Some(SharedAliasContract::Radv),
            ),
            (false, D::MESA_RADV, 0x1002, T::DISCRETE_GPU, None),
            (false, D::MESA_RADV, 0x106b, T::INTEGRATED_GPU, None),
            (false, D::AMD_PROPRIETARY, 0x1002, T::INTEGRATED_GPU, None),
            (false, D::MESA_LLVMPIPE, 0x10005, T::CPU, None),
            (true, D::default(), 0x106b, T::INTEGRATED_GPU, None),
        ];
        for (apple, driver, vendor, device, expected) in cases {
            assert_eq!(
                shared_alias_contract(apple, driver, vendor, device, true, None).ok(),
                expected,
                "apple={apple} driver={driver:?} vendor={vendor:#x} device={device:?}"
            );
        }
    }

    #[test]
    fn shared_alias_contract_requires_extension_and_honors_env_kill_switch() {
        for (apple, driver, vendor) in [
            (true, vk::DriverId::MOLTENVK, 0x106b),
            (false, vk::DriverId::MESA_RADV, 0x1002),
        ] {
            let device = vk::PhysicalDeviceType::INTEGRATED_GPU;
            assert_eq!(
                shared_alias_contract(apple, driver, vendor, device, false, None),
                Err("external_host_extension_missing")
            );
            // Supply the environment value explicitly: no process-global env
            // mutation that could race another host or GPU test.
            assert_eq!(
                shared_alias_contract(
                    apple,
                    driver,
                    vendor,
                    device,
                    true,
                    Some(std::ffi::OsStr::new("off"))
                ),
                Err("host_import_off")
            );
            assert!(shared_alias_contract(
                apple,
                driver,
                vendor,
                device,
                true,
                Some(std::ffi::OsStr::new("on"))
            )
            .is_ok());
        }
        assert!(shared_alias_contract(
            false,
            vk::DriverId::AMD_PROPRIETARY,
            0x1002,
            vk::PhysicalDeviceType::INTEGRATED_GPU,
            true,
            Some(std::ffi::OsStr::new("on"))
        )
        .is_err());
    }

    #[test]
    fn radv_import_requires_cached_coherent_memory_and_both_type_masks() {
        use vk::MemoryPropertyFlags as F;
        let mut memory = vk::PhysicalDeviceMemoryProperties {
            memory_type_count: 4,
            ..Default::default()
        };
        memory.memory_types[0].property_flags = F::HOST_VISIBLE | F::HOST_COHERENT; // WC GTT
        memory.memory_types[1].property_flags = F::HOST_VISIBLE | F::HOST_COHERENT | F::HOST_CACHED;
        memory.memory_types[2].property_flags = F::HOST_VISIBLE | F::HOST_CACHED; // not coherent
        memory.memory_types[3].property_flags = F::HOST_COHERENT | F::HOST_CACHED; // not host visible
        assert_eq!(
            imported_memory_type(&memory, 0xf, 0xf, SharedAliasContract::Radv),
            Some(1)
        );
        assert_eq!(
            imported_memory_type(&memory, 0xf, 1, SharedAliasContract::Radv),
            None
        );
        assert_eq!(
            imported_memory_type(&memory, 1, 0xf, SharedAliasContract::Radv),
            None
        );
        assert_eq!(
            imported_memory_type(&memory, 0xc, 0xc, SharedAliasContract::Radv),
            None
        );
        assert_eq!(
            imported_memory_type(&memory, 0, 0xf, SharedAliasContract::Radv),
            None
        );
        // The established shared-MTLBuffer contract retains its coherent fallback.
        assert_eq!(
            imported_memory_type(&memory, 0xf, 0xf, SharedAliasContract::MoltenVk),
            Some(1)
        );
        assert_eq!(
            imported_memory_type(&memory, 1, 1, SharedAliasContract::MoltenVk),
            Some(0)
        );
    }

    #[test]
    fn fragmented_view_pressure_and_allocation_failure_use_fallback() {
        let mut imports = Imports::default();
        let failed: Option<()> =
            imports.make_view_table(24, 8192, || Err("OUT_OF_DEVICE_MEMORY".into()));
        assert_eq!(failed, None);
        assert_eq!(imports.fallbacks["fragmented_view_allocation"].requests, 1);
        assert_eq!(imports.fallbacks["fragmented_view_allocation"].bytes, 8192);
        imports.stats.active_translation_bytes = MAX_VIEW_BYTES as u64;
        assert_eq!(
            imports.make_view_table(24, 8192, || -> Result<(), String> {
                panic!("budget must stop allocation")
            }),
            None
        );
        assert_eq!(imports.fallbacks["fragmented_view_budget"].requests, 1);
        assert!(!view_fits(MAX_VIEWS, 0, 24));
        imports.retire_views(|_| panic!("no allocated views"));
        assert_eq!(imports.make_view_table(24, 8192, || Ok(7)), Some(7));
    }

    #[test]
    fn read_view_key_tracks_translation_offsets_region_order_and_replaced_owners() {
        let file: std::sync::Arc<std::os::fd::OwnedFd> =
            std::sync::Arc::new(std::fs::File::open("/dev/null").unwrap().into());
        let region = SharedRegion {
            file,
            region_offset: 0,
            region_len: 65536,
            offset: 0,
            len: 1,
        };
        let segments = [(0, 4096, 4096), (0, 16384, 4096)];
        let regions = [(0, 0, region.clone())];
        let key = ReadViewKey::new(&segments, 0, &regions);
        assert!(key == ReadViewKey::new(&segments, 0, &regions));
        assert!(key != ReadViewKey::new(&segments, 4, &regions));
        assert!(key != ReadViewKey::new(&[(0, 8192, 4096), segments[1]], 0, &regions));
        let mut replaced = region.clone();
        replaced.file = std::sync::Arc::new(std::fs::File::open("/dev/null").unwrap().into());
        assert!(key != ReadViewKey::new(&segments, 0, &[(0, 0, replaced)]));
        let mut resized = region.clone();
        resized.region_len /= 2;
        assert!(key != ReadViewKey::new(&segments, 0, &[(0, 0, resized)]));
        let a = [(0, 0, region.clone()), (0, 8192, region.clone())];
        let b = [a[1].clone(), a[0].clone()];
        assert!(ReadViewKey::new(&segments, 0, &a) != ReadViewKey::new(&segments, 0, &b));
    }
    #[test]
    fn fragmented_frames_preserve_offsets_and_reject_subpage_discontinuities() {
        let range = |address, len| ImportedRange {
            owner: 1,
            index: 0,
            window: 0,
            offset: 0,
            len,
            address,
            fragmented: false,
            epoch: 0,
        };
        let parts = [
            range(0x100100, 3840),
            range(0x900000, 4096),
            range(0x300000, 16),
        ];
        let frames = import_frames(&parts, 256).unwrap();
        assert_eq!(frames, vec![0x100000, 0x900000, 0x300000]);
        let flat: Vec<_> = parts
            .iter()
            .flat_map(|p| (0..p.len).map(move |i| p.address + i as u64))
            .collect();
        for (i, want) in flat.into_iter().enumerate() {
            assert_eq!(frames[(256 + i) / 4096] + ((256 + i) % 4096) as u64, want);
        }
        assert!(import_frames(&[range(0x100000, 2048), range(0x900000, 2048)], 0).is_none());
        assert_eq!(
            import_frames(&[range(0x100000, 2048), range(0x100800, 2048)], 0),
            Some(vec![0x100000])
        );
        assert!(import_frames(&[range(0x100001, 4096)], 0).is_none());
    }
    #[test]
    fn shared_windows_admit_aligned_fixture_regions_and_name_rejected_ranges() {
        let path = std::env::temp_dir().join(format!("opgpu-import-window-{}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(512 * 1024 * 1024).unwrap();
        let mut r = SharedRegion {
            file: std::sync::Arc::new(file.into()),
            region_offset: 0,
            region_len: 32768,
            offset: 0,
            len: 16384,
        };
        assert_eq!(import_window(&r, 16384, WINDOW_BYTES), Ok((0, 32768)));
        r.offset = 16384;
        assert_eq!(import_window(&r, 16384, WINDOW_BYTES), Ok((0, 32768)));
        r.len = 8192;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Ok((0, 32768)),
            "D16 plane fits a larger aligned shared region"
        );
        r.region_offset = 4096;
        r.region_len = 32768;
        assert_eq!(import_window(&r, 16384, WINDOW_BYTES), Ok((16384, 32768)));
        r.offset = 4096;
        r.len = 4096;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Err("unaligned_region_edge")
        );
        r.offset = 32768;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Err("unaligned_region_edge")
        );
        r.region_offset = 0;
        r.region_len = 512 * 1024 * 1024;
        r.offset = 256 * 1024 * 1024 - 4096;
        r.len = 8192;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Err("crosses_import_window")
        );
        r.offset = 256 * 1024 * 1024;
        r.len = 16384;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Ok((256 * 1024 * 1024, 512 * 1024 * 1024))
        );
        r.len = 0;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Err("empty_import_range")
        );
        r.len = 16384;
        assert_eq!(
            import_window(&r, 12288, WINDOW_BYTES),
            Err("invalid_import_alignment")
        );
        r.offset = r.region_len;
        assert_eq!(
            import_window(&r, 16384, WINDOW_BYTES),
            Err("import_range_outside_region")
        );
    }
}

#[cfg(test)]
mod immutable_view_tests {
    use super::*;
    #[test]
    fn cached_view_extent_preserves_every_public_handle_check() {
        let gpu = crate::lifetime_tests::gpu();
        let epoch = gpu.imports.lock().unwrap().view_epoch;
        gpu.imports.lock().unwrap().views.push(View {
            len: 8192,
            table: CachedBuffer {
                address: 4096,
                ..Default::default()
            },
            parts: vec![
                ImportedRange {
                    owner: gpu.identity,
                    index: 0,
                    window: 0,
                    offset: 0,
                    len: 4096,
                    address: 4096,
                    fragmented: false,
                    epoch: 0,
                },
                ImportedRange {
                    owner: gpu.identity,
                    index: 1,
                    window: 0,
                    offset: 0,
                    len: 4096,
                    address: 8192,
                    fragmented: false,
                    epoch: 0,
                },
            ],
            first_offset: 0,
            windows: vec![0, 1],
        });
        let range = ImportedRange {
            owner: gpu.identity,
            index: 0,
            window: 0,
            offset: 0,
            len: 8192,
            address: 4097,
            fragmented: true,
            epoch,
        };
        assert!(gpu.validate_import(&range).is_ok());
        for invalid in [
            ImportedRange {
                owner: range.owner + 1,
                ..range
            },
            ImportedRange { index: 1, ..range },
            ImportedRange { offset: 4, ..range },
            ImportedRange { len: 4096, ..range },
            ImportedRange {
                address: 8193,
                ..range
            },
            ImportedRange {
                epoch: epoch.wrapping_add(1),
                ..range
            },
        ] {
            assert!(gpu.validate_import(&invalid).is_err());
        }
        gpu.imports.lock().unwrap().views.clear();
        assert!(gpu.validate_import(&range).is_err());
    }
}

#[cfg(test)]
pub(super) fn recording_test_range(len: usize) -> ImportedRange {
    // Metadata only. Budget tests never submit or dereference this capability.
    ImportedRange {
        owner: 0,
        index: 0,
        window: 0,
        offset: 0,
        len,
        address: 0,
        fragmented: false,
        epoch: 0,
    }
}

#[cfg(test)]
pub(super) fn admission_test_range(gpu: &Vk, len: usize) -> ImportedRange {
    // Valid metadata for the host-driver admission test. No import is executed.
    let mut imports = gpu.imports.lock().unwrap();
    let window = imports.next_window_id();
    let index = imports.insert(Entry {
        id: window,
        file: std::sync::Arc::new(std::fs::File::open("/dev/null").unwrap().into()),
        start: 0,
        end: len as u64,
        buffer: Some(CachedBuffer {
            size: len,
            ..Default::default()
        }),
        mapping: None,
        failure: None,
        pin: None,
        last_use: 0,
    });
    ImportedRange {
        owner: gpu.identity,
        index,
        window,
        ..recording_test_range(len)
    }
}

#[cfg(test)]
mod window_release_tests {
    use super::*;
    use crate::lifetime_tests::{self, Event};
    use ash::vk::Handle;

    const LEN: u64 = RADV_WINDOW_BYTES;

    fn shared_file() -> std::sync::Arc<std::os::fd::OwnedFd> {
        std::sync::Arc::new(std::fs::File::open("/dev/null").unwrap().into())
    }

    // Metadata-only window as import_shared leaves it: live gauges, own pin.
    fn fake_window(
        imports: &mut Imports,
        file: &std::sync::Arc<std::os::fd::OwnedFd>,
        owner: u64,
        n: u64,
    ) -> ImportedRange {
        let id = imports.next_window_id();
        let address = 0x10_0000_0000 + n * 0x1_0000_0000;
        let last_use = imports.serial;
        let index = imports.insert(Entry {
            id,
            file: file.clone(),
            start: n * LEN,
            end: (n + 1) * LEN,
            buffer: Some(CachedBuffer {
                buffer: vk::Buffer::from_raw(0x5000 + n),
                memory: vk::DeviceMemory::from_raw(0x6000 + n),
                size: LEN as usize,
                address,
                ..Default::default()
            }),
            mapping: None,
            failure: None,
            pin: Some(ImportPin(std::sync::Arc::new(PinInner {
                window: id,
                address,
                len: LEN,
            }))),
            last_use,
        });
        imports.stats.regions += 1;
        imports.stats.imported_bytes += LEN;
        ImportedRange {
            owner,
            index,
            window: id,
            offset: 4096,
            len: 4096,
            address: address + 4096,
            fragmented: false,
            epoch: 0,
        }
    }

    #[test]
    fn release_policy_needs_pressure_age_no_pin_and_a_buffer() {
        let file = shared_file();
        let mut imports = Imports::default();
        let aged = fake_window(&mut imports, &file, 1, 0);
        let pinned = fake_window(&mut imports, &file, 1, 1);
        let pin = imports.entry(pinned.index).unwrap().pin.clone().unwrap();
        imports.serial = RELEASE_AGE;
        let recent = fake_window(&mut imports, &file, 1, 2);
        // A failed (negative-cache) window owns no memory and is never released.
        let id = imports.next_window_id();
        let failed = imports.insert(Entry {
            id,
            file: file.clone(),
            start: 3 * LEN,
            end: 4 * LEN,
            buffer: None,
            mapping: None,
            failure: Some("driver_import_failed"),
            pin: None,
            last_use: 0,
        });
        assert!(!imports.releasable(false), "no pressure, no release");
        assert!(imports.take_releasable(false).is_empty());
        assert!(imports.releasable(true));
        let released = imports.take_releasable(true);
        assert_eq!(
            released.iter().map(|e| e.id).collect::<Vec<_>>(),
            [aged.window]
        );
        assert!(imports.entry(aged.index).is_none());
        assert!(imports.entry(pinned.index).is_some());
        assert!(imports.entry(recent.index).is_some());
        assert!(imports.entry(failed).is_some());
        assert_eq!(imports.stats.regions, 2);
        assert_eq!(imports.stats.imported_bytes, 2 * LEN);
        assert_eq!(
            (imports.stats.released_windows, imports.stats.released_bytes),
            (1, LEN)
        );
        // Unused for RELEASE_AGE more submits: the recent window ages out,
        // the pinned one waits for its last pin.
        imports.serial += RELEASE_AGE;
        assert_eq!(imports.take_releasable(true).len(), 1);
        assert!(!imports.releasable(true));
        drop(pin);
        assert_eq!(imports.take_releasable(true).len(), 1);
        assert_eq!(imports.stats.regions, 0);
        assert_eq!(imports.stats.imported_bytes, 0);
        assert_eq!(imports.stats.released_windows, 3);
        // Freed slots are reused with fresh ids.
        let reused = fake_window(&mut imports, &file, 1, 7);
        assert!([aged.index, pinned.index, recent.index].contains(&reused.index));
        assert!(reused.window > recent.window);
        assert!(imports.by_window.len() == 2 && imports.free.len() == 2);
    }

    #[test]
    fn touched_windows_do_not_age() {
        let file = shared_file();
        let mut imports = Imports::default();
        let used = fake_window(&mut imports, &file, 1, 0);
        let idle = fake_window(&mut imports, &file, 1, 1);
        for _ in 0..2 * RELEASE_AGE {
            imports.serial += 1;
            imports.touch(used.index);
        }
        let released = imports.take_releasable(true);
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].id, idle.window);
        assert!(imports.entry(used.index).is_some());
    }

    #[test]
    fn released_window_is_destroyed_once_at_a_quiescent_boundary_and_stale_ranges_fail() {
        let gpu = lifetime_tests::gpu();
        let file = shared_file();
        let (aged, pinned_range) = {
            let mut imports = gpu.imports.lock().unwrap();
            let owner = gpu.identity;
            (
                fake_window(&mut imports, &file, owner, 0),
                fake_window(&mut imports, &file, owner, 1),
            )
        };
        let pin = gpu.pin_import(&pinned_range).expect("direct range pins");
        assert!(pin.contains(pinned_range.address()));
        assert!(!pin.contains(aged.address()));
        // Validation stamps the window like a lookup does.
        gpu.imported_buffer(&aged).unwrap();
        for _ in 0..RELEASE_AGE {
            gpu.age_import_windows();
        }
        // Unconstrained plan: nothing is released, nothing destroyed.
        assert!(!gpu.import_release_pending());
        assert_eq!(gpu.release_idle_import_windows(), ImportRelease::default());
        gpu.memory_scale_ppm.store(
            crate::memory_budget::MIN_SCALE_PPM,
            std::sync::atomic::Ordering::Relaxed,
        );
        assert!(gpu.import_release_pending());
        // Recorded work keeps every window.
        gpu.lane
            .batch
            .lock()
            .unwrap()
            .commands
            .push(Command::Clear {
                buffer: vk::Buffer::null(),
                offset: 0,
                len: 0,
            });
        assert_eq!(gpu.release_idle_import_windows(), ImportRelease::default());
        gpu.lane.batch.lock().unwrap().commands.clear();
        let before = lifetime_tests::events().len();
        assert_eq!(
            gpu.release_idle_import_windows(),
            ImportRelease {
                windows: 1,
                bytes: LEN
            }
        );
        let events = lifetime_tests::events()[before..].to_vec();
        assert!(events.contains(&Event::Destroy(0x5000)));
        assert!(events.contains(&Event::Free(0x6000)));
        assert!(
            !events.contains(&Event::Destroy(0x5001)),
            "pinned window kept"
        );
        assert!(
            gpu.imported_buffer(&aged).is_err(),
            "stale range after release"
        );
        assert!(gpu.pin_import(&aged).is_none());
        gpu.imported_buffer(&pinned_range).unwrap();
        // A new window reusing the slot never satisfies the stale range.
        let reused = {
            let mut imports = gpu.imports.lock().unwrap();
            fake_window(&mut imports, &file, gpu.identity, 2)
        };
        assert_eq!(reused.index, aged.index);
        assert!(gpu.imported_buffer(&aged).is_err());
        gpu.imported_buffer(&reused).unwrap();
        let stats = gpu.host_import_stats();
        assert_eq!((stats.regions, stats.imported_bytes), (2, 2 * LEN));
        assert_eq!((stats.released_windows, stats.released_bytes), (1, LEN));
        drop(pin);
        gpu.memory_scale_ppm.store(
            crate::memory_budget::FULL_SCALE_PPM,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    #[test]
    fn release_retires_views_that_may_name_released_windows() {
        let gpu = lifetime_tests::gpu();
        let file = shared_file();
        let epoch = {
            let mut imports = gpu.imports.lock().unwrap();
            let part = fake_window(&mut imports, &file, gpu.identity, 0);
            imports.views.push(View {
                len: 4096,
                table: CachedBuffer {
                    buffer: vk::Buffer::from_raw(0x7000),
                    memory: vk::DeviceMemory::from_raw(0x7001),
                    address: 0x9000,
                    ..Default::default()
                },
                parts: vec![part],
                first_offset: 0,
                windows: vec![part.index],
            });
            imports.stats.active_views = 1;
            imports.serial = RELEASE_AGE;
            imports.view_epoch
        };
        let view = ImportedRange {
            owner: gpu.identity,
            index: 0,
            window: 0,
            offset: 0,
            len: 4096,
            address: 0x9001,
            fragmented: true,
            epoch,
        };
        gpu.validate_import(&view).unwrap();
        gpu.memory_scale_ppm.store(
            crate::memory_budget::MIN_SCALE_PPM,
            std::sync::atomic::Ordering::Relaxed,
        );
        assert_eq!(gpu.release_idle_import_windows().windows, 1);
        assert!(gpu.validate_import(&view).is_err());
        assert!(lifetime_tests::events().contains(&Event::Destroy(0x7000)));
        assert_eq!(gpu.host_import_stats().active_views, 0);
        gpu.memory_scale_ppm.store(
            crate::memory_budget::FULL_SCALE_PPM,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    #[test]
    fn radv_windows_are_smaller_and_the_grid_never_overlaps() {
        let file = shared_file();
        let r = |offset, len| SharedRegion {
            file: file.clone(),
            region_offset: 0,
            region_len: 1 << 33,
            offset,
            len,
        };
        let mib = 1024 * 1024;
        assert_eq!(
            import_window(&r(100 * mib, 4096), 16384, RADV_WINDOW_BYTES),
            Ok((64 * mib, 128 * mib))
        );
        assert_eq!(
            import_window(&r(100 * mib, 4096), 16384, WINDOW_BYTES),
            Ok((0, 256 * mib))
        );
        // Every 4 KiB page maps to exactly one window, and the small grid
        // refines the large one.
        for page in (0..(1u64 << 30)).step_by(37 * 4096) {
            let (a, b) = import_window(&r(page, 4096), 16384, RADV_WINDOW_BYTES).unwrap();
            assert!(a <= page && page + 4096 <= b && b - a == RADV_WINDOW_BYTES);
            let (c, d) = import_window(&r(page, 4096), 16384, WINDOW_BYTES).unwrap();
            assert!(c <= a && b <= d);
        }
        assert_eq!(
            import_window(&r(128 * mib - 4096, 8192), 16384, RADV_WINDOW_BYTES),
            Err("crosses_import_window")
        );
        assert_eq!(
            import_window(&r(0, 4096), 16384, 3 * 4096),
            Err("invalid_import_alignment")
        );
    }

    fn gpu_file(gpu: &Vk, len: usize) -> std::os::fd::OwnedFd {
        #[cfg(target_os = "linux")]
        if gpu.dma_import.is_some() {
            return crate::udmabuf::sealed_memfd(len).unwrap();
        }
        let _ = gpu;
        let path =
            std::env::temp_dir().join(format!("opgpu-import-release-{}-{len}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        file.set_len(len as u64).unwrap();
        file.into()
    }

    #[test]
    #[ignore = "requires admitted Vulkan host import; pinned windows survive, released windows re-import and round-trip"]
    fn import_release_round_trip_on_the_device() {
        let gpu = Vk::new().unwrap();
        if !gpu.supports_host_import() {
            crate::profile_eprintln!("SKIP unsupported host import platform");
            return;
        }
        let len = (64 * 1024usize).next_multiple_of(gpu.import_alignment as usize);
        // CPU write -> GPU read and GPU write -> CPU read, every byte.
        gpu.probe_shared_file(gpu_file(&gpu, len), len).unwrap();
        let first = {
            let imports = gpu.imports.lock().unwrap();
            assert_eq!(imports.stats.regions, 1);
            let index = *imports.by_window.values().next().unwrap();
            let e = imports.entry(index).unwrap();
            ImportedRange {
                owner: gpu.identity,
                index,
                window: e.id,
                offset: 0,
                len,
                address: e.buffer.as_ref().unwrap().address,
                fragmented: false,
                epoch: 0,
            }
        };
        let pin = gpu.pin_import(&first).unwrap();
        // end_submit re-plans the live budget; force pressure after it.
        let pressure = || {
            gpu.memory_scale_ppm.store(
                crate::memory_budget::MIN_SCALE_PPM,
                std::sync::atomic::Ordering::Relaxed,
            )
        };
        for _ in 0..RELEASE_AGE {
            gpu.end_submit();
        }
        pressure();
        assert_eq!(gpu.release_idle_import_windows().windows, 0, "pinned");
        gpu.imported_buffer(&first).unwrap();
        for _ in 0..RELEASE_AGE {
            gpu.end_submit();
        }
        drop(pin);
        pressure();
        assert!(gpu.import_release_pending());
        let released = gpu.release_idle_import_windows();
        assert_eq!(released.windows, 1);
        assert_eq!(released.bytes, len as u64);
        assert!(gpu.imported_buffer(&first).is_err());
        let stats = gpu.host_import_stats();
        assert_eq!((stats.regions, stats.imported_bytes), (0, 0));
        // A new window takes the freed slot and works end to end.
        gpu.probe_shared_file(gpu_file(&gpu, len), len).unwrap();
        let stats = gpu.host_import_stats();
        assert_eq!((stats.regions, stats.released_windows), (1, 1));
        assert!(gpu.imported_buffer(&first).is_err());
        gpu.memory_scale_ppm.store(
            crate::memory_budget::FULL_SCALE_PPM,
            std::sync::atomic::Ordering::Relaxed,
        );
        crate::profile_eprintln!("import_release_round_trip device={:?} {stats:?}", gpu.name);
    }
}
