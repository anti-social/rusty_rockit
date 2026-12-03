use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use argh::FromArgs;
use rusty_rockit::venc::{Codec, H264Profile, H26xRateControl, StreamFrame, VencConfig};
use rusty_rockit::vpss::{FrameRateControl, VpssChannelConfig, VpssGroupConfig};
use rusty_rockit::{MpiConfig, PixelFormat, RockitMpi};

#[cfg(feature = "openipc")]
mod common;

/// Scale camera frames with VPSS: channel 0 is read with get_frame and its
/// last frame saved as raw NV12, channel 1 is optionally encoded to H.264
#[derive(Debug, FromArgs)]
pub struct Args {
    /// camera id
    #[argh(option, short = 'c', default = "0")]
    camera_id: u8,
    /// camera width
    #[argh(option, default = "1920")]
    camera_width: u16,
    /// camera height
    #[argh(option, default = "1080")]
    camera_height: u16,
    /// width of the VPSS channels
    #[argh(option, short = 'w', default = "640")]
    width: u16,
    /// height of the VPSS channels
    #[argh(option, short = 'h', default = "360")]
    height: u16,
    /// mirror the frames
    #[argh(switch)]
    mirror: bool,
    /// flip the frames
    #[argh(switch)]
    flip: bool,
    /// number of frames
    #[argh(option, short = 'n', default = "60")]
    frames: usize,
    #[cfg(feature = "openipc")]
    /// sensor profile, OpenIPC INI (Goke), e.g. /etc/sensors/imx335_fps.ini
    #[argh(option, short = 's')]
    sensor_config: Option<PathBuf>,
    /// output file of the last channel 0 frame
    #[argh(option, short = 'o', default = "PathBuf::from(\"vpss.nv12\")")]
    output_file: PathBuf,
    /// encode channel 1 to this H.264 file
    #[argh(option, short = 'e')]
    encode: Option<PathBuf>,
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
    let cam = mpi.camera(camera_id).expect("Camera").into_owned();
    let pipe = cam.pipe();
    let camera_channel = pipe.create_channel(0, args.camera_width, args.camera_height)
        .expect("Camera channel");

    let frame_rate = FrameRateControl { src: 30, dst: 30 };
    let group = mpi.vpss_group(&VpssGroupConfig {
        pixel_format: PixelFormat::Nv12,
        max_width: args.camera_width,
        max_height: args.camera_height,
        frame_rate,
    })
        .expect("VPSS group")
        .into_owned();
    let channel_config = VpssChannelConfig {
        pixel_format: PixelFormat::Nv12,
        width: args.width,
        height: args.height,
        frame_rate,
        mirror: args.mirror,
        flip: args.flip,
        queue_size: 2,
        frame_buffer_count: 4,
    };
    let channel = group.channel(&channel_config).expect("VPSS channel 0")
        .enable().expect("VPSS channel 0 enable");

    let encoder = args.encode.as_ref().map(|path| {
        let channel = group.channel(&VpssChannelConfig { queue_size: 0, ..channel_config })
            .expect("VPSS channel 1")
            .enable()
            .expect("VPSS channel 1 enable");
        let venc = mpi.venc_channel(&VencConfig {
            pixel_format: PixelFormat::Nv12,
            width: args.width,
            height: args.height,
            codec: Codec::H264 {
                rate_control: H26xRateControl::Cbr { gop: 30, framerate: 30, bitrate_kbps: 1024 },
                profile: H264Profile::High,
            },
            buf_count: 2,
            ref_buf_share: false,
        })
            .expect("Encoder channel")
            .into_owned()
            .start()
            .expect("Encoder start");
        (channel, venc, File::create(path).expect("Create the H.264 file"))
    });
    let group = group.start().expect("VPSS group start");
    let _vi_bind = group.bind_vi(&camera_channel).expect("Bind VI to VPSS");
    let mut encoder = encoder.as_ref().map(|(channel, venc, file)| {
        (venc.bind_vpss(channel).expect("Bind VPSS to VENC"), file, StreamFrame::new())
    });

    let start = Instant::now();
    let mut last = None;
    let mut encoded = 0;
    for i in 0..args.frames {
        let frame = channel.get_frame(Duration::from_millis(1000)).expect("VPSS frame");
        if i == 0 {
            println!("First frame after {:?}: {}x{}", start.elapsed(), frame.width(), frame.height());
        }
        if i + 1 == args.frames {
            last = Some(frame.data().expect("Frame data").to_vec());
        }
        if let Some((bind, mut file, stream_frame)) = encoder.as_mut().map(|(b, f, s)| (b, *f, s)) {
            let stream = bind.get_stream(stream_frame, Duration::from_millis(1000)).expect("Stream");
            let data = stream.data().expect("Stream data");
            file.write_all(data).expect("Write the H.264 file");
            encoded += data.len();
        }
    }
    let elapsed = start.elapsed();
    println!("{} frames in {elapsed:?}, {:.1} fps", args.frames, args.frames as f64 / elapsed.as_secs_f64());
    if encoder.is_some() {
        println!("Encoded {encoded} bytes");
    }

    let data = last.expect("A frame");
    File::create(&args.output_file).and_then(|mut f| f.write_all(&data)).expect("Write frame");
    println!("Saved {} bytes to {}", data.len(), args.output_file.display());
}
