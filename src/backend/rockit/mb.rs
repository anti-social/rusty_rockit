use std::ffi::c_void;
use std::{ptr, slice};

use rockit_sys::mpi as ffi;

use super::pixel_format;
use crate::{Error, PixelFormat, mpi_log_err};

const MB_INVALID_POOLID: u32 = ffi::MB_INVALID_POOLID as u32;

pub(crate) struct MemBufferPoolInner {
    id: u32,
}

impl Drop for MemBufferPoolInner {
    fn drop(&mut self) {
        log::debug!("Destroying memory buffer pool [id = {}]", self.id);
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_MB_DestroyPool(self.id),
                "Error destroying memory buffer pool"
            );
        }
    }
}

impl MemBufferPoolInner {
    /// A pool of one preallocated DMA buffer of `buf_size` bytes
    pub(crate) fn new(buf_size: u32) -> Result<Self, Error> {
        let mut pool_config = ffi::rkMB_POOL_CONFIG_S {
            bNotDelete: false as u32,
            bPreAlloc: true as u32,
            enAllocType: ffi::rkMB_ALLOC_TYPE_MB_ALLOC_TYPE_DMA,
            enRemapMode: ffi::rkMB_REMAP_MODE_E_MB_REMAP_MODE_NONE,
            enDmaType: ffi::rkMB_DMA_TYPE_E_MB_DMA_TYPE_NONE,
            u32MBCnt: 1,
            u64MBSize: buf_size as u64,
        };

        let pool_id = unsafe {
            ffi::RK_MPI_MB_CreatePool(&mut pool_config as *mut _)
        };
        if pool_id == MB_INVALID_POOLID {
            return Err(Error::CreatePool);
        }
        Ok(Self { id: pool_id })
    }

    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    pub(crate) fn get_buffer(&self, size: u32) -> Result<MemBufferInner, Error> {
        let buf_ptr = unsafe {
            ffi::RK_MPI_MB_GetMB(self.id, size as u64, true as u32)
        };
        if buf_ptr.is_null() {
            return Err(Error::GetBuffer);
        }
        Ok(MemBufferInner { buf_ptr, size: size as _, pool_id: self.id })
    }
}

pub(crate) struct MemBufferInner {
    buf_ptr: *mut c_void,
    size: usize,
    pool_id: u32,
}

impl Drop for MemBufferInner {
    fn drop(&mut self) {
        log::trace!("Releasing memory buffer from pool [pool = {}]", self.pool_id);
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_MB_ReleaseMB(self.buf_ptr),
                "Error releasing memory buffer"
            );
        }
    }
}

impl MemBufferInner {
    pub(crate) fn data(&self) -> Result<&[u8], Error> {
        let data = unsafe {
            let data_ptr = ffi::RK_MPI_MB_Handle2VirAddr(self.buf_ptr);
            if data_ptr.is_null() {
                return Err(Error::InvalidFramePointer);
            }
            slice::from_raw_parts(
                data_ptr as *const u8,
                self.size,
            )
        };
        Ok(data)
    }

    pub(crate) fn data_mut(&mut self) -> Result<&mut [u8], Error> {
        let data = unsafe {
            let data_ptr = ffi::RK_MPI_MB_Handle2VirAddr(self.buf_ptr);
            if data_ptr.is_null() {
                return Err(Error::InvalidFramePointer);
            }
            slice::from_raw_parts_mut(
                data_ptr as *mut u8,
                self.size,
            )
        };
        Ok(data)
    }
}

/// A frame description of a memory buffer, to send it to VPSS or VENC
pub(crate) struct MbFrameInner {
    frame: ffi::rkVIDEO_FRAME_INFO_S,
}

impl MbFrameInner {
    pub(crate) fn new(
        buf: &MemBufferInner, format: PixelFormat, width: u16, height: u16
    ) -> MbFrameInner {
        let width = width as u32;
        let height = height as u32;
        let frame = ffi::rkVIDEO_FRAME_INFO_S {
            stVFrame: ffi::rkVIDEO_FRAME_S {
                pMbBlk: buf.buf_ptr,
                u32Width: width,
                u32Height: height,
                u32VirWidth: width,
                u32VirHeight: height,
                enField: ffi::rkVIDEO_FIELD_E_VIDEO_FIELD_FRAME,
                enPixelFormat: pixel_format(format),
                enVideoFormat: ffi::rkVIDEO_FORMAT_E_VIDEO_FORMAT_LINEAR,
                enCompressMode: ffi::rkCOMPRESS_MODE_E_COMPRESS_MODE_NONE,
                enDynamicRange: ffi::rkDYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8,
                enColorGamut: ffi::rkCOLOR_GAMUT_E_COLOR_GAMUT_BT601,

                pVirAddr: [ptr::null_mut(); ffi::RK_MAX_COLOR_COMPONENT as usize],

                u32TimeRef: 0,
                u64PTS: 0,

                u64PrivateData: 0,
                u32FrameFlag: 0,
            },
        };

        Self { frame }
    }

    pub(crate) fn frame(&self) -> &ffi::rkVIDEO_FRAME_INFO_S {
        &self.frame
    }
}
