use std::mem::MaybeUninit;
use std::slice;
use std::time::Duration;

use rockit_sys::mpi as ffi;

use super::rk_def_err;
use super::SysContext;
use crate::{AcquiredResource, Error, MPI_SUCCESS, mpi_check, mpi_log_err};

const RK_ERR_VI_NOT_CONFIG: i32 = rk_def_err(
    ffi::rkMOD_ID_E_RK_ID_VI as i32,
    ffi::rkERR_LEVEL_E_RK_ERR_LEVEL_ERROR as i32,
    ffi::rkEN_ERR_CODE_E_RK_ERR_NOT_CONFIG as i32,
);

pub(crate) struct CameraInner {
    _dev: ffi::rkVI_DEV_ATTR_S,
    id: i32,
    _resource: AcquiredResource,
}

impl Drop for CameraInner {
    fn drop(&mut self) {
        log::debug!("Disabling VI device [id = {}]", self.id);
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_VI_DisableDev(self.id),
                "Error disabling rockit device"
            );
        }
    }
}

impl CameraInner {
    /// Enables the VI device with the id of the camera resource and binds its pipe
    pub(crate) fn new(resource: AcquiredResource, _context: &SysContext) -> Result<Self, Error> {
        let dev_id = resource.id as i32;
        let dev = unsafe {
            let mut dev = MaybeUninit::zeroed();
            let res = ffi::RK_MPI_VI_GetDevAttr(dev_id, dev.as_mut_ptr());
            if res == RK_ERR_VI_NOT_CONFIG {
                mpi_check!(ffi::RK_MPI_VI_SetDevAttr(dev_id, dev.as_mut_ptr()));
            }
            dev.assume_init()
        };
        // From here on the device is disabled on drop
        let inner = CameraInner { id: dev_id, _dev: dev, _resource: resource };

        unsafe {
            // Binding a pipe is only possible right after enabling the device
            if ffi::RK_MPI_VI_GetDevIsEnable(dev_id) != MPI_SUCCESS {
                mpi_check!(ffi::RK_MPI_VI_EnableDev(dev_id));

                let mut pipe_ids = [0; ffi::MAX_VI_BIND_PIPE_NUM as usize];
                pipe_ids[0] = inner.pipe_id();
                let mut pipe = ffi::rkVI_DEV_BIND_PIPE_S {
                    u32Num: 1,
                    PipeId: pipe_ids,
                    bDataOffline: 0,
                    bUserStartPipe: [0; ffi::MAX_VI_BIND_PIPE_NUM as usize],
                };
                mpi_check!(ffi::RK_MPI_VI_SetDevBindPipe(dev_id, &mut pipe as *mut _));
            }
        }

        Ok(inner)
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    /// Rockit binds a single pipe to a VI device and the pipe id must be the same as
    /// the device id (Rockchip MPI guide, VI_DEV_BIND_PIPE_S).
    pub(crate) fn pipe_id(&self) -> i32 {
        self.id
    }
}

pub(crate) struct ViChannelInner {
    id: i32,
    pipe_id: i32,
}

impl Drop for ViChannelInner {
    fn drop(&mut self) {
        log::debug!("Disabling VI channel [pipe = {}, id = {}]", self.pipe_id, self.id);
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_VI_DisableChn(self.pipe_id, self.id),
                "Error disabling rockit channel"
            );
        }
    }
}

impl ViChannelInner {
    pub(crate) fn new(
        pipe_id: i32,
        channel_id: u8,
        width: u16,
        height: u16,
    ) -> Result<Self, Error> {
        if channel_id as u32 >= ffi::VI_MAX_CHN_NUM {
            return Err(Error::InvalidChannelId { id: channel_id });
        }
        let channel_id = channel_id as i32;

        unsafe {
            let mut channel = ffi::VI_CHN_ATTR_S {
                stSize: ffi::SIZE_S {
                    u32Width: width as _,
                    u32Height: height as _,
                },
                enPixelFormat: ffi::rkPIXEL_FORMAT_E_RK_FMT_YUV420SP,
                enDynamicRange: ffi::rkDYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8,
                enVideoFormat: ffi::rkVIDEO_FORMAT_E_VIDEO_FORMAT_LINEAR,
                enCompressMode: ffi::rkCOMPRESS_MODE_E_COMPRESS_MODE_NONE,
                bMirror: 0,
                bFlip: 0,
                u32Depth: 0,
                stFrameRate: ffi::FRAME_RATE_CTRL_S {
                    s32SrcFrameRate: 30,
                    s32DstFrameRate: 30,
                },
                enAllocBufType: ffi::rkVI_ALLOC_BUF_TYPE_E_VI_ALLOC_BUF_TYPE_INTERNAL,
                stIspOpt: ffi::VI_ISP_OPT_S {
                    u32BufCount: 2,
                    u32BufSize: 0,
                    enCaptureType: 0,
                    enMemoryType: ffi::rkVI_V4L2_MEMORY_TYPE_VI_V4L2_MEMORY_TYPE_DMABUF,
                    aEntityName: [0; _],
                    bNoUseLibV4L2: 0,
                    stMaxSize: ffi::SIZE_S {
                        u32Width: 0,
                        u32Height: 0,
                    },
                    stWindow: ffi::RECT_S {
                        s32X: 0,
                        s32Y: 0,
                        u32Width: 0,
                        u32Height: 0,
                    },
                },
                stShareBufChn: ffi::MPP_CHN_S {
                    enModId: ffi::rkMOD_ID_E_RK_ID_CMPI,
                    s32DevId: 0,
                    s32ChnId: 0,
                },
            };
            mpi_check!(
                ffi::RK_MPI_VI_SetChnAttr(pipe_id, channel_id, &mut channel as *mut _)
            );
            mpi_check!(ffi::RK_MPI_VI_EnableChn(pipe_id, channel_id));
        };

        Ok(Self { id: channel_id, pipe_id })
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    pub(crate) fn pipe_id(&self) -> i32 {
        self.pipe_id
    }

    pub(crate) fn get_frame(&self, timeout: Duration) -> Result<ViFrameInner, Error> {
        let frame = unsafe {
            let mut frame = MaybeUninit::zeroed();
            mpi_check!(
                ffi::RK_MPI_VI_GetChnFrame(
                    self.pipe_id, self.id, frame.as_mut_ptr(), timeout.as_millis() as i32
                )
            );
            frame.assume_init()
        };

        Ok(ViFrameInner { frame, pipe_id: self.pipe_id, channel_id: self.id })
    }
}

pub(crate) struct ViFrameInner {
    frame: ffi::rkVIDEO_FRAME_INFO_S,
    pipe_id: i32,
    channel_id: i32,
}

impl Drop for ViFrameInner {
    fn drop(&mut self) {
        log::trace!("Releasing VI frame [channel = {}]", self.channel_id);
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_VI_ReleaseChnFrame(
                    self.pipe_id, self.channel_id, &self.frame as *const _
                ),
                "Error releasing channel frame"
            );
        }
    }
}

impl ViFrameInner {
    pub(crate) fn width(&self) -> u32 {
        self.frame.stVFrame.u32Width
    }

    pub(crate) fn height(&self) -> u32 {
        self.frame.stVFrame.u32Height
    }

    pub(crate) fn data(&self) -> Result<&[u8], Error> {
        let frame = self.frame;
        let data = unsafe {
            let data_ptr = ffi::RK_MPI_MB_Handle2VirAddr(frame.stVFrame.pMbBlk);
            if data_ptr.is_null() {
                return Err(Error::InvalidFramePointer);
            }
            slice::from_raw_parts(
                data_ptr as *const u8,
                frame.stVFrame.u32Width as usize * frame.stVFrame.u32Height as usize * 3 / 2
            )
        };
        Ok(data)
    }
}
