//! Camera bring-up: MIPI receiver, VI device and pipe, sensor driver and ISP.
//!
//! The attributes are the ones majestic uses for a linear MIPI sensor (read
//! from `/proc/umap` on a GK7205V300), except that VI writes the channel
//! frames to memory (VI-VPSS offline): then `get_frame` works and a channel
//! can be bound to VENC as well as to VPSS. The ISP runs on its own thread
//! (`ISP_Run` blocks until `ISP_Exit`).
//!
//! VI takes the buffers of its channels from the common pool `sys_init` sizes
//! for the sensor. Nothing else works on a GK7205V300: `ChnAttachVbPool` and
//! `PipeAttachVbPool` fail with NOT_SUPPORT, `VB_SOURCE_PRIVATE` is an illegal
//! parameter.
//!
//! VI channels only output NV21 (`SetChnAttr` rejects NV12), frames are
//! converted to NV12 when their data is read (see `frame.rs`).

use std::ffi::{CStr, CString, c_void};
use std::mem::zeroed;
use std::thread::JoinHandle;
use std::time::Duration;

use goke_sys as ffi;

use crate::sensor::{Bayer, RawBits, SensorConfig};
use super::frame::{ChannelFrame, FrameSource};
use super::{mipi, timeout_ms};
use super::SysContext;
use crate::{AcquiredResource, Error, mpi_check, mpi_log_err};

/// Frames a channel keeps for `get_frame`, older ones are dropped
pub(crate) const CHANNEL_DEPTH: u32 = 2;

/// A frame of a VI channel, NV21 handed out as NV12
pub(crate) type ViFrameInner = ChannelFrame;

fn raw_format(bits: RawBits) -> (ffi::PIXEL_FORMAT_E, ffi::DATA_BITWIDTH_E) {
    match bits {
        RawBits::Bits8 => (ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_BAYER_8BPP, ffi::DATA_BITWIDTH_E_DATA_BITWIDTH_8),
        RawBits::Bits10 => (ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_BAYER_10BPP, ffi::DATA_BITWIDTH_E_DATA_BITWIDTH_10),
        RawBits::Bits12 => (ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_BAYER_12BPP, ffi::DATA_BITWIDTH_E_DATA_BITWIDTH_12),
        RawBits::Bits14 => (ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_BAYER_14BPP, ffi::DATA_BITWIDTH_E_DATA_BITWIDTH_14),
        RawBits::Bits16 => (ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_BAYER_16BPP, ffi::DATA_BITWIDTH_E_DATA_BITWIDTH_16),
    }
}

fn dev_attr(sensor: &SensorConfig) -> ffi::VI_DEV_ATTR_S {
    let size = ffi::SIZE_S { u32Width: sensor.width, u32Height: sensor.height };
    let mut attr = unsafe { zeroed::<ffi::VI_DEV_ATTR_S>() };
    attr.enIntfMode = ffi::VI_INTF_MODE_E_VI_MODE_MIPI;
    attr.enWorkMode = ffi::VI_WORK_MODE_E_VI_WORK_MODE_1Multiplex;
    // Raw data on the upper 12 bits of the bus
    attr.au32ComponentMask = [0xFFF0_0000, 0];
    attr.enScanMode = ffi::VI_SCAN_MODE_E_VI_SCAN_PROGRESSIVE;
    attr.as32AdChnId = [-1; ffi::VI_MAX_ADCHN_NUM as usize];
    attr.enDataSeq = ffi::VI_YUV_DATA_SEQ_E_VI_DATA_SEQ_YUYV;
    attr.enInputDataType = ffi::VI_DATA_TYPE_E_VI_DATA_TYPE_RGB;
    attr.stSize = size;
    attr.stBasAttr.stSacleAttr.stBasSize = size;
    attr.stBasAttr.stRephaseAttr.enHRephaseMode = ffi::VI_REPHASE_MODE_E_VI_REPHASE_MODE_NONE;
    attr.stBasAttr.stRephaseAttr.enVRephaseMode = ffi::VI_REPHASE_MODE_E_VI_REPHASE_MODE_NONE;
    attr.stWDRAttr.enWDRMode = ffi::WDR_MODE_E_WDR_MODE_NONE;
    attr.stWDRAttr.u32CacheLine = sensor.height;
    attr.enDataRate = ffi::DATA_RATE_E_DATA_RATE_X1;
    attr
}

fn pipe_attr(sensor: &SensorConfig) -> ffi::VI_PIPE_ATTR_S {
    let (pixel_format, bit_width) = raw_format(sensor.raw_bits);
    let mut attr = unsafe { zeroed::<ffi::VI_PIPE_ATTR_S>() };
    attr.enPipeBypassMode = ffi::VI_PIPE_BYPASS_MODE_E_VI_PIPE_BYPASS_NONE;
    attr.u32MaxW = sensor.width;
    attr.u32MaxH = sensor.height;
    attr.enPixFmt = pixel_format;
    attr.enCompressMode = ffi::COMPRESS_MODE_E_COMPRESS_MODE_NONE;
    attr.enBitWidth = bit_width;
    attr.stFrameRate = ffi::FRAME_RATE_CTRL_S { s32SrcFrameRate: -1, s32DstFrameRate: -1 };
    attr
}

fn channel_attr(width: u32, height: u32) -> ffi::VI_CHN_ATTR_S {
    let mut attr = unsafe { zeroed::<ffi::VI_CHN_ATTR_S>() };
    attr.stSize = ffi::SIZE_S { u32Width: width, u32Height: height };
    // NV21, the only 4:2:0 format VI accepts
    attr.enPixelFormat = ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YVU_SEMIPLANAR_420;
    attr.enDynamicRange = ffi::DYNAMIC_RANGE_E_DYNAMIC_RANGE_SDR8;
    attr.enVideoFormat = ffi::VIDEO_FORMAT_E_VIDEO_FORMAT_LINEAR;
    attr.enCompressMode = ffi::COMPRESS_MODE_E_COMPRESS_MODE_NONE;
    attr.u32Depth = CHANNEL_DEPTH;
    attr.stFrameRate = ffi::FRAME_RATE_CTRL_S { s32SrcFrameRate: -1, s32DstFrameRate: -1 };
    attr
}

fn isp_pub_attr(sensor: &SensorConfig) -> ffi::ISP_PUB_ATTR_S {
    let mut attr = unsafe { zeroed::<ffi::ISP_PUB_ATTR_S>() };
    attr.stWndRect = ffi::RECT_S { s32X: 0, s32Y: 0, u32Width: sensor.width, u32Height: sensor.height };
    attr.stSnsSize = ffi::SIZE_S { u32Width: sensor.width, u32Height: sensor.height };
    attr.f32FrameRate = sensor.frame_rate;
    attr.enBayer = match sensor.bayer {
        Bayer::Rggb => ffi::ISP_BAYER_FORMAT_E_BAYER_RGGB,
        Bayer::Grbg => ffi::ISP_BAYER_FORMAT_E_BAYER_GRBG,
        Bayer::Gbrg => ffi::ISP_BAYER_FORMAT_E_BAYER_GBRG,
        Bayer::Bggr => ffi::ISP_BAYER_FORMAT_E_BAYER_BGGR,
    };
    attr.enWDRMode = ffi::WDR_MODE_E_WDR_MODE_NONE;
    attr
}

fn alg_lib(pipe: i32, name: &CStr) -> ffi::ALG_LIB_S {
    let mut lib = unsafe { zeroed::<ffi::ALG_LIB_S>() };
    lib.s32Id = pipe;
    for (dst, src) in lib.acLibName.iter_mut().zip(name.to_bytes()) {
        *dst = *src as _;
    }
    lib
}

fn ae_lib(pipe: i32) -> ffi::ALG_LIB_S {
    alg_lib(pipe, c"ae_lib")
}

fn awb_lib(pipe: i32) -> ffi::ALG_LIB_S {
    alg_lib(pipe, c"awb_lib")
}

fn dl_error(what: &str) -> Error {
    let reason = unsafe {
        let msg = libc::dlerror();
        if msg.is_null() { "unknown error".to_string() } else { CStr::from_ptr(msg).to_string_lossy().into_owned() }
    };
    Error::Io { what: what.to_string(), message: reason }
}

/// VI takes its buffers from the common pools. The module parameter outlives
/// the process, so it's set explicitly.
fn use_common_vi_pools() -> Result<(), Error> {
    unsafe {
        let mut param = zeroed::<ffi::VI_MOD_PARAM_S>();
        mpi_check!(ffi::GK_API_VI_GetModParam(&mut param as *mut _));
        if param.enViVbSource != ffi::VB_SOURCE_E_VB_SOURCE_COMMON {
            param.enViVbSource = ffi::VB_SOURCE_E_VB_SOURCE_COMMON;
            mpi_check!(ffi::GK_API_VI_SetModParam(&param as *const _));
        }
    }
    Ok(())
}

fn set_vi_vpss_offline(pipe: i32) -> Result<(), Error> {
    unsafe {
        let mut mode = zeroed::<ffi::VI_VPSS_MODE_S>();
        mpi_check!(ffi::GK_API_SYS_GetVIVPSSMode(&mut mode as *mut _));
        mode.aenMode[pipe as usize] = ffi::VI_VPSS_MODE_E_VI_ONLINE_VPSS_OFFLINE;
        mpi_check!(ffi::GK_API_SYS_SetVIVPSSMode(&mode as *const _));
    }
    Ok(())
}

/// What has been set up so far, undone in reverse order on drop
#[derive(Default)]
struct Stages {
    mipi: bool,
    dev: bool,
    pipe_created: bool,
    pipe_started: bool,
    sensor_callbacks: bool,
    ae: bool,
    awb: bool,
    isp_mem: bool,
}

pub(crate) struct CameraInner {
    id: i32,
    stages: Stages,
    /// dlopen handle of the sensor driver
    driver: *mut c_void,
    sensor: *const ffi::ISP_SNS_OBJ_S,
    isp_thread: Option<JoinHandle<i32>>,
    _resource: AcquiredResource,
}

impl Drop for CameraInner {
    fn drop(&mut self) {
        let pipe = self.pipe_id();
        log::debug!("Stopping camera [id = {}]", self.id);
        unsafe {
            if self.stages.isp_mem {
                mpi_log_err!(ffi::GK_API_ISP_Exit(pipe), "Error stopping ISP");
            }
            if let Some(thread) = self.isp_thread.take() {
                match thread.join() {
                    Ok(ret) if ret != crate::MPI_SUCCESS => log::error!("ISP_Run failed: {ret:#x}"),
                    Ok(_) => {}
                    Err(_) => log::error!("ISP thread panicked"),
                }
            }
            if self.stages.awb {
                let mut lib = awb_lib(pipe);
                mpi_log_err!(ffi::GK_API_AWB_UnRegister(pipe, &mut lib), "Error unregistering AWB");
            }
            if self.stages.ae {
                let mut lib = ae_lib(pipe);
                mpi_log_err!(ffi::GK_API_AE_UnRegister(pipe, &mut lib), "Error unregistering AE");
            }
            if self.stages.sensor_callbacks {
                if let Some(unregister) = (*self.sensor).pfnUnRegisterCallback {
                    let (mut ae, mut awb) = (ae_lib(pipe), awb_lib(pipe));
                    mpi_log_err!(unregister(pipe, &mut ae, &mut awb), "Error unregistering the sensor");
                }
            }
            if self.stages.pipe_started {
                mpi_log_err!(ffi::GK_API_VI_StopPipe(pipe), "Error stopping VI pipe");
            }
            if self.stages.pipe_created {
                mpi_log_err!(ffi::GK_API_VI_DestroyPipe(pipe), "Error destroying VI pipe");
            }
            if self.stages.dev {
                mpi_log_err!(ffi::GK_API_VI_DisableDev(self.id), "Error disabling VI device");
            }
            if self.stages.mipi {
                mipi::stop();
            }
            if !self.driver.is_null() {
                libc::dlclose(self.driver);
            }
        }
    }
}

impl CameraInner {
    /// Brings up the sensor of the profile loaded at MPI init on the VI device
    /// with the id of the resource, the pipe has the same id
    pub(crate) fn new(resource: AcquiredResource, context: &SysContext) -> Result<Self, Error> {
        let sensor_config = context.sensor()?;
        log::debug!("Sensor configuration: {sensor_config:?}");

        // From here on whatever is set up is undone on drop
        let mut camera = Self {
            id: resource.id as i32,
            stages: Stages::default(),
            driver: std::ptr::null_mut(),
            sensor: std::ptr::null(),
            isp_thread: None,
            _resource: resource,
        };
        camera.start_vi(sensor_config)?;
        camera.start_isp(sensor_config)?;
        Ok(camera)
    }

    fn start_vi(&mut self, sensor: &SensorConfig) -> Result<(), Error> {
        let pipe = self.pipe_id();
        use_common_vi_pools()?;
        set_vi_vpss_offline(pipe)?;

        mipi::start(sensor)?;
        self.stages.mipi = true;

        unsafe {
            let attr = dev_attr(sensor);
            mpi_check!(ffi::GK_API_VI_SetDevAttr(self.id, &attr as *const _));
            mpi_check!(ffi::GK_API_VI_EnableDev(self.id));
            self.stages.dev = true;

            let mut bind = zeroed::<ffi::VI_DEV_BIND_PIPE_S>();
            bind.u32Num = 1;
            bind.PipeId[0] = pipe;
            mpi_check!(ffi::GK_API_VI_SetDevBindPipe(self.id, &bind as *const _));

            let attr = pipe_attr(sensor);
            mpi_check!(ffi::GK_API_VI_CreatePipe(pipe, &attr as *const _));
            self.stages.pipe_created = true;
            mpi_check!(ffi::GK_API_VI_StartPipe(pipe));
            self.stages.pipe_started = true;

            // ISP_MemInit fails ("get HDR attr failed", VI not ready) until
            // channel 0 has attributes, VI derives the pipe's dynamic range
            // from them. A channel created later sets its own and enables it.
            let attr = channel_attr(sensor.width, sensor.height);
            mpi_check!(ffi::GK_API_VI_SetChnAttr(pipe, 0, &attr as *const _));
        }
        Ok(())
    }

    fn start_isp(&mut self, sensor: &SensorConfig) -> Result<(), Error> {
        let pipe = self.pipe_id();
        let driver_path = CString::new(sensor.driver.as_os_str().as_encoded_bytes())
            .map_err(|_| Error::Unsupported { what: "sensor driver path with a NUL byte" })?;
        let object = CString::new(sensor.object.as_str())
            .map_err(|_| Error::Unsupported { what: "sensor object name with a NUL byte" })?;
        unsafe {
            // The driver resolves the GK_API_ISP/AE/AWB callbacks against this process
            self.driver = libc::dlopen(driver_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
            if self.driver.is_null() {
                return Err(dl_error(&format!("Loading {}", sensor.driver.display())));
            }
            self.sensor = libc::dlsym(self.driver, object.as_ptr()) as *const ffi::ISP_SNS_OBJ_S;
            if self.sensor.is_null() {
                return Err(dl_error(&format!("Finding {} in the sensor driver", sensor.object)));
            }
            let obj = &*self.sensor;
            let (Some(set_bus), Some(register)) = (obj.pfnSetBusInfo, obj.pfnRegisterCallback) else {
                return Err(Error::Unsupported { what: "sensor driver without bus or callback registration" });
            };

            let mut bus = zeroed::<ffi::ISP_SNS_COMMBUS_U>();
            bus.s8I2cDev = 0;
            mpi_check!(set_bus(pipe, bus));
            let (mut ae, mut awb) = (ae_lib(pipe), awb_lib(pipe));
            mpi_check!(register(pipe, &mut ae, &mut awb));
            self.stages.sensor_callbacks = true;
            mpi_check!(ffi::GK_API_AE_Register(pipe, &mut ae));
            self.stages.ae = true;
            mpi_check!(ffi::GK_API_AWB_Register(pipe, &mut awb));
            self.stages.awb = true;

            mpi_check!(ffi::GK_API_ISP_MemInit(pipe));
            self.stages.isp_mem = true;
            let attr = isp_pub_attr(sensor);
            mpi_check!(ffi::GK_API_ISP_SetPubAttr(pipe, &attr as *const _));
            mpi_check!(ffi::GK_API_ISP_Init(pipe));
        }

        let thread = std::thread::Builder::new()
            .name(format!("isp{pipe}"))
            .spawn(move || unsafe { ffi::GK_API_ISP_Run(pipe) })
            .map_err(|e| Error::Io { what: "Starting the ISP thread".to_string(), message: e.to_string() })?;
        self.isp_thread = Some(thread);
        Ok(())
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    /// One pipe per device, with the same id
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
            mpi_log_err!(ffi::GK_API_VI_DisableChn(self.pipe_id, self.id), "Error disabling VI channel");
        }
    }
}

impl ViChannelInner {
    pub(crate) fn new(pipe_id: i32, channel_id: u8, width: u16, height: u16) -> Result<Self, Error> {
        if channel_id as u32 >= ffi::VI_MAX_PHY_CHN_NUM {
            return Err(Error::InvalidChannelId { id: channel_id });
        }
        let channel_id = channel_id as i32;
        let attr = channel_attr(width as u32, height as u32);
        unsafe {
            mpi_check!(ffi::GK_API_VI_SetChnAttr(pipe_id, channel_id, &attr as *const _));
            mpi_check!(ffi::GK_API_VI_EnableChn(pipe_id, channel_id));
        }
        Ok(Self { id: channel_id, pipe_id })
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    pub(crate) fn pipe_id(&self) -> i32 {
        self.pipe_id
    }

    pub(crate) fn get_frame(&self, timeout: Duration) -> Result<ViFrameInner, Error> {
        let mut frame = unsafe { zeroed::<ffi::VIDEO_FRAME_INFO_S>() };
        unsafe {
            mpi_check!(ffi::GK_API_VI_GetChnFrame(
                self.pipe_id, self.id, &mut frame as *mut _, timeout_ms(timeout)
            ));
        }
        ChannelFrame::map(frame, FrameSource::Vi { pipe: self.pipe_id, channel: self.id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imx335() -> SensorConfig {
        SensorConfig {
            driver: "/usr/lib/sensors/libsns_imx335ex.so".into(),
            object: "stSnsImx335Obj".into(),
            raw_bits: RawBits::Bits10,
            lanes: [0, 1, 2, 3],
            width: 1920,
            height: 1080,
            frame_rate: 55.0,
            bayer: Bayer::Rggb,
        }
    }

    #[test]
    fn attributes_match_majestic() {
        let sensor = imx335();
        let dev = dev_attr(&sensor);
        assert_eq!(dev.enIntfMode, ffi::VI_INTF_MODE_E_VI_MODE_MIPI);
        assert_eq!(dev.au32ComponentMask, [0xFFF0_0000, 0]);
        assert_eq!((dev.stSize.u32Width, dev.stSize.u32Height), (1920, 1080));
        assert_eq!(dev.stWDRAttr.u32CacheLine, 1080);
        let pipe = pipe_attr(&sensor);
        assert_eq!(pipe.enPixFmt, ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_RGB_BAYER_10BPP);
        assert_eq!(pipe.enBitWidth, ffi::DATA_BITWIDTH_E_DATA_BITWIDTH_10);
        assert_eq!(pipe.bNrEn, 0);
        let isp = isp_pub_attr(&sensor);
        assert_eq!((isp.stSnsSize.u32Width, isp.f32FrameRate, isp.enBayer), (1920, 55.0, ffi::ISP_BAYER_FORMAT_E_BAYER_RGGB));
        let lib = ae_lib(0);
        assert_eq!(unsafe { CStr::from_ptr(lib.acLibName.as_ptr()) }, c"ae_lib");
    }
}
