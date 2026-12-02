//! Helpers shared by the examples

use std::path::Path;

use rusty_rockit::sensor::SensorConfig;

/// The sensor of an OpenIPC profile (Goke), read from `path`
#[cfg(feature = "openipc")]
pub fn load_sensor(path: Option<&Path>) -> Option<SensorConfig> {
    let path = path?;
    let profile = std::fs::read_to_string(path).expect("Reading the sensor profile");
    Some(SensorConfig::from_openipc_ini(&profile).expect("Sensor profile"))
}

#[cfg(not(feature = "openipc"))]
pub fn load_sensor(path: Option<&Path>) -> Option<SensorConfig> {
    assert!(path.is_none(), "reading a sensor profile needs the `openipc` feature");
    None
}
