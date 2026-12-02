//! VPSS: scaling, mirroring and flipping of the frames of a VI channel or of
//! frames sent from memory.
//!
//! The channels output NV12, also from the NV21 frames of VI. Other pixel
//! formats are rejected.
//!
//! What a GK7205V300 does, found on the hardware:
//! - Channel 0 only passes frames through at the input size: a scaled
//!   channel 0 is accepted but never gets a frame. Scaled channels are
//!   therefore 1 and 2, a channel at the group's maximum size takes 0 if free.
//! - The channels write into the common pool `sys_init` sizes for the sensor.
//!   With private pools (`VB_SOURCE_PRIVATE`) VPSS allocates nothing and
//!   processes no frame, user pools (`VB_SOURCE_USER`, for
//!   `VPSS_AttachVbPool`) are an illegal parameter.
//! - VI feeds VPSS offline (see `vi.rs`), so `send_frame` works as well.

use std::mem::zeroed;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use goke_sys as ffi;

use super::frame::{ChannelFrame, FrameSource};
use super::mb::MbFrameInner;
use super::{SysContext, pixel_format, timeout_ms, unsupported};
use crate::vpss::{VpssChannelConfig, VpssGroupConfig, channel_state, state};
use crate::{AcquiredResource, Error, PixelFormat, ResourceManager, mpi_check, mpi_log_err};

/// The physical channels. The extended channels (`SetExtChnAttr`) are not
/// supported.
const MAX_CHANNELS: usize = ffi::VPSS_MAX_PHY_CHN_NUM as usize;
/// The channel without a scaler
const PASSTHROUGH_CHANNEL: usize = 0;

fn check_format(format: PixelFormat) -> Result<(), Error> {
    match format {
        PixelFormat::Nv12 => Ok(()),
        PixelFormat::Yuyv | PixelFormat::Rgb24 => Err(unsupported("VPSS formats other than NV12")),
    }
}

/// VPSS channels write into the common pools. The module parameter outlives
/// the process and can only change while no group exists, so it's set (if
/// needed) before a group is created.
fn use_common_vpss_pools() -> Result<(), Error> {
    unsafe {
        let mut param = zeroed::<ffi::VPSS_MOD_PARAM_S>();
        mpi_check!(ffi::GK_API_VPSS_GetModParam(&mut param as *mut _));
        if param.u32VpssVbSource != ffi::VB_SOURCE_E_VB_SOURCE_COMMON {
            param.u32VpssVbSource = ffi::VB_SOURCE_E_VB_SOURCE_COMMON;
            mpi_check!(ffi::GK_API_VPSS_SetModParam(&param as *const _));
        }
    }
    Ok(())
}

fn group_attr(cfg: &VpssGroupConfig) -> ffi::VPSS_GRP_ATTR_S {
    let mut attr = unsafe { zeroed::<ffi::VPSS_GRP_ATTR_S>() };
    attr.u32MaxW = cfg.max_width as u32;
    attr.u32MaxH = cfg.max_height as u32;
    attr.enPixelFormat = pixel_format(cfg.pixel_format);
    attr.enDynamicRange = ffi::DYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8;
    attr.stFrameRate = ffi::FRAME_RATE_CTRL_S { s32SrcFrameRate: -1, s32DstFrameRate: -1 };
    // No 3D noise reduction: its reference frames would take common pool blocks
    attr.bNrEn = 0;
    attr
}

fn channel_attr(cfg: &VpssChannelConfig) -> ffi::VPSS_CHN_ATTR_S {
    let mut attr = unsafe { zeroed::<ffi::VPSS_CHN_ATTR_S>() };
    attr.enChnMode = ffi::VPSS_CHN_MODE_E_VPSS_CHN_MODE_USER;
    attr.u32Width = cfg.width as u32;
    attr.u32Height = cfg.height as u32;
    attr.enVideoFormat = ffi::VIDEO_FORMAT_E_VIDEO_FORMAT_LINEAR;
    attr.enPixelFormat = pixel_format(cfg.pixel_format);
    attr.enDynamicRange = ffi::DYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8;
    attr.enCompressMode = ffi::COMPRESS_MODE_E_COMPRESS_MODE_NONE;
    attr.stFrameRate = ffi::FRAME_RATE_CTRL_S { s32SrcFrameRate: -1, s32DstFrameRate: -1 };
    attr.bMirror = cfg.mirror as _;
    attr.bFlip = cfg.flip as _;
    attr.u32Depth = cfg.queue_size as u32;
    attr.stAspectRatio.enMode = ffi::ASPECT_RATIO_E_ASPECT_RATIO_NONE;
    attr
}

/// The channel ids to try for a channel, in order: only 1 and 2 can scale
fn channel_candidates(group: &VpssGroupConfig, cfg: &VpssChannelConfig) -> &'static [usize] {
    if (cfg.width, cfg.height) == (group.max_width, group.max_height) {
        &[PASSTHROUGH_CHANNEL, 1, 2]
    } else {
        &[1, 2]
    }
}

pub(crate) struct VpssGroupInner {
    id: i32,
    config: VpssGroupConfig,
    state: AtomicU8,
    channels: ResourceManager,
    _resource: AcquiredResource,
}

impl Drop for VpssGroupInner {
    fn drop(&mut self) {
        unsafe {
            if self.state.load(Ordering::Relaxed) == state::Runtime::Started as u8 {
                log::debug!("Stopping VPSS group [id = {}]", self.id);
                mpi_log_err!(ffi::GK_API_VPSS_StopGrp(self.id), "Error stopping VPSS group");
            }
            log::debug!("Destroying VPSS group [id = {}]", self.id);
            mpi_log_err!(ffi::GK_API_VPSS_DestroyGrp(self.id), "Error destroying VPSS group");
        }
    }
}

impl VpssGroupInner {
    /// Needs the common pool `sys_init` sizes for the sensor
    pub(crate) fn new(
        resource: AcquiredResource, cfg: &VpssGroupConfig, context: &SysContext
    ) -> Result<Self, Error> {
        check_format(cfg.pixel_format)?;
        context.sensor()
            .map_err(|_| unsupported("VPSS without MpiConfig::sensor, it sizes the VPSS pool"))?;
        let id = resource.id as i32;
        use_common_vpss_pools()?;
        let attr = group_attr(cfg);
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_CreateGrp(id, &attr as *const _));
        }
        Ok(Self {
            id,
            config: *cfg,
            state: AtomicU8::new(state::Runtime::Initialized as u8),
            channels: ResourceManager::new(format!("vpss_channel:{id}"), MAX_CHANNELS),
            _resource: resource,
        })
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    /// Channel 0 can't scale, so the channel id depends on the size: a scaled
    /// channel fails with `ResourceUnavailable` once channels 1 and 2 are taken
    pub(crate) fn channel(&self, cfg: &VpssChannelConfig) -> Result<VpssChannelInner, Error> {
        let candidates = channel_candidates(&self.config, cfg);
        let resource = candidates.iter()
            .find_map(|&id| self.channels.acqure_specific(id).ok())
            .ok_or_else(|| Error::ResourceUnavailable {
                name: format!("vpss_channel:{} (scaling)", self.id),
                id: None,
            })?;
        VpssChannelInner::new(resource, self.id, cfg)
    }

    pub(crate) fn start(&self) -> Result<(), Error> {
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_StartGrp(self.id));
        }
        self.state.store(state::Runtime::Started as u8, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn send_frame(
        &self, pipe_id: i32, frame: &mut MbFrameInner, timeout: Duration
    ) -> Result<(), Error> {
        log::trace!("Sending VPSS frame [group = {}]", self.id);
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_SendFrame(
                self.id, pipe_id, frame.frame() as *const _, timeout_ms(timeout)
            ));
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
                    "Error disabling VPSS channel [group = {}, channel = {}]: {e}",
                    self.group_id, self.id
                );
            }
        }
    }
}

impl VpssChannelInner {
    /// The frames come from the common pool, `frame_buffer_count` is not used
    fn new(resource: AcquiredResource, group_id: i32, cfg: &VpssChannelConfig) -> Result<Self, Error> {
        check_format(cfg.pixel_format)?;
        let id = resource.id as i32;
        let attr = channel_attr(cfg);
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_SetChnAttr(group_id, id, &attr as *const _));
        }
        Ok(Self {
            id,
            group_id,
            state: AtomicU8::new(channel_state::Runtime::Disabed as u8),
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
        log::debug!("Enabling VPSS channel [group = {}, channel = {}]", self.group_id, self.id);
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_EnableChn(self.group_id, self.id));
        }
        self.state.store(channel_state::Runtime::Enabled as u8, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn disable(&self) -> Result<(), Error> {
        log::debug!("Disabling VPSS channel [group = {}, channel = {}]", self.group_id, self.id);
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_DisableChn(self.group_id, self.id));
        }
        self.state.store(channel_state::Runtime::Disabed as u8, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn get_frame(&self, timeout: Duration) -> Result<VpssFrameInner, Error> {
        log::trace!("Getting VPSS frame [group = {}, channel = {}]", self.group_id, self.id);
        let mut frame = unsafe { zeroed::<ffi::VIDEO_FRAME_INFO_S>() };
        unsafe {
            mpi_check!(ffi::GK_API_VPSS_GetChnFrame(
                self.group_id, self.id, &mut frame as *mut _, timeout_ms(timeout)
            ));
        }
        ChannelFrame::map(frame, FrameSource::Vpss { group: self.group_id, channel: self.id })
    }
}

/// A frame of a VPSS channel, NV12
pub(crate) type VpssFrameInner = ChannelFrame;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpss::FrameRateControl;

    fn channel_config() -> VpssChannelConfig {
        VpssChannelConfig {
            pixel_format: PixelFormat::Nv12,
            width: 640,
            height: 360,
            frame_rate: FrameRateControl { src: 30, dst: 30 },
            mirror: true,
            flip: false,
            queue_size: 2,
            frame_buffer_count: 2,
        }
    }

    #[test]
    fn channel_attributes() {
        let attr = channel_attr(&channel_config());
        assert_eq!((attr.u32Width, attr.u32Height, attr.u32Depth), (640, 360, 2));
        assert_eq!((attr.bMirror, attr.bFlip), (1, 0));
        assert_eq!(attr.enPixelFormat, ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YUV_SEMIPLANAR_420);
    }

    #[test]
    fn only_channels_1_and_2_scale() {
        let group = VpssGroupConfig {
            pixel_format: PixelFormat::Nv12,
            max_width: 1920,
            max_height: 1080,
            frame_rate: FrameRateControl { src: 30, dst: 30 },
        };
        let mut cfg = channel_config();
        assert_eq!(channel_candidates(&group, &cfg), [1, 2]);
        (cfg.width, cfg.height) = (1920, 1080);
        assert_eq!(channel_candidates(&group, &cfg), [0, 1, 2]);
    }

    #[test]
    fn only_nv12_is_supported() {
        assert!(check_format(PixelFormat::Nv12).is_ok());
        assert!(matches!(check_format(PixelFormat::Rgb24), Err(Error::Unsupported { .. })));
    }
}
