// SPDX-License-Identifier: BSD-2-Clause
//! Linux-only memfd -> udmabuf -> Vulkan import. No payload copies or CPU Vulkan map.
use crate::{host_import::*, *};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};

pub(super) struct Importer {
    pub file: std::fs::File,
    pub external: ash::khr::external_memory_fd::Device,
}

// include/uapi/linux/udmabuf.h: __u32, __u32, __u64, __u64;
// _IOW('u', 0x42, struct udmabuf_create), UDMABUF_FLAGS_CLOEXEC=1.
// libc::_IOW supplies the Linux architecture-specific ioctl encoding.
#[repr(C)]
struct Create {
    memfd: u32,
    flags: u32,
    offset: u64,
    size: u64,
}
const CREATE: libc::c_ulong = libc::_IOW::<Create>(b'u' as u32, 0x42) as libc::c_ulong;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const _: () = assert!(CREATE == 0x4018_7542);
const _: () = {
    assert!(std::mem::size_of::<Create>() == 24);
    assert!(std::mem::offset_of!(Create, memfd) == 0);
    assert!(std::mem::offset_of!(Create, flags) == 4);
    assert!(std::mem::offset_of!(Create, offset) == 8);
    assert!(std::mem::offset_of!(Create, size) == 16);
};

pub(super) fn page_size() -> Result<usize, String> {
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if size <= 0 || !(size as usize).is_power_of_two() {
        return Err("udmabuf invalid page size".into());
    }
    Ok(size as usize)
}

pub(super) fn open() -> Result<std::fs::File, String> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/udmabuf")
        .map_err(|e| format!("open /dev/udmabuf: {e}"))
}

fn seals_usable(seals: i32) -> bool {
    // Kernel requires SHRINK, rejects WRITE and FUTURE_WRITE. Also require GROW
    // to freeze extent as QEMU seal=on does (it adds SEAL_SEAL too).
    seals >= 0
        && seals & (libc::F_SEAL_SHRINK | libc::F_SEAL_GROW)
            == libc::F_SEAL_SHRINK | libc::F_SEAL_GROW
        && seals & (libc::F_SEAL_WRITE | libc::F_SEAL_FUTURE_WRITE) == 0
}

pub(super) fn sealed_memfd(len: usize) -> Result<OwnedFd, String> {
    let fd = unsafe {
        libc::memfd_create(
            c"opgpu-import-probe".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(format!("memfd_create: {}", std::io::Error::last_os_error()));
    }
    let file = unsafe { OwnedFd::from_raw_fd(fd) };
    if len > i64::MAX as usize || unsafe { libc::ftruncate(fd, len as libc::off_t) } != 0 {
        return Err(format!("memfd size: {}", std::io::Error::last_os_error()));
    }
    if unsafe {
        libc::fcntl(
            fd,
            libc::F_ADD_SEALS,
            libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL,
        )
    } != 0
    {
        return Err(format!("memfd seals: {}", std::io::Error::last_os_error()));
    }
    Ok(file)
}

impl Importer {
    fn export(&self, file: &OwnedFd, offset: u64, len: usize) -> Result<OwnedFd, String> {
        let seals = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
        if !seals_usable(seals) {
            return Err(format!("udmabuf incompatible memfd seals={seals:#x}; need GROW|SHRINK without WRITE|FUTURE_WRITE"));
        }
        let page = page_size()? as u64;
        if len == 0 || offset % page != 0 || len as u64 % page != 0 {
            return Err("udmabuf range alignment".into());
        }
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe { libc::fstat(file.as_raw_fd(), st.as_mut_ptr()) } != 0 {
            return Err(format!(
                "udmabuf fstat: {}",
                std::io::Error::last_os_error()
            ));
        }
        let st = unsafe { st.assume_init() };
        if st.st_size < 0
            || offset
                .checked_add(len as u64)
                .is_none_or(|end| end > st.st_size as u64)
        {
            return Err("udmabuf exceeds sealed memfd".into());
        }
        let request = Create {
            memfd: file.as_raw_fd() as u32,
            flags: 1,
            offset,
            size: len as u64,
        };
        let fd = unsafe { libc::ioctl(self.file.as_raw_fd(), CREATE as _, &request) };
        if fd < 0 {
            return Err(format!(
                "UDMABUF_CREATE offset={offset} bytes={len}: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

impl Vk {
    pub(super) fn create_dma_import(
        &self,
        importer: &Importer,
        file: &OwnedFd,
        offset: u64,
        len: usize,
    ) -> Result<CachedBuffer, String> {
        let fd = importer.export(file, offset, len)?;
        let handle = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
        let mut properties = vk::MemoryFdPropertiesKHR::default();
        unsafe {
            importer
                .external
                .get_memory_fd_properties(handle, fd.as_raw_fd(), &mut properties)
        }
        .map_err(err("dma-buf memory properties"))?;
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
        .map_err(err("dma-buf buffer"))?;
        let mut imported = Buffer {
            vk: self,
            buffer,
            memory: vk::DeviceMemory::null(),
            // DMA-BUF imports have no Vulkan CPU mapping to own or unmap.
            mapped: 0,
            size: len,
            address: 0,
            generation: 0,
            recycle: false,
            context_slot: None,
            allocation: None,
        };
        let mut dedicated_requirements = vk::MemoryDedicatedRequirements::default();
        let mut requirements =
            vk::MemoryRequirements2::default().push_next(&mut dedicated_requirements);
        unsafe {
            self.device.get_buffer_memory_requirements2(
                &vk::BufferMemoryRequirementsInfo2::default().buffer(buffer),
                &mut requirements,
            )
        };
        let req = requirements.memory_requirements;
        if req.size > len as u64 {
            return Err("dma-buf allocation exceeds exported range".into());
        }
        let ty = imported_memory_type(
            &self.memory,
            req.memory_type_bits,
            properties.memory_type_bits,
            SharedAliasContract::Radv,
        )
        .ok_or("no cached coherent dma-buf memory type")?;
        crate::profile_eprintln!("opgpu: phase=dma_buf_memory memory_type={ty} flags={:?} buffer_type_bits={:#x} fd_type_bits={:#x} offset={offset} bytes={len}", self.memory.memory_types[ty as usize].property_flags, req.memory_type_bits, properties.memory_type_bits);
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(handle)
            .fd(fd.as_raw_fd());
        let mut flags =
            vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        // Dedicated allocation is legal for dma-buf, and satisfies DEDICATED_ONLY
        // external-buffer properties and requiresDedicatedAllocation alike.
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
        imported.memory = unsafe {
            self.device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(len as u64)
                    .memory_type_index(ty)
                    .push_next(&mut import)
                    .push_next(&mut flags)
                    .push_next(&mut dedicated),
                None,
            )
        }
        .map_err(err("import dma-buf memory"))?;
        // Vulkan consumes the fd only on successful allocation. All earlier error
        // paths close it; later paths destroy VkDeviceMemory through Buffer RAII.
        let _consumed = fd.into_raw_fd();
        unsafe { self.device.bind_buffer_memory(buffer, imported.memory, 0) }
            .map_err(err("bind dma-buf memory"))?;
        imported.address = unsafe {
            self.bda
                .get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer))
        };
        if imported.address == 0 {
            return Err("dma-buf BDA unavailable".into());
        }
        let cached = CachedBuffer {
            buffer,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qemu_seals_allow_writes_but_freeze_extent() {
        let file = sealed_memfd(65536).unwrap();
        let fd = file.as_raw_fd();
        let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
        assert!(seals_usable(seals));
        for bad in [
            -1,
            0,
            libc::F_SEAL_SHRINK,
            seals | libc::F_SEAL_WRITE,
            seals | libc::F_SEAL_FUTURE_WRITE,
        ] {
            assert!(!seals_usable(bad));
        }
        assert_eq!(unsafe { libc::ftruncate(fd, 32768) }, -1);
        assert_eq!(unsafe { libc::ftruncate(fd, 131072) }, -1);
        assert_eq!(unsafe { libc::pwrite(fd, [17u8].as_ptr().cast(), 1, 0) }, 1);
    }
}
