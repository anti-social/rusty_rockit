//! MIPI receiver and sensor clock/reset through `/dev/mipi` (OpenIPC's
//! open_mipi_rx driver, built from the vendored `mipi.h`).

use std::ffi::c_void;
use std::mem::{size_of, zeroed};

use goke_sys as ffi;

use crate::sensor::{RawBits, SensorConfig};
use crate::Error;

const DEVICE: &std::ffi::CStr = c"/dev/mipi";
/// MIPI receiver and sensor clock/reset source 0
const DEV_NO: u32 = 0;

/// `_IOW(MIPI_IOC_MAGIC, nr, T)`
const fn iow<T>(nr: u32) -> u32 {
    const IOC_WRITE: u32 = 1;
    (IOC_WRITE << 30) | ((size_of::<T>() as u32) << 16) | ((b'm' as u32) << 8) | nr
}

const SET_DEV_ATTR: u32 = iow::<ffi::combo_dev_attr_t>(0x01);
const RESET_SENSOR: u32 = iow::<ffi::sns_rst_source_t>(0x05);
const UNRESET_SENSOR: u32 = iow::<ffi::sns_rst_source_t>(0x06);
const RESET_MIPI: u32 = iow::<ffi::combo_dev_t>(0x07);
const UNRESET_MIPI: u32 = iow::<ffi::combo_dev_t>(0x08);
const SET_HS_MODE: u32 = iow::<ffi::lane_divide_mode_t>(0x0b);
const ENABLE_MIPI_CLOCK: u32 = iow::<ffi::combo_dev_t>(0x0c);
const DISABLE_MIPI_CLOCK: u32 = iow::<ffi::combo_dev_t>(0x0d);
const ENABLE_SENSOR_CLOCK: u32 = iow::<ffi::sns_clk_source_t>(0x10);
const DISABLE_SENSOR_CLOCK: u32 = iow::<ffi::sns_clk_source_t>(0x11);

struct Device(i32);

impl Device {
    fn open() -> Result<Self, Error> {
        let fd = unsafe { libc::open(DEVICE.as_ptr(), libc::O_RDWR) };
        if fd < 0 {
            return Err(io_error("Opening /dev/mipi"));
        }
        Ok(Self(fd))
    }

    fn ioctl<T>(&self, request: u32, arg: &T, what: &str) -> Result<(), Error> {
        let ret = unsafe { libc::ioctl(self.0, request as _, arg as *const T as *const c_void) };
        if ret < 0 {
            return Err(io_error(what));
        }
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

fn io_error(what: &str) -> Error {
    Error::Io { what: what.to_string(), message: std::io::Error::last_os_error().to_string() }
}

fn dev_attr(sensor: &SensorConfig) -> ffi::combo_dev_attr_t {
    let mut attr = unsafe { zeroed::<ffi::combo_dev_attr_t>() };
    attr.devno = DEV_NO;
    attr.input_mode = ffi::input_mode_t_INPUT_MODE_MIPI;
    attr.data_rate = ffi::mipi_data_rate_t_MIPI_DATA_RATE_X1;
    attr.img_rect = ffi::img_rect_t { x: 0, y: 0, width: sensor.width, height: sensor.height };
    let mipi = unsafe { &mut attr.__bindgen_anon_1.mipi_attr };
    mipi.input_data_type = match sensor.raw_bits {
        RawBits::Bits8 => ffi::data_type_t_DATA_TYPE_RAW_8BIT,
        RawBits::Bits10 => ffi::data_type_t_DATA_TYPE_RAW_10BIT,
        RawBits::Bits12 => ffi::data_type_t_DATA_TYPE_RAW_12BIT,
        RawBits::Bits14 => ffi::data_type_t_DATA_TYPE_RAW_14BIT,
        RawBits::Bits16 => ffi::data_type_t_DATA_TYPE_RAW_16BIT,
    };
    mipi.wdr_mode = ffi::mipi_wdr_mode_t_MIPI_WDR_MODE_NONE;
    mipi.lane_id = sensor.lanes;
    attr
}

/// Configures the MIPI receiver for the sensor and takes both out of reset,
/// the sequence of the SDK samples
pub(crate) fn start(sensor: &SensorConfig) -> Result<(), Error> {
    let device = Device::open()?;
    let lane_mode: ffi::lane_divide_mode_t = ffi::lane_divide_mode_t_LANE_DIVIDE_MODE_0;
    device.ioctl(SET_HS_MODE, &lane_mode, "Setting the MIPI lane mode")?;
    device.ioctl(ENABLE_MIPI_CLOCK, &DEV_NO, "Enabling the MIPI clock")?;
    device.ioctl(RESET_MIPI, &DEV_NO, "Resetting MIPI")?;
    device.ioctl(ENABLE_SENSOR_CLOCK, &DEV_NO, "Enabling the sensor clock")?;
    device.ioctl(RESET_SENSOR, &DEV_NO, "Resetting the sensor")?;
    device.ioctl(SET_DEV_ATTR, &dev_attr(sensor), "Configuring the MIPI receiver")?;
    device.ioctl(UNRESET_MIPI, &DEV_NO, "Taking MIPI out of reset")?;
    device.ioctl(UNRESET_SENSOR, &DEV_NO, "Taking the sensor out of reset")?;
    Ok(())
}

/// Puts the sensor and the receiver back into reset and stops their clocks
pub(crate) fn stop() {
    let result = Device::open().and_then(|device| {
        device.ioctl(RESET_SENSOR, &DEV_NO, "Resetting the sensor")?;
        device.ioctl(DISABLE_SENSOR_CLOCK, &DEV_NO, "Disabling the sensor clock")?;
        device.ioctl(RESET_MIPI, &DEV_NO, "Resetting MIPI")?;
        device.ioctl(DISABLE_MIPI_CLOCK, &DEV_NO, "Disabling the MIPI clock")
    });
    if let Err(e) = result {
        log::error!("Error stopping MIPI: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_numbers() {
        // _IOW('m', 1, combo_dev_attr_t) with the 136 bytes the driver expects
        assert_eq!(size_of::<ffi::combo_dev_attr_t>(), 136);
        assert_eq!(SET_DEV_ATTR, 0x4088_6d01);
        assert_eq!(RESET_MIPI, 0x4004_6d07);
    }
}
