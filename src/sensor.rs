//! The camera sensor, which the application brings up on Goke. Only built
//! with the `goke` backend: on Rockchip the kernel sets up the sensor from the
//! device tree, there's nothing to configure.
//!
//! A [`SensorConfig`] can be built directly, or, with the `openipc` feature,
//! parsed from an OpenIPC sensor profile (`/etc/sensors/*.ini`) with
//! `SensorConfig::from_openipc_ini`. Reading the profile, and choosing which
//! one, is up to the application.

use std::path::PathBuf;

use crate::Error;

#[cfg(feature = "openipc")]
mod openipc;

/// Bits per raw pixel, the depths the SDK defines. Whether the chip takes
/// one is checked when the camera is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "openipc", derive(serde::Deserialize), serde(try_from = "u32"))]
pub enum RawBits {
    Bits8,
    Bits10,
    Bits12,
    Bits14,
    Bits16,
}

impl RawBits {
    pub fn bits(self) -> u32 {
        match self {
            Self::Bits8 => 8,
            Self::Bits10 => 10,
            Self::Bits12 => 12,
            Self::Bits14 => 14,
            Self::Bits16 => 16,
        }
    }
}

impl TryFrom<u32> for RawBits {
    type Error = Error;

    fn try_from(bits: u32) -> Result<Self, Error> {
        match bits {
            8 => Ok(Self::Bits8),
            10 => Ok(Self::Bits10),
            12 => Ok(Self::Bits12),
            14 => Ok(Self::Bits14),
            16 => Ok(Self::Bits16),
            _ => Err(Error::SensorConfig { reason: format!("unsupported raw bit depth {bits}") }),
        }
    }
}

/// The color filter order of the sensor's first two rows
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "openipc", derive(serde::Deserialize))]
pub enum Bayer {
    #[cfg_attr(feature = "openipc", serde(rename = "BAYER_RGGB"))]
    Rggb,
    #[cfg_attr(feature = "openipc", serde(rename = "BAYER_GRBG"))]
    Grbg,
    #[cfg_attr(feature = "openipc", serde(rename = "BAYER_GBRG"))]
    Gbrg,
    #[cfg_attr(feature = "openipc", serde(rename = "BAYER_BGGR"))]
    Bggr,
}

/// A linear-mode MIPI sensor
#[derive(Clone, Debug, PartialEq)]
pub struct SensorConfig {
    /// The sensor driver library, e.g. `/usr/lib/sensors/libsns_imx335ex.so`
    pub driver: PathBuf,
    /// The `ISP_SNS_OBJ_S` the driver exports, e.g. `stSnsImx335Obj`
    pub object: String,
    pub raw_bits: RawBits,
    /// MIPI lane ids, -1 for unused
    pub lanes: [i16; 4],
    pub width: u32,
    pub height: u32,
    pub frame_rate: f32,
    pub bayer: Bayer,
}
