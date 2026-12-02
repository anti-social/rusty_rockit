//! Memory buffers as blocks of private VB pools, mapped into the process
//! with `SYS_Mmap` (uncached, so the hardware sees the writes without a flush).

use std::ffi::c_void;
use std::{ptr, slice};

use goke_sys as ffi;

use super::pixel_format;
use crate::{Error, PixelFormat, mpi_log_err};

const VB_INVALID_POOLID: u32 = ffi::VB_INVALID_POOLID as u32;
const VB_INVALID_HANDLE: u32 = ffi::VB_INVALID_HANDLE as u32;

pub(crate) struct MemBufferPoolInner {
    id: u32,
}

impl Drop for MemBufferPoolInner {
    fn drop(&mut self) {
        log::debug!("Destroying memory buffer pool [id = {}]", self.id);
        unsafe {
            mpi_log_err!(
                ffi::GK_API_VB_DestroyPool(self.id),
                "Error destroying memory buffer pool"
            );
        }
    }
}

impl MemBufferPoolInner {
    /// A private VB pool of one block of `buf_size` bytes
    pub(crate) fn new(buf_size: u32) -> Result<Self, Error> {
        let mut pool_config = ffi::VB_POOL_CONFIG_S {
            u64BlkSize: buf_size as u64,
            u32BlkCnt: 1,
            enRemapMode: ffi::VB_REMAP_MODE_E_VB_REMAP_MODE_NONE,
            // Default MMZ zone
            acMmzName: [0; ffi::MAX_MMZ_NAME_LEN as usize],
        };
        let pool_id = unsafe { ffi::GK_API_VB_CreatePool(&mut pool_config as *mut _) };
        if pool_id == VB_INVALID_POOLID {
            return Err(Error::CreatePool);
        }
        Ok(Self { id: pool_id })
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn get_buffer(&self, size: u32) -> Result<MemBufferInner, Error> {
        let block = unsafe { ffi::GK_API_VB_GetBlock(self.id, size as u64, ptr::null()) };
        if block == VB_INVALID_HANDLE {
            return Err(Error::GetBuffer);
        }
        let phys_addr = unsafe { ffi::GK_API_VB_Handle2PhysAddr(block) };
        // From here on the block is released on drop
        let mut buffer = MemBufferInner {
            block,
            phys_addr,
            vir_addr: ptr::null_mut(),
            size: size as usize,
            pool_id: self.id,
        };
        buffer.vir_addr = unsafe { ffi::GK_API_SYS_Mmap(phys_addr, size) };
        if buffer.vir_addr.is_null() {
            return Err(Error::GetBuffer);
        }
        Ok(buffer)
    }
}

pub(crate) struct MemBufferInner {
    block: ffi::VB_BLK,
    phys_addr: u64,
    vir_addr: *mut c_void,
    size: usize,
    pool_id: u32,
}

impl Drop for MemBufferInner {
    fn drop(&mut self) {
        log::trace!("Releasing memory buffer from pool [pool = {}]", self.pool_id);
        unsafe {
            if !self.vir_addr.is_null() {
                mpi_log_err!(
                    ffi::GK_API_SYS_Munmap(self.vir_addr, self.size as u32),
                    "Error unmapping memory buffer"
                );
            }
            mpi_log_err!(
                ffi::GK_API_VB_ReleaseBlock(self.block),
                "Error releasing memory buffer"
            );
        }
    }
}

impl MemBufferInner {
    pub(crate) fn data(&self) -> Result<&[u8], Error> {
        // Mapped for the lifetime of the buffer
        Ok(unsafe { slice::from_raw_parts(self.vir_addr as *const u8, self.size) })
    }

    pub(crate) fn data_mut(&mut self) -> Result<&mut [u8], Error> {
        Ok(unsafe { slice::from_raw_parts_mut(self.vir_addr as *mut u8, self.size) })
    }
}

/// A frame description of a memory buffer, to send it to VPSS or VENC.
///
/// Rows are packed: the stride is the width in bytes, and for NV12 the
/// chroma plane follows the luma plane directly.
pub(crate) struct MbFrameInner {
    frame: ffi::VIDEO_FRAME_INFO_S,
}

impl MbFrameInner {
    pub(crate) fn new(
        buf: &MemBufferInner, format: PixelFormat, width: u16, height: u16
    ) -> MbFrameInner {
        let width = width as u32;
        let height = height as u32;
        let phys_addr = buf.phys_addr;
        let vir_addr = buf.vir_addr as u64;

        let mut frame = unsafe { std::mem::zeroed::<ffi::VIDEO_FRAME_INFO_S>() };
        frame.u32PoolId = buf.pool_id;
        let v = &mut frame.stVFrame;
        v.u32Width = width;
        v.u32Height = height;
        v.enField = ffi::VIDEO_FIELD_E_VIDEO_FIELD_FRAME;
        v.enPixelFormat = pixel_format(format);
        v.enVideoFormat = ffi::VIDEO_FORMAT_E_VIDEO_FORMAT_LINEAR;
        v.enCompressMode = ffi::COMPRESS_MODE_E_COMPRESS_MODE_NONE;
        v.enDynamicRange = ffi::DYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8;
        v.enColorGamut = ffi::COLOR_GAMUT_E_COLOR_GAMUT_BT601;
        match format {
            PixelFormat::Nv12 => {
                let luma_size = (width * height) as u64;
                v.u32Stride = [width, width, 0];
                v.u64PhyAddr = [phys_addr, phys_addr + luma_size, 0];
                v.u64VirAddr = [vir_addr, vir_addr + luma_size, 0];
            }
            PixelFormat::Yuyv | PixelFormat::Rgb24 => {
                let stride = (format.bytes_per_pixel() * width).ceil();
                v.u32Stride = [stride, 0, 0];
                v.u64PhyAddr = [phys_addr, 0, 0];
                v.u64VirAddr = [vir_addr, 0, 0];
            }
        }
        Self { frame }
    }

    pub(crate) fn frame(&self) -> &ffi::VIDEO_FRAME_INFO_S {
        &self.frame
    }
}
