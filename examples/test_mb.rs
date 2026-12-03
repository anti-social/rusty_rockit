use argh::FromArgs;
use rusty_rockit::{PixelFormat, RockitMpi};

/// Initialize the MPI, allocate a frame buffer from a memory buffer pool,
/// write a test pattern and read it back
#[derive(Debug, FromArgs)]
pub struct Args {
    /// width
    #[argh(option, short = 'w', default = "1920")]
    width: u16,
    /// height
    #[argh(option, short = 'h', default = "1080")]
    height: u16,
    /// number of buffers to get and release in turn
    #[argh(option, short = 'n', default = "3")]
    count: u32,
}

fn main() {
    env_logger::init();
    let args: Args = argh::from_env();

    let mpi = RockitMpi::init().expect("MPI init");
    let format = PixelFormat::Nv12;
    let size = (format.bytes_per_pixel() * args.width as u32 * args.height as u32).ceil();
    let pool = mpi.pool(size).expect("Memory buffer pool");
    println!("Pool {} with a buffer of {size} bytes", pool.id());

    for i in 0..args.count {
        let mut buf = pool.get_buffer(size).expect("Memory buffer");
        let data = buf.data_mut().expect("Buffer data");
        for (n, byte) in data.iter_mut().enumerate() {
            *byte = (n as u32).wrapping_mul(31).wrapping_add(i) as u8;
        }
        let data = buf.data().expect("Buffer data");
        let mismatch = data.iter().enumerate()
            .find(|(n, byte)| **byte != (*n as u32).wrapping_mul(31).wrapping_add(i) as u8);
        if let Some((n, byte)) = mismatch {
            panic!("Buffer {i}: byte {n} reads back as {byte:#x}");
        }
        let _frame = buf.new_frame(format, args.width, args.height);
        println!("Buffer {i}: {} bytes written and verified", data.len());
    }
    println!("Done");
}
