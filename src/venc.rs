use std::cmp::min;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Duration;

use crate::backend::Endpoint;
use crate::backend::venc::{StreamBuffer, VencChannelInner, VencStreamInner};
use crate::vpss::VpssChannelOwned;
use crate::{AcquiredResource, ChannelBind, PixelFormat};
use crate::mb::{MbFrame, MbFrameOwned};
use crate::{Error, RockitMpi};
use crate::vi::{CameraInner, ViChannel, ViChannelInner, ViChannelOwned};
use crate::vpss::{self, VpssChannel, VpssChannelInner, VpssGroupInner};
use crate::util::align2;

pub mod state {
    pub struct Initialized;
    impl Initialized {
        #[cfg_attr(not(feature = "rockit"), allow(dead_code))] // Not used by the goke placeholders
        pub(crate) const VALUE: u8 = 0;
    }

    pub struct Started;
    impl Started {
        #[cfg_attr(not(feature = "rockit"), allow(dead_code))] // Not used by the goke placeholders
        pub(crate) const VALUE: u8 = 1;
    }
}

#[derive(Clone, Debug)]
pub struct VencConfig {
    pub pixel_format: PixelFormat,
    pub width: u16,
    pub height: u16,
    pub codec: Codec,
    pub buf_count: u8,
    /// Share a reference frame buffer with a reconstructed frame,
    /// it saves about one frame of CMA memory
    pub ref_buf_share: bool,
}

impl VencConfig {
    pub fn calc_frame_buffer_size(&self) -> u32 {
        let bytes_per_pixel = self.pixel_format.bytes_per_pixel();
        (bytes_per_pixel * align2(self.width as u32) * align2(self.height as u32)).ceil()
    }
    
    #[cfg_attr(not(feature = "rockit"), allow(dead_code))] // Not used by the goke placeholders
    pub(crate) fn calc_buffer_size(&self) -> u32 {
        min(
            self.codec.max_bitrate() / 8 / self.codec.framerate() as u32
                * self.codec.gop() as u32 * 2,
            self.calc_frame_buffer_size()
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Codec {
    H264 {
        rate_control: H26xRateControl,
        profile: H264Profile,
    },
    Hevc {
        rate_control: H26xRateControl,
        profile: HevcProfile,
    },
    // TODO: Mjpeg
}

impl Codec {
    pub fn framerate(&self) -> u8 {
        match self {
            Self::H264 { rate_control: H26xRateControl::Cbr { framerate, .. }, .. } => {
                *framerate
            }
            Self::H264 { rate_control: H26xRateControl::Vbr { framerate, .. }, .. } => {
                *framerate
            }
            Self::H264 { rate_control: H26xRateControl::Avbr { framerate, .. }, .. } => {
                *framerate
            }
            Self::Hevc { rate_control: H26xRateControl::Cbr { framerate, .. }, .. } => {
                *framerate
            }
            Self::Hevc { rate_control: H26xRateControl::Vbr { framerate, .. }, .. } => {
                *framerate
            }
            Self::Hevc { rate_control: H26xRateControl::Avbr { framerate, .. }, .. } => {
                *framerate
            }
        }
    }

    pub fn max_bitrate(&self) -> u32 {
        let bitrate_kbps = match self {
            Self::H264 { rate_control: H26xRateControl::Cbr { bitrate_kbps, .. }, .. } => {
                *bitrate_kbps
            }
            Self::H264 { rate_control: H26xRateControl::Vbr { max_bitrate_kbps, .. }, .. } => {
                *max_bitrate_kbps
            }
            Self::H264 { rate_control: H26xRateControl::Avbr { max_bitrate_kbps, .. }, .. } => {
                *max_bitrate_kbps
            }
            Self::Hevc { rate_control: H26xRateControl::Cbr { bitrate_kbps, .. }, .. } => {
                *bitrate_kbps
            }
            Self::Hevc { rate_control: H26xRateControl::Vbr { max_bitrate_kbps, .. }, .. } => {
                *max_bitrate_kbps
            }
            Self::Hevc { rate_control: H26xRateControl::Avbr { max_bitrate_kbps, .. }, .. } => {
                *max_bitrate_kbps
            }
        };
        bitrate_kbps * 1024
    }

    pub fn gop(&self) -> u16 {
        match self {
            Self::H264 { rate_control: H26xRateControl::Cbr { gop, .. }, .. } => {
                *gop
            }
            Self::H264 { rate_control: H26xRateControl::Vbr { gop, .. }, .. } => {
                *gop
            }
            Self::H264 { rate_control: H26xRateControl::Avbr { gop, .. }, .. } => {
                *gop
            }
            Self::Hevc { rate_control: H26xRateControl::Cbr { gop, .. }, .. } => {
                *gop
            }
            Self::Hevc { rate_control: H26xRateControl::Vbr { gop, .. }, .. } => {
                *gop
            }
            Self::Hevc { rate_control: H26xRateControl::Avbr { gop, .. }, .. } => {
                *gop
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum H26xRateControl {
    Cbr {
        gop: u16,
        framerate: u8,
        bitrate_kbps: u32,
    },
    Vbr {
        gop: u16,
        framerate: u8,
        bitrate_kbps: u32,
        max_bitrate_kbps: u32,
        min_bitrate_kbps: u32,
    },
    Avbr {
        gop: u16,
        framerate: u8,
        bitrate_kbps: u32,
        max_bitrate_kbps: u32,
        min_bitrate_kbps: u32,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum H264Profile {
    Baseline,
    Main,
    High,
}

#[derive(Clone, Copy, Debug)]
pub enum HevcProfile {
    Main,
    Main10,
}

/// Binds a VI channel or a VPSS channel to the encoder channel
fn bind(channel: &VencChannelInner, src: Endpoint) -> Result<ChannelBind, Error> {
    ChannelBind::new(src, Endpoint::Venc { channel: channel.id() })
}

pub struct VencChannel<'a, S> {
    inner: VencChannelInner,
    _mpi: &'a RockitMpi,
    _marker: PhantomData<S>,
}

impl<'a, S> VencChannel<'a, S> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }
}

impl<'a> VencChannel<'a, state::Initialized> {
    pub fn new(
        mpi: &'a RockitMpi, channel_id: i32, cfg: &VencConfig
    ) -> Result<VencChannel<'a, state::Initialized>, Error> {
        let resource = mpi.venc_channels.acqure_specific(channel_id as usize)?;
        Self::with_resource(mpi, resource, cfg)
    }

    pub(crate) fn with_resource(
        mpi: &'a RockitMpi, resource: AcquiredResource, cfg: &VencConfig
    ) -> Result<VencChannel<'a, state::Initialized>, Error> {
        VencChannelInner::new(resource, cfg)
            .map(|inner| Self { inner, _mpi: mpi, _marker: PhantomData })
    }

    pub fn start(self) -> Result<VencChannel<'a, state::Started>, Error> {
        self.inner.start()?;
        Ok(VencChannel {
            inner: self.inner,
            _mpi: self._mpi,
            _marker: PhantomData,
        })
    }

    pub fn into_owned(self) -> VencChannelOwned<state::Initialized> {
        VencChannelOwned {
            inner: Rc::new(self.inner),
            _mpi: self._mpi.clone(),
            _marker: self._marker,
        }
    }
}

impl<'a> VencChannel<'a, state::Started> {
    pub fn bind_vi<'b>(&'a self, vi_channel: &'b ViChannel) -> Result<ViVencBind<'a, 'b>, Error> {
        bind(&self.inner, Endpoint::Vi { pipe: vi_channel.pipe_id(), channel: vi_channel.id() })
            .map(|inner| ViVencBind {
                _inner: inner,
                venc_channel: self,
                _vi_channel: vi_channel,
            })
    }

    pub fn bind_vpss<'b>(
        &'a self, vpss_channel: &'b VpssChannel<'b, vpss::channel_state::Enabled>
    ) -> Result<VpssVencBind<'a, 'b>, Error> {
        bind(&self.inner, Endpoint::Vpss { group: vpss_channel.group_id(), channel: vpss_channel.id() })
            .map(|inner| VpssVencBind {
                _inner: inner,
                venc_channel: self,
                vpss_channel,
            })
    }

    pub fn send_frame(&self, frame: &mut MbFrame, timeout: Duration) -> Result<(), Error> {
        self.inner.send_frame(&frame.inner, timeout)
    }

    pub fn get_stream<'b>(
        &'a self,
        frame: &'b mut StreamFrame,
        timeout: Duration,
    ) -> Result<VencStream<'a, 'b>, Error> {
        self.inner.get_stream(&mut frame.buffer, timeout)
            .map(|inner| VencStream { _channel: self, inner })
    }

    pub fn stop(self) -> Result<VencChannel<'a, state::Initialized>, Error> {
        self.inner.stop()?;
        Ok(VencChannel {
            inner: self.inner,
            _mpi: self._mpi,
            _marker: PhantomData,
        })
    }
}

pub struct VencChannelOwned<S> {
    inner: Rc<VencChannelInner>,
    _mpi: RockitMpi,
    _marker: PhantomData<S>,
}

impl<S> VencChannelOwned<S> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }
}

impl VencChannelOwned<state::Initialized> {
    pub fn start(self) -> Result<VencChannelOwned<state::Started>, Error> {
        self.inner.start()?;
        Ok(VencChannelOwned {
            _mpi: self._mpi.clone(),
            inner: self.inner,
            _marker: PhantomData,
        })
    }
}

impl VencChannelOwned<state::Started> {
    pub fn bind_vi(&self, vi_channel: &ViChannelOwned) -> Result<ViVencBindOwned, Error> {
        bind(&self.inner, Endpoint::Vi { pipe: vi_channel.pipe_id(), channel: vi_channel.id() })
            .map(|inner| ViVencBindOwned {
                _inner: Rc::new(inner),
                venc_channel: Rc::clone(&self.inner),
                _vi_channel: Rc::clone(&vi_channel.inner),
                _camera: Rc::clone(&vi_channel.camera),
                _mpi: self._mpi.clone(),
            })
    }

    pub fn bind_vpss(
        &self, vpss_channel: &VpssChannelOwned<vpss::channel_state::Enabled>
    ) -> Result<VpssVencBindOwned, Error> {
        bind(&self.inner, Endpoint::Vpss { group: vpss_channel.group_id(), channel: vpss_channel.id() })
            .map(|inner| VpssVencBindOwned {
                _inner: Rc::new(inner),
                venc_channel: Rc::clone(&self.inner),
                _vpss_channel: Rc::clone(&vpss_channel.inner),
                vpss_group: Rc::clone(&vpss_channel.group),
                _mpi: self._mpi.clone(),
            })
    }

    pub fn send_frame(&self, frame: &mut MbFrameOwned, timeout: Duration) -> Result<(), Error> {
        self.inner.send_frame(&frame.inner, timeout)
    }

    pub fn get_stream<'a>(
        &self,
        frame: &'a mut StreamFrame,
        timeout: Duration,
    ) -> Result<VencStreamOwned<'a>, Error> {
        self.inner.get_stream(&mut frame.buffer, timeout)
            .map(|inner| VencStreamOwned {
                inner,
                _channel: Rc::clone(&self.inner),
                _mpi: self._mpi.clone(),
            })
    }
}

pub struct ViVencBindOwned {
    _inner: Rc<ChannelBind>,
    venc_channel: Rc<VencChannelInner>,
    _vi_channel: Rc<ViChannelInner>,
    _camera: Rc<CameraInner>,
    _mpi: RockitMpi,
}

impl ViVencBindOwned {
    pub fn get_stream<'a>(
        &self, frame: &'a mut StreamFrame, timeout: Duration
    ) -> Result<VencStreamOwned<'a>, Error> {
        self.venc_channel.get_stream(&mut frame.buffer, timeout)
            .map(|inner| VencStreamOwned {
                _mpi: self._mpi.clone(),
                _channel: Rc::clone(&self.venc_channel),
                inner,                
            })
    }
}

pub struct VpssVencBindOwned {
    _inner: Rc<ChannelBind>,
    venc_channel: Rc<VencChannelInner>,
    _vpss_channel: Rc<VpssChannelInner>,
    vpss_group: Rc<VpssGroupInner>,
    _mpi: RockitMpi,
}

impl VpssVencBindOwned {
    pub fn send_frame(
        &self, pipe_id: u8, frame: &mut MbFrameOwned, timeout: Duration
    ) -> Result<(), Error> {
        self.vpss_group.send_frame(pipe_id as i32, &mut frame.inner, timeout)
    }

    pub fn get_stream<'a>(
        &self, frame: &'a mut StreamFrame, timeout: Duration
    ) -> Result<VencStreamOwned<'a>, Error> {
        self.venc_channel.get_stream(&mut frame.buffer, timeout)
            .map(|inner| VencStreamOwned {
                _mpi: self._mpi.clone(),
                _channel: Rc::clone(&self.venc_channel),
                inner,
            })
    }
}

pub struct ViVencBind<'a, 'b> {
    _inner: ChannelBind,
    venc_channel: &'a VencChannel<'a, state::Started>,
    _vi_channel: &'b ViChannel<'b>,
}

impl<'a, 'b> ViVencBind<'a, 'b> {
    pub fn get_stream<'c>(
        &self,
        frame: &'c mut StreamFrame,
        timeout: Duration,
    ) -> Result<VencStream<'a, 'c>, Error> {
        self.venc_channel.get_stream(frame, timeout)
    }
}

pub struct VpssVencBind<'a, 'b> {
    _inner: ChannelBind,
    venc_channel: &'a VencChannel<'a, state::Started>,
    vpss_channel: &'b VpssChannel<'b, vpss::channel_state::Enabled>,
}

impl<'a, 'b> VpssVencBind<'a, 'b> {
    pub fn send_frame(
        &self, pipe_id: u8, frame: &mut MbFrameOwned, timeout: Duration
    ) -> Result<(), Error> {
        self.vpss_channel.group.send_frame(pipe_id as i32, &mut frame.inner, timeout)
    }

    pub fn get_stream<'c>(
        &self,
        frame: &'c mut StreamFrame,
        timeout: Duration,
    ) -> Result<VencStream<'a, 'c>, Error> {
        self.venc_channel.get_stream(frame, timeout)
    }
}

/// Reusable storage for the encoded stream returned by `get_stream`
pub struct StreamFrame {
    buffer: StreamBuffer,
}

impl StreamFrame {
    pub fn new() -> Self {
        StreamFrame { buffer: StreamBuffer::new() }
    }
}

pub struct VencStreamOwned<'a> {
    inner: VencStreamInner<'a>,
    _channel: Rc<VencChannelInner>,
    _mpi: RockitMpi,
}

impl<'a> VencStreamOwned<'a> {
    pub fn data(&self) -> Result<&[u8], Error> {
        self.inner.data()
    }
}

pub struct VencStream<'a, 'b> {
    inner: VencStreamInner<'b>,
    _channel: &'a VencChannel<'a, state::Started>,
}

impl<'a, 'b> VencStream<'a, 'b> {
    pub fn data(&self) -> Result<&[u8], Error> {
        self.inner.data()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h264_cbr(gop: u16, framerate: u8, bitrate_kbps: u32) -> Codec {
        Codec::H264 {
            rate_control: H26xRateControl::Cbr { gop, framerate, bitrate_kbps },
            profile: H264Profile::High,
        }
    }

    fn config(pixel_format: PixelFormat, width: u16, height: u16, codec: Codec) -> VencConfig {
        VencConfig { pixel_format, width, height, codec, buf_count: 2, ref_buf_share: false }
    }

    #[test]
    fn frame_buffer_size_accounts_for_format_and_alignment() {
        let codec = h264_cbr(30, 30, 2048);
        let cases = [
            (PixelFormat::Nv12, 1920, 1080, 1920 * 1080 * 3 / 2),
            (PixelFormat::Nv12, 1921, 1081, 1922 * 1082 * 3 / 2),
            (PixelFormat::Nv12, 3, 3, 4 * 4 * 3 / 2),
            (PixelFormat::Yuyv, 640, 480, 640 * 480 * 2),
            (PixelFormat::Rgb24, 641, 480, 642 * 480 * 3),
        ];
        for (format, width, height, expected) in cases {
            assert_eq!(
                config(format, width, height, codec).calc_frame_buffer_size(),
                expected,
                "{format:?} {width}x{height}",
            );
        }
    }

    #[test]
    fn stream_buffer_size_is_capped_by_frame_size() {
        // 2 GOPs worth of bytes at the max bitrate
        let cfg = config(PixelFormat::Nv12, 1920, 1080, h264_cbr(30, 30, 2048));
        assert_eq!(cfg.calc_buffer_size(), 2048 * 1024 / 8 / 30 * 30 * 2);

        let cfg = config(PixelFormat::Nv12, 320, 240, h264_cbr(60, 30, 20_000));
        assert_eq!(cfg.calc_buffer_size(), cfg.calc_frame_buffer_size());
    }

    #[test]
    fn codec_parameters() {
        let codec = Codec::Hevc {
            rate_control: H26xRateControl::Vbr {
                gop: 50,
                framerate: 25,
                bitrate_kbps: 1000,
                max_bitrate_kbps: 1500,
                min_bitrate_kbps: 500,
            },
            profile: HevcProfile::Main,
        };
        assert_eq!(codec.gop(), 50);
        assert_eq!(codec.framerate(), 25);
        assert_eq!(codec.max_bitrate(), 1500 * 1024);

        let codec = h264_cbr(30, 60, 4000);
        assert_eq!(codec.max_bitrate(), 4000 * 1024);
        assert_eq!((codec.gop(), codec.framerate()), (30, 60));
    }
}
