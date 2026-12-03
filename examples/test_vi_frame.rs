use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use argh::FromArgs;
use rusty_rockit::{MpiConfig, RockitMpi};

#[cfg(feature = "openipc")]
mod common;

/// Capture frames from a camera channel and save the last one as raw NV12
#[derive(Debug, FromArgs)]
pub struct Args {
    /// camera id
    #[argh(option, short = 'c', default = "0")]
    camera_id: u8,
    /// width
    #[argh(option, short = 'w', default = "1920")]
    width: u16,
    /// height
    #[argh(option, short = 'h', default = "1080")]
    height: u16,
    /// number of frames to capture
    #[argh(option, short = 'n', default = "60")]
    frames: usize,
    #[cfg(feature = "openipc")]
    /// sensor profile, OpenIPC INI (Goke), e.g. /etc/sensors/imx335_fps.ini
    #[argh(option, short = 's')]
    sensor_config: Option<PathBuf>,
    /// output file
    #[argh(option, short = 'o', default = "PathBuf::from(\"frame.nv12\")")]
    output_file: PathBuf,
}

fn main() {
    env_logger::init();
    let args: Args = argh::from_env();
    let camera_id = args.camera_id.try_into().expect("Camera id");

    #[cfg(feature = "openipc")]
    let config = MpiConfig { sensor: common::load_sensor(args.sensor_config.as_deref()) };
    #[cfg(not(feature = "openipc"))]
    let config = MpiConfig::default();
    let mpi = RockitMpi::init_with_config(&config).expect("MPI init");
    let cam = mpi.camera(camera_id).expect("Camera");
    let pipe = cam.pipe();
    let channel = pipe.create_channel(0, args.width, args.height).expect("Camera channel");

    let start = Instant::now();
    let mut last = None;
    for i in 0..args.frames {
        let frame = channel.get_frame(Duration::from_millis(1000)).expect("Camera frame");
        if i == 0 {
            println!("First frame after {:?}: {}x{}", start.elapsed(), frame.width(), frame.height());
        }
        if i + 1 == args.frames {
            last = Some(frame.data().expect("Frame data").to_vec());
        }
    }
    let elapsed = start.elapsed();
    println!("{} frames in {elapsed:?}, {:.1} fps", args.frames, args.frames as f64 / elapsed.as_secs_f64());

    let data = last.expect("A frame");
    File::create(&args.output_file).and_then(|mut f| f.write_all(&data)).expect("Write frame");
    println!("Saved {} bytes to {}", data.len(), args.output_file.display());
}
