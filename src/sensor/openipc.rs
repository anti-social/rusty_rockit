//! OpenIPC sensor profiles (`/etc/sensors/*.ini`), the format majestic reads

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use super::{Bayer, RawBits, SensorConfig};
use crate::Error;

/// Where OpenIPC installs the sensor drivers
const SENSOR_LIB_DIR: &str = "/usr/lib/sensors";

fn config_error(reason: impl Into<String>) -> Error {
    Error::SensorConfig { reason: reason.into() }
}

/// The part of an OpenIPC sensor profile that is read, keys as OpenIPC
/// writes them
#[derive(Deserialize)]
struct Profile {
    sensor: SensorSection,
    #[serde(default)]
    mode: ModeSection,
    mipi: MipiSection,
    isp_image: IspImageSection,
    vi_dev: ViDevSection,
}

#[derive(Deserialize)]
struct SensorSection {
    #[serde(rename = "Sensor_type")]
    object: String,
    #[serde(rename = "Mode", default)]
    wdr_mode: Option<String>,
    #[serde(rename = "DllFile")]
    driver: PathBuf,
}

#[derive(Default, Deserialize)]
struct ModeSection {
    input_mode: Option<String>,
    raw_bitness: Option<RawBits>,
}

#[derive(Deserialize)]
struct MipiSection {
    #[serde(rename = "lane_id", deserialize_with = "lane_ids")]
    lanes: [i16; 4],
}

#[derive(Deserialize)]
struct IspImageSection {
    #[serde(rename = "Isp_FrameRate")]
    frame_rate: f32,
    #[serde(rename = "Isp_Bayer")]
    bayer: Bayer,
}

#[derive(Deserialize)]
struct ViDevSection {
    #[serde(rename = "DevRect_w")]
    width: u32,
    #[serde(rename = "DevRect_h")]
    height: u32,
}

/// `0|1|2|3|-1|-1|-1|-1|`: the ids of up to 8 lanes, -1 for unused. The
/// supported chips have 4.
fn lane_ids<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[i16; 4], D::Error> {
    use serde::de::Error as _;
    let text = String::deserialize(deserializer)?;
    let mut lanes = [-1; 4];
    let ids = text.split('|').map(str::trim).filter(|id| !id.is_empty());
    for (lane, id) in lanes.iter_mut().zip(ids) {
        *lane = id.parse().map_err(|_| D::Error::custom(format!("bad lane id {id:?}")))?;
    }
    Ok(lanes)
}

impl SensorConfig {
    /// Parses an OpenIPC sensor profile, the format majestic reads.
    ///
    /// Only the keys needed for a linear MIPI sensor are read, other modes
    /// are rejected. Without `[mode]` `raw_bitness`, the sensor is taken as
    /// 10-bit. `DevRect_x`/`DevRect_y` are ignored like majestic does:
    /// the MIPI and ISP windows start at 0,0. A driver given without a
    /// directory (`DllFile=libsns_imx335ex.so`) is taken from
    /// `/usr/lib/sensors`, where OpenIPC installs them.
    pub fn from_openipc_ini(text: &str) -> Result<Self, Error> {
        let profile: Profile = config::Config::builder()
            .add_source(config::File::from_str(text, config::FileFormat::Ini))
            .build()
            .and_then(config::Config::try_deserialize)
            .map_err(|e| config_error(e.to_string()))?;

        if let Some(mode) = profile.sensor.wdr_mode.filter(|mode| mode != "WDR_MODE_NONE") {
            return Err(config_error(format!("only linear mode is supported, not {mode}")));
        }
        if let Some(input) = profile.mode.input_mode.filter(|input| input != "INPUT_MODE_MIPI") {
            return Err(config_error(format!("only MIPI sensors are supported, not {input}")));
        }

        let driver = profile.sensor.driver;
        let driver = if driver.components().count() == 1 {
            Path::new(SENSOR_LIB_DIR).join(driver)
        } else {
            driver
        };

        Ok(Self {
            driver,
            object: profile.sensor.object,
            raw_bits: profile.mode.raw_bitness.unwrap_or(RawBits::Bits10),
            lanes: profile.mipi.lanes,
            width: profile.vi_dev.width,
            height: profile.vi_dev.height,
            frame_rate: profile.isp_image.frame_rate,
            bayer: profile.isp_image.bayer,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// /etc/sensors/imx335_fps.ini of OpenIPC 2.5.11
    const IMX335: &str = "\
[sensor]
Sensor_type=stSnsImx335Obj
Mode=WDR_MODE_NONE
DllFile=libsns_imx335ex.so
[mode]
input_mode=INPUT_MODE_MIPI
raw_bitness=10
[mipi]
lane_id = 0|1|2|3|-1|-1|-1|-1|          ;lane_id: -1 - disable
[isp_image]
Isp_FrameRate=55
Isp_Bayer=BAYER_RGGB
[vi_dev]
Input_mod=VI_MODE_MIPI
DevRect_w = 1920
DevRect_h = 1080
DevRect_x=200
DevRect_y=20
FullLinesStd=1375
";

    #[test]
    fn parses_openipc_profile() {
        let cfg = SensorConfig::from_openipc_ini(IMX335).unwrap();
        assert_eq!(cfg, SensorConfig {
            driver: PathBuf::from("/usr/lib/sensors/libsns_imx335ex.so"),
            object: "stSnsImx335Obj".to_string(),
            raw_bits: RawBits::Bits10,
            lanes: [0, 1, 2, 3],
            width: 1920,
            height: 1080,
            frame_rate: 55.0,
            bayer: Bayer::Rggb,
        });
    }

    #[test]
    fn rejects_unsupported_profiles() {
        let wdr = IMX335.replace("WDR_MODE_NONE", "WDR_MODE_2To1_LINE");
        assert!(SensorConfig::from_openipc_ini(&wdr).is_err());
        let no_lanes = IMX335.replace("lane_id", "lanes");
        assert!(matches!(
            SensorConfig::from_openipc_ini(&no_lanes),
            Err(Error::SensorConfig { reason }) if reason.contains("lane_id")
        ));
        let bad_lanes = IMX335.replace("0|1|2|3", "0|1|x|3");
        assert!(matches!(
            SensorConfig::from_openipc_ini(&bad_lanes),
            Err(Error::SensorConfig { reason }) if reason.contains("\"x\"")
        ));
        let bayer = IMX335.replace("BAYER_RGGB", "BAYER_XXXX");
        assert!(SensorConfig::from_openipc_ini(&bayer).is_err());
        let bits = IMX335.replace("raw_bitness=10", "raw_bitness=11");
        assert!(matches!(
            SensorConfig::from_openipc_ini(&bits),
            Err(Error::SensorConfig { reason }) if reason.contains("raw bit depth 11")
        ));
    }

    #[test]
    fn parses_all_raw_bit_depths() {
        for bits in [8, 10, 12, 14, 16] {
            let profile = IMX335.replace("raw_bitness=10", &format!("raw_bitness={bits}"));
            let cfg = SensorConfig::from_openipc_ini(&profile).unwrap();
            assert_eq!(cfg.raw_bits.bits(), bits);
        }
    }

    #[test]
    fn mode_section_is_optional() {
        let start = IMX335.find("[mode]").unwrap();
        let end = IMX335.find("[mipi]").unwrap();
        let profile = format!("{}{}", &IMX335[..start], &IMX335[end..]);
        assert_eq!(SensorConfig::from_openipc_ini(&profile).unwrap().raw_bits, RawBits::Bits10);
    }
}
