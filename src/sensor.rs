//! The camera sensor, for backends that bring it up themselves (Goke). Rockit
//! finds its sensor through V4L2 and ignores it.
//!
//! A [`SensorConfig`] can be built directly, or, with the `openipc` feature,
//! parsed from an OpenIPC sensor profile (`/etc/sensors/*.ini`) with
//! `SensorConfig::from_openipc_ini`. Reading the profile, and choosing which
//! one, is up to the application.

use std::path::PathBuf;

#[cfg(feature = "openipc")]
mod openipc;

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
    /// Bits per raw pixel: 8, 10 or 12
    pub raw_bits: u32,
    /// MIPI lane ids, -1 for unused
    pub lanes: [i16; 4],
    pub width: u32,
    pub height: u32,
    pub frame_rate: f32,
    pub bayer: Bayer,
}
