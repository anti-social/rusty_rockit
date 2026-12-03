use core::time::Duration;

use argh::{FromArgValue, FromArgs};
use rusty_rockit::{MpiConfig, PixelFormat, RockitMpi};
use rusty_rockit::vpss::{FrameRateControl, VpssChannelConfig, VpssGroupConfig};

#[cfg(feature = "openipc")]
mod common;

/// Send a gray frame from memory through VPSS and read it back
#[derive(Debug, FromArgs)]
pub struct Args {
    /// pixel format of the input and output frames
    #[argh(option, short = 'f', default = "Format::Rgb24")]
    format: Format,
    /// output width
    #[argh(option, short = 'w', default = "1920")]
    width: u16,
    /// output height
    #[argh(option, short = 'h', default = "1080")]
    height: u16,
    #[cfg(feature = "openipc")]
    /// sensor profile, OpenIPC INI (Goke): VPSS writes into the common pool
    /// sized for the sensor
    #[argh(option, short = 's')]
    sensor_config: Option<std::path::PathBuf>,
}

#[derive(Debug, FromArgValue)]
enum Format {
    Nv12,
    Rgb24,
}

fn main() {
    env_logger::init();

    run().expect("Run");
}

fn run() -> Result<(), rusty_rockit::Error>{
    let args: Args = argh::from_env();
    #[cfg(feature = "openipc")]
    let config = MpiConfig { sensor: common::load_sensor(args.sensor_config.as_deref()) };
    #[cfg(not(feature = "openipc"))]
    let config = MpiConfig::default();
    let mpi = RockitMpi::init_with_config(&config)?;

    let pixel_format = match args.format {
        Format::Nv12 => PixelFormat::Nv12,
        Format::Rgb24 => PixelFormat::Rgb24,
    };
    let width = 1920;
    let height = 1080;

    let vpss_config = VpssGroupConfig {
        pixel_format,
        max_width: width,
        max_height: height,
        frame_rate: FrameRateControl {
            src: 30,
            dst: 30,
        },
    };
    let vpss_group = mpi.vpss_group(&vpss_config)?;
    let vpss_channel_config = VpssChannelConfig {
        pixel_format,
        width: args.width,
        height: args.height,
        frame_rate: FrameRateControl {
            src: 30,
            dst: 30,
        },
        mirror: false,
        flip: false,
        queue_size: 1,
        frame_buffer_count: 2,
    };
    let vpss_group = vpss_group.start()?;
    let vpss_channel = vpss_group.channel(&vpss_channel_config)?;
    let vpss_channel = vpss_channel.enable()?;

    let bytes_per_pixel = vpss_config.pixel_format.bytes_per_pixel();
    let input_buffer_size = (bytes_per_pixel * width as u32 * height as u32).ceil();
    println!(">>> Input buffer size: {input_buffer_size}");
    let pool = mpi.pool(input_buffer_size)?;
    let mut buffer = pool.get_buffer(input_buffer_size)?;
    let buf_data = buffer.data_mut()?;
    buf_data.fill(128);

    let mut input_frame = buffer.new_frame(pixel_format, width, height);
    println!(">>> Sending frame");
    vpss_group.send_frame(0, &mut input_frame, Duration::from_millis(100))?;

    println!(">>> Getting frame");
    let output_frame = vpss_channel.get_frame(Duration::from_millis(100))?;
    let frame_data = output_frame.data()?;
    println!(
        ">>> Frame {}x{}, data len: {}, all gray: {}",
        output_frame.width(), output_frame.height(), frame_data.len(),
        frame_data.iter().all(|&b| b == 128),
    );

    Ok(())
}
