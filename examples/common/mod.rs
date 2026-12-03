//! Helpers shared by the examples, with the `openipc` feature

use std::path::Path;

use rusty_rockit::sensor::SensorConfig;

/// The sensor of an OpenIPC profile (Goke), read from `path`
pub fn load_sensor(path: Option<&Path>) -> Option<SensorConfig> {
    let path = path?;
    let profile = std::fs::read_to_string(path).expect("Reading the sensor profile");
    Some(SensorConfig::from_openipc_ini(&profile).expect("Sensor profile"))
}
