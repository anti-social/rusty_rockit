//! Goke GK7205V200/V300 MPI (OpenIPC), a HiSilicon Hi3516EV200 derivative.
//!
//! Implemented: system init, binding, memory buffer pools, VI, VPSS and VENC.

mod frame;
pub(crate) mod mb;
mod mipi;
pub(crate) mod venc;
pub(crate) mod vi;
pub(crate) mod vpss;

use goke_sys as ffi;

use super::Endpoint;
use crate::sensor::SensorConfig;
use crate::{Error, MpiConfig, PixelFormat, mpi_check};

pub(crate) const MAX_CAMERAS: usize = ffi::VI_MAX_DEV_NUM as usize;
pub(crate) const MAX_VENC_CHANNELS: usize = ffi::VENC_MAX_CHN_NUM as usize;
pub(crate) const MAX_VPSS_GROUPS: usize = ffi::VPSS_MAX_GRP_NUM as usize;

/// Pools the VB system can hold, common and private (`VB_CreatePool`) together.
/// The value of the HiSilicon SDK samples.
const MAX_VB_POOLS: u32 = 128;
/// Blocks of the common pool for VI frames: the frames a channel queues for
/// `get_frame`, the one being written and the one being encoded
const VI_POOL_BLOCKS: u32 = vi::CHANNEL_DEPTH + 2;
/// Blocks of the common pool for VPSS output, which can't come from anywhere
/// else (see `vpss.rs`): enough for two channels, each with a frame queued
/// for `get_frame`, one being written and one being encoded
const VPSS_POOL_BLOCKS: u32 = 6;
/// Stride alignment of VI output
const VI_ALIGN: u32 = 32;

/// `COMMON_GetPicBufferSize` of the SDK for uncompressed 8-bit 4:2:0
fn yuv420_buffer_size(width: u32, height: u32) -> u32 {
    width.div_ceil(VI_ALIGN) * VI_ALIGN * height.div_ceil(2) * 2 * 3 / 2
}

/// What `sys_init` set up for the camera
pub(crate) struct SysContext {
    /// The sensor the common pools are sized for
    sensor: Option<SensorConfig>,
}

impl SysContext {
    pub(crate) fn sensor(&self) -> Result<&SensorConfig, Error> {
        self.sensor.as_ref()
            .ok_or_else(|| unsupported("a camera without MpiConfig::sensor"))
    }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { what }
}

/// An MPI timeout in milliseconds
fn timeout_ms(timeout: std::time::Duration) -> i32 {
    timeout.as_millis().min(i32::MAX as u128) as i32
}

/// Configures the video buffer (VB) system and initializes the MPI, in the
/// order the SDK requires: `VB_SetConfig`, `VB_Init`, `SYS_Init`.
///
/// VI and VPSS only take their buffers from common pools (attaching other
/// pools isn't supported), so a common pool is sized for the sensor in `cfg`:
/// blocks of a full frame for VI and for VPSS output. Without a sensor there
/// are no common pools, no camera and no VPSS. Memory buffers come from
/// private pools (`MemBufferPool`).
///
/// Fails if another process (e.g. majestic) has initialized the MPI.
pub(crate) fn sys_init(cfg: &MpiConfig) -> Result<SysContext, Error> {
    let sensor = cfg.sensor.clone();
    let mut config = unsafe { std::mem::zeroed::<ffi::VB_CONFIG_S>() };
    config.u32MaxPoolCnt = MAX_VB_POOLS;
    match &sensor {
        Some(sensor) => {
            log::debug!("Sizing the VI/VPSS pool for {}x{}", sensor.width, sensor.height);
            let pool = &mut config.astCommPool[0];
            pool.u64BlkSize = yuv420_buffer_size(sensor.width, sensor.height) as u64;
            pool.u32BlkCnt = VI_POOL_BLOCKS + VPSS_POOL_BLOCKS;
            pool.enRemapMode = ffi::VB_REMAP_MODE_E_VB_REMAP_MODE_NONE;
        }
        None => log::info!("No sensor configured, the camera and VPSS are unavailable"),
    }
    unsafe {
        mpi_check!(ffi::GK_API_VB_SetConfig(&config as *const _));
        mpi_check!(ffi::GK_API_VB_Init());
        let ret = ffi::GK_API_SYS_Init();
        if ret != crate::MPI_SUCCESS {
            ffi::GK_API_VB_Exit();
            mpi_check!(ret);
        }
    }
    Ok(SysContext { sensor })
}

/// Exits the MPI and the VB system, both even if the first fails
pub(crate) fn sys_exit() -> Result<(), Error> {
    let (sys, vb) = unsafe { (ffi::GK_API_SYS_Exit(), ffi::GK_API_VB_Exit()) };
    mpi_check!(sys);
    mpi_check!(vb);
    Ok(())
}

fn mpp_channel(endpoint: Endpoint) -> ffi::MPP_CHN_S {
    let (module, dev_id, channel_id) = match endpoint {
        Endpoint::Vi { pipe, channel } => (ffi::MOD_ID_E_MOD_ID_VI, pipe, channel),
        Endpoint::Vpss { group, channel } => (ffi::MOD_ID_E_MOD_ID_VPSS, group, channel),
        Endpoint::Venc { channel } => (ffi::MOD_ID_E_MOD_ID_VENC, 0, channel),
    };
    ffi::MPP_CHN_S { enModId: module, s32DevId: dev_id, s32ChnId: channel_id }
}

pub(crate) fn bind(src: Endpoint, dst: Endpoint) -> Result<(), Error> {
    let src = mpp_channel(src);
    let dst = mpp_channel(dst);
    unsafe {
        mpi_check!(ffi::GK_API_SYS_Bind(&src as *const _, &dst as *const _));
    }
    Ok(())
}

pub(crate) fn unbind(src: Endpoint, dst: Endpoint) -> Result<(), Error> {
    let src = mpp_channel(src);
    let dst = mpp_channel(dst);
    unsafe {
        mpi_check!(ffi::GK_API_SYS_UnBind(&src as *const _, &dst as *const _));
    }
    Ok(())
}

pub(crate) fn pixel_format(format: PixelFormat) -> ffi::PIXEL_FORMAT_E {
    match format {
        // HiSilicon's YUV is NV12 (U first), YVU is NV21
        PixelFormat::Nv12 => ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YUV_SEMIPLANAR_420,
        PixelFormat::Yuyv => ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YUYV_PACKAGE_422,
        PixelFormat::Rgb24 => ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_888,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_size_matches_the_sdk() {
        // The common pool block size majestic configures for 1080p
        assert_eq!(yuv420_buffer_size(1920, 1080), 3_110_400);
        assert_eq!(yuv420_buffer_size(1270, 721), 1280 * 722 * 3 / 2);
    }

    #[test]
    fn endpoints_map_to_mpp_channels() {
        let vi = mpp_channel(Endpoint::Vi { pipe: 0, channel: 1 });
        assert_eq!((vi.enModId, vi.s32DevId, vi.s32ChnId), (ffi::MOD_ID_E_MOD_ID_VI, 0, 1));
        let vpss = mpp_channel(Endpoint::Vpss { group: 3, channel: 0 });
        assert_eq!((vpss.enModId, vpss.s32DevId, vpss.s32ChnId), (ffi::MOD_ID_E_MOD_ID_VPSS, 3, 0));
        let venc = mpp_channel(Endpoint::Venc { channel: 4 });
        assert_eq!((venc.enModId, venc.s32DevId, venc.s32ChnId), (ffi::MOD_ID_E_MOD_ID_VENC, 0, 4));
    }
}
