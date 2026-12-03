# rusty-rockit

Safe Rust bindings to the media processing (MPI) libraries of IP camera SoCs:
memory buffer pools, camera input (VI), scaling and conversion (VPSS) and H.264/HEVC
encoding (VENC). One API, two backends:

| Backend | SoCs | Cargo features | Rust target |
|---|---|---|---|
| Rockchip Rockit | RV1103, RV1106 | `rockit`, `aiq` (ISP control with rkaiq) | `armv7-unknown-linux-gnueabihf` |
| Goke | GK7205V200, GK7205V300 (OpenIPC) | `goke`, `openipc` (sensor profiles) | `armv7-unknown-linux-musleabi` |

Exactly one backend has to be enabled, there is no default.

The examples are built with [cross](https://github.com/cross-rs/cross):

``` sh
cargo install cross
```

## Rockchip RV1103/RV1106

``` sh
make examples
# or
cross build --release --examples --features aiq --target armv7-unknown-linux-gnueabihf
```

The vendor libraries in `rockit-sys/vendor` are built for uClibc, so the examples are
linked with Rockchip's uClibc toolchain (see `Containerfile.armv7-unknown-linux-gnueabihf`)
and run on a uClibc root filesystem such as the Luckfox Pico SDK's.

> [!NOTE]
> There are plans to migrate the Rockchip backend to glibc, so the examples also run
> on glibc-based firmware such as OpenIPC's RV1103/RV1106 images.

Copy an example to the board, run it and play the saved stream:

``` sh
scp target/armv7-unknown-linux-gnueabihf/release/examples/test_camera_encoder root@<ip-addr>:/root/
ssh root@<ip-addr> ./test_camera_encoder

scp root@<ip-addr>:/root/test-stream.h264 ./test-stream.h264
ffplay -vf "setpts=1.0*N/FRAME_RATE/TB" test-stream.h264
```

The kernel sets up the sensor from the device tree, so there is nothing to configure:
`RockitMpi::init()` is enough.

## Goke GK7205V200/V300 (OpenIPC)

``` sh
make goke-examples
# or
cross build --release --examples --features openipc --target armv7-unknown-linux-musleabi
```

The program links against the vendor libraries in `goke-sys/vendor`; OpenIPC
installs the same libraries in `/usr/lib`. They are built for uClibc while OpenIPC
runs musl, and `goke-sys` provides the few uClibc symbols they need.

Only one process can use the MPI, so stop majestic first. Copy the example with
`scp -O` (OpenIPC's dropbear has no SFTP) and pass the sensor profile of the camera:

``` sh
scp -O target/armv7-unknown-linux-musleabi/release/examples/test_vi_vpss root@<ip-addr>:/tmp/
ssh root@<ip-addr>
/etc/init.d/S95majestic stop
/tmp/test_vi_vpss -s /etc/sensors/imx335_fps.ini -e /tmp/vpss.h264
```

### Sensor

On Goke the application brings the sensor up: it loads the sensor driver library,
configures the MIPI receiver and starts the ISP. So the backend needs a
`SensorConfig`, which also sizes the buffer pools that VI and VPSS use. It can be
written out or, with the `openipc` feature, parsed from an OpenIPC sensor profile
(`/etc/sensors/*.ini`):

``` rust
let profile = std::fs::read_to_string("/etc/sensors/imx335_fps.ini")?;
let sensor = SensorConfig::from_openipc_ini(&profile)?;
let mpi = RockitMpi::init_with_config(&MpiConfig { sensor: Some(sensor) })?;
```

Without a sensor, VENC and memory buffers still work, but there is no camera and no
VPSS. `SensorConfig` and `MpiConfig::sensor` only exist with the `goke` backend.

### Differences from Rockit

- VPSS supports only NV12, and channel 0 can't scale: it outputs at the group size.
  `VpssGroup::channel` picks channel 1 or 2 for a scaled output.
- VPSS output buffers come from the common pool reserved at init, enough for two
  channels.

## Camera usage

A camera is a VI device with a single pipe, which has the same id as the device, so
`Camera::pipe()` takes no arguments. Channels are created on that pipe:

``` rust
let mpi = RockitMpi::init()?;
let cam = mpi.camera(CameraId::Zero)?;
let pipe = cam.pipe();                                // pipe id == camera id
let vi_channel = pipe.create_channel(0, 1920, 1080)?; // channel id < VI_MAX_CHN_NUM

// Read raw NV12 frames directly...
let frame = vi_channel.get_frame(timeout)?;

// ...or bind the channel to an encoder (started VENC channel)
let bind = venc.bind_vi(&vi_channel)?;
let stream = bind.get_stream(&mut stream_frame, timeout)?;
```

VI feeds a whole VPSS group, so the group is bound and frames are read from its
channels:

``` rust
let group = mpi.vpss_group(&group_cfg)?.start()?;
let small = group.channel(&channel_cfg)?.enable()?;
let _vi_vpss = group.bind_vi(&vi_channel)?;
let frame = small.get_frame(timeout)?;
```

A VPSS channel can in turn feed an encoder with `venc.bind_vpss(&small)`. Binds are
undone when dropped. `mpi.camera(id)?.into_owned()` and the other `into_owned()`
variants return `Rc`-based handles without lifetimes, as used by `CameraEncoder`.

## Building on x86_64

On non-ARM targets `rockit-sys` statically links a fake Rockit library from the
`rockit-stub` crate instead of the vendored ARM libraries, so crates depending on
`rusty-rockit` build and run on a host without extra steps. The fake implements the
subset of the Rockit MPI and rkaiq API used by this crate: memory buffers live on
the heap, VI channels produce a test pattern, VPSS converts/scales frames and VENC
replays pre-encoded clips.

``` sh
cargo build --examples --features aiq
cargo run --example test_simple_encoder --features aiq -- -o /tmp/out.h264
cargo test --workspace --features rusty-rockit/aiq
```

or `make host` / `make host-test`. Set `ROCKIT_STUB_VI_FPS` to change the fake
camera frame rate (`0` disables pacing).

There is no fake Goke library: on the host `goke-sys` only generates the bindings,
so the Goke backend's unit tests run, but nothing that calls into the MPI links:

``` sh
cargo test -p rusty-rockit --features openipc --lib
```

The bindings are generated with bindgen, which needs libclang on the host.

### Fake encoder output

VENC channels return one frame of an embedded 2 second `testsrc2` clip per input
frame and loop it, so the output is a real, playable H.264/HEVC stream. Clips exist
for 1280x720 and 1920x1080 in both codecs; other sizes get the closest clip, which
keeps its own resolution. The configured GOP and bitrate are ignored: the clips have
an IDR with parameter sets every 30 frames. The image doesn't follow the VENC input.

- `ROCKIT_STUB_H264_CLIP=<file>` / `ROCKIT_STUB_HEVC_CLIP=<file>` replay an Annex-B
  file instead, e.g. a recording from the real camera. It must start with an IDR,
  have no B-frames and should repeat the parameter sets before every IDR.
- `ROCKIT_STUB_VENC_SOURCE=synthetic` switches to small non-decodable packets
  derived from the input frames with an IDR every configured GOP (used by the tests).
- The clips are generated by `rockit-stub/clips/generate.sh` and embedded with the
  default `clips` feature of `rockit-stub` (about 1.6 MB). `cargo build -p rockit-stub`
  also produces a standalone `librockit.so` for use outside of Rust.
