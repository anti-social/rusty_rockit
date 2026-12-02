use std::mem::MaybeUninit;
use std::slice;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use rockit_sys::mpi as ffi;

use super::mb::MbFrameInner;
use super::{SysContext, pixel_format};
use crate::vpss::{VpssChannelConfig, VpssGroupConfig, channel_state, state};
use crate::{AcquiredResource, Error, ResourceManager, mpi_check, mpi_log_err};

pub(crate) struct VpssGroupInner {
    id: i32,
    state: AtomicU8,
    channels: ResourceManager,
    _resource: AcquiredResource,
}

impl Drop for VpssGroupInner {
    fn drop(&mut self) {
        if self.state.load(Ordering::Relaxed) == state::Runtime::Started as u8 {
            log::debug!("Stopping VPSS group [id = {}]", self.id);
            unsafe {
                mpi_log_err!(
                    ffi::RK_MPI_VPSS_StopGrp(self.id),
                    "Error stopping VPSS group"
                );
            }
        }
        log::debug!("Destroying VPSS group [id = {}]", self.id);
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_VPSS_DestroyGrp(self.id),
                "Error destroying VPSS group"
            );
        }
    }
}

impl VpssGroupInner {
    pub(crate) fn new(
        resource: AcquiredResource, cfg: &VpssGroupConfig, _context: &SysContext
    ) -> Result<Self, Error> {
        let id = resource.id as i32;
        unsafe {
            let attrs = ffi::rkVPSS_GRP_ATTR_S {
                u32MaxW: cfg.max_width as _,
                u32MaxH: cfg.max_height as _,
                enPixelFormat: pixel_format(cfg.pixel_format),
                enDynamicRange: ffi::rkDYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8,
                stFrameRate: ffi::rkFRAME_RATE_CTRL_S {
                    s32SrcFrameRate: -1,
                    s32DstFrameRate: -1,
                },
                enCompressMode: ffi::rkCOMPRESS_MODE_E_COMPRESS_MODE_NONE,
            };
            mpi_check!(ffi::RK_MPI_VPSS_CreateGrp(id, &attrs as *const _));
        }
        Ok(Self {
            id,
            state: AtomicU8::new(state::Runtime::Initialized as u8),
            channels: ResourceManager::new(
                format!("vpss_channel:{id}"), ffi::VPSS_MAX_CHN_NUM as usize
            ),
            _resource: resource,
        })
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    pub(crate) fn channel(
        &self, cfg: &VpssChannelConfig
    ) -> Result<VpssChannelInner, Error> {
        let channel = self.channels.acqure()?;
        VpssChannelInner::new(channel, self.id, cfg)
    }

    pub(crate) fn start(&self) -> Result<(), Error> {
        unsafe {
            mpi_check!(ffi::RK_MPI_VPSS_StartGrp(self.id));
        }
        self.state.store(state::Runtime::Started as u8, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn send_frame(
        &self, pipe_id: i32, frame: &mut MbFrameInner, timeout: Duration
    ) -> Result<(), Error> {
        log::trace!("Sending VPSS frame [group = {}]", self.id);
        unsafe {
            mpi_check!(
                ffi::RK_MPI_VPSS_SendFrame(
                    self.id,
                    pipe_id,
                    frame.frame() as *const _,
                    timeout.as_millis() as i32,
                )
            );
        }
        Ok(())
    }
}

pub(crate) struct VpssChannelInner {
    id: i32,
    group_id: i32,
    state: AtomicU8,
    _resource: AcquiredResource,
}

impl Drop for VpssChannelInner {
    fn drop(&mut self) {
        if self.state.load(Ordering::Relaxed) == channel_state::Runtime::Enabled as u8 {
            if let Err(e) = self.disable() {
                log::error!(
                    "Error disabling VPSS channel [ group = {}, channel = {} ]: {e}",
                    self.group_id, self.id
                );
            }
        }
    }
}

impl VpssChannelInner {
    fn new(
        resource: AcquiredResource,
        group_id: i32,
        cfg: &VpssChannelConfig,
    ) -> Result<Self, Error> {
        let channel_id = resource.id as i32;
        unsafe {
            let channel_attrs = ffi::rkVPSS_CHN_ATTR_S {
                enChnMode: ffi::rkVPSS_CHN_MODE_E_VPSS_CHN_MODE_USER,
                u32Width: cfg.width as _,
                u32Height: cfg.height as _,
                enVideoFormat: ffi::rkVIDEO_FORMAT_E_VIDEO_FORMAT_LINEAR,
                enPixelFormat: pixel_format(cfg.pixel_format),
                enDynamicRange: ffi::rkDYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8,
                enCompressMode: ffi::rkCOMPRESS_MODE_E_COMPRESS_MODE_NONE,
                stFrameRate: ffi::rkFRAME_RATE_CTRL_S {
                    s32SrcFrameRate: -1,
                    s32DstFrameRate: -1,
                },
                bMirror: cfg.mirror as _,
                bFlip: cfg.flip as _,
                u32Depth: cfg.queue_size as _,
                stAspectRatio: ffi::rkASPECT_RATIO_S {
                    enMode: ffi::rkASPECT_RATIO_E_ASPECT_RATIO_NONE,
                    u32BgColor: 0,
                    stVideoRect: ffi::rkRECT_S {
                        s32X: 0,
                        s32Y: 0,
                        u32Width: 0,
                        u32Height: 0,
                    }
                },
                u32FrameBufCnt: cfg.frame_buffer_count as _,
            };
            mpi_check!(
                ffi::RK_MPI_VPSS_SetChnAttr(group_id, channel_id, &channel_attrs as *const _)
            );
        }
        Ok(VpssChannelInner {
            id: channel_id,
            group_id: group_id,
            state: AtomicU8::new(channel_state::Runtime::Disabed as _),
            _resource: resource,
        })
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    pub(crate) fn group_id(&self) -> i32 {
        self.group_id
    }

    pub(crate) fn enable(&self) -> Result<(), Error> {
        log::debug!(
            "Enabling VPSS channel [group = {}, channel = {}]", self.group_id, self.id
        );
        unsafe {
            mpi_check!(
                ffi::RK_MPI_VPSS_EnableChn(self.group_id, self.id)
            );
        }
        self.state.store(channel_state::Runtime::Enabled as u8, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn disable(&self) -> Result<(), Error> {
        log::debug!(
            "Disabling VPSS channel [group = {}, channel = {}]", self.group_id, self.id
        );
        unsafe {
            mpi_check!(
                ffi::RK_MPI_VPSS_DisableChn(self.group_id, self.id)
            );
        }
        self.state.store(channel_state::Runtime::Disabed as u8, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn get_frame(&self, timeout: Duration) -> Result<VpssFrameInner, Error> {
        log::trace!(
            "Getting VPSS channel frame [group = {}, channel = {}]",
            self.group_id, self.id
        );
        let frame = unsafe {
            let mut frame = MaybeUninit::zeroed();
            mpi_check!(
                ffi::RK_MPI_VPSS_GetChnFrame(
                    self.group_id, self.id, frame.as_mut_ptr(), timeout.as_millis() as i32
                )
            );
            frame.assume_init()
        };
        Ok(VpssFrameInner {
            frame,
            group_id: self.group_id,
            channel_id: self.id,
        })
    }
}

pub(crate) struct VpssFrameInner {
    frame: ffi::rkVIDEO_FRAME_INFO_S,
    group_id: i32,
    channel_id: i32,
}

impl Drop for VpssFrameInner {
    fn drop(&mut self) {
        log::trace!(
            "Releasing VPSS frame [group = {}, channel = {}]",
            self.group_id,
            self.channel_id,
        );
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_VPSS_ReleaseChnFrame(
                    self.group_id, self.channel_id, &self.frame as *const _
                ),
                "Error releasing VPSS frame"
            );
        }
    }
}

impl VpssFrameInner {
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
