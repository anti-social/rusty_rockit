//! H.264/H.265 encoder channels.
//!
//! The encoder returns a frame as several packs, one per NAL unit (parameter
//! sets, SEI, slice). `VencStreamInner::data` hands them out as one slice:
//! borrowed from the encoder's stream buffer when the packs are contiguous
//! there, as for P-frames, copied otherwise. On a GK7205V300 the packs of
//! every IDR frame are apart: the parameter sets aren't stored next to the
//! slice.

use std::mem::zeroed;
use std::slice;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use goke_sys as ffi;

use super::mb::MbFrameInner;
use super::{timeout_ms, unsupported};
use crate::venc::{Codec, H26xRateControl, H264Profile, HevcProfile, VencConfig, state};
use crate::{AcquiredResource, Error, PixelFormat, mpi_check, mpi_log_err};

fn align64(size: u32) -> u32 {
    (size + 63) & !63
}

fn payload_type(codec: &Codec) -> ffi::PAYLOAD_TYPE_E {
    match codec {
        Codec::H264 { .. } => ffi::PAYLOAD_TYPE_E_PT_H264,
        Codec::Hevc { .. } => ffi::PAYLOAD_TYPE_E_PT_H265,
    }
}

/// `u32Profile`, the SDK has no enum for it
fn profile(codec: &Codec) -> Result<u32, Error> {
    Ok(match codec {
        Codec::H264 { profile: H264Profile::Baseline, .. } => 0,
        Codec::H264 { profile: H264Profile::Main, .. } => 1,
        Codec::H264 { profile: H264Profile::High, .. } => 2,
        Codec::Hevc { profile: HevcProfile::Main, .. } => 0,
        Codec::Hevc { profile: HevcProfile::Main10, .. } => {
            return Err(unsupported("HEVC Main10"));
        }
    })
}

/// Rate control. The SDK's VBR and AVBR only take a maximum bitrate, the
/// target and the minimum are Rockit specific. The H.265 structs are the
/// H.264 ones under another name.
fn rate_control(codec: &Codec) -> ffi::VENC_RC_ATTR_S {
    let mut rc = unsafe { zeroed::<ffi::VENC_RC_ATTR_S>() };
    let (rate_control, hevc) = match codec {
        Codec::H264 { rate_control, .. } => (rate_control, false),
        Codec::Hevc { rate_control, .. } => (rate_control, true),
    };
    match *rate_control {
        H26xRateControl::Cbr { gop, framerate, bitrate_kbps } => {
            let cbr = ffi::VENC_H264_CBR_S {
                u32Gop: gop as u32,
                u32StatTime: 1,
                u32SrcFrameRate: framerate as u32,
                fr32DstFrameRate: framerate as u32,
                u32BitRate: bitrate_kbps,
            };
            if hevc {
                rc.enRcMode = ffi::VENC_RC_MODE_E_VENC_RC_MODE_H265CBR;
                rc.__bindgen_anon_1.stH265Cbr = cbr;
            } else {
                rc.enRcMode = ffi::VENC_RC_MODE_E_VENC_RC_MODE_H264CBR;
                rc.__bindgen_anon_1.stH264Cbr = cbr;
            }
        }
        H26xRateControl::Vbr { gop, framerate, max_bitrate_kbps, .. } => {
            let vbr = ffi::VENC_H264_VBR_S {
                u32Gop: gop as u32,
                u32StatTime: 1,
                u32SrcFrameRate: framerate as u32,
                fr32DstFrameRate: framerate as u32,
                u32MaxBitRate: max_bitrate_kbps,
            };
            if hevc {
                rc.enRcMode = ffi::VENC_RC_MODE_E_VENC_RC_MODE_H265VBR;
                rc.__bindgen_anon_1.stH265Vbr = vbr;
            } else {
                rc.enRcMode = ffi::VENC_RC_MODE_E_VENC_RC_MODE_H264VBR;
                rc.__bindgen_anon_1.stH264Vbr = vbr;
            }
        }
        H26xRateControl::Avbr { gop, framerate, max_bitrate_kbps, .. } => {
            let avbr = ffi::VENC_H264_AVBR_S {
                u32Gop: gop as u32,
                u32StatTime: 1,
                u32SrcFrameRate: framerate as u32,
                fr32DstFrameRate: framerate as u32,
                u32MaxBitRate: max_bitrate_kbps,
            };
            if hevc {
                rc.enRcMode = ffi::VENC_RC_MODE_E_VENC_RC_MODE_H265AVBR;
                rc.__bindgen_anon_1.stH265AVbr = avbr;
            } else {
                rc.enRcMode = ffi::VENC_RC_MODE_E_VENC_RC_MODE_H264AVBR;
                rc.__bindgen_anon_1.stH264AVbr = avbr;
            }
        }
    }
    rc
}

fn channel_attr(cfg: &VencConfig) -> Result<ffi::VENC_CHN_ATTR_S, Error> {
    let width = cfg.width as u32;
    let height = cfg.height as u32;

    let mut attr = unsafe { zeroed::<ffi::VENC_CHN_ATTR_S>() };
    let venc = &mut attr.stVencAttr;
    venc.enType = payload_type(&cfg.codec);
    venc.u32MaxPicWidth = width;
    venc.u32MaxPicHeight = height;
    venc.u32PicWidth = width;
    venc.u32PicHeight = height;
    // The stream buffer size of the SDK samples
    venc.u32BufSize = align64(width * height * 3 / 4);
    venc.u32Profile = profile(&cfg.codec)?;
    // A whole frame per GetStream
    venc.bByFrame = 1;
    // Same field in the H.264 and H.265 attributes
    venc.__bindgen_anon_1.stAttrH264e.bRcnRefShareBuf = cfg.ref_buf_share as u32;

    attr.stRcAttr = rate_control(&cfg.codec);

    attr.stGopAttr.enGopMode = ffi::VENC_GOP_MODE_E_VENC_GOPMODE_NORMALP;
    attr.stGopAttr.__bindgen_anon_1.stNormalP.s32IPQpDelta = 2;
    Ok(attr)
}

pub(crate) struct VencChannelInner {
    id: i32,
    state: AtomicU8,
    /// Readable when a stream is ready
    fd: i32,
    /// Time reference of the next frame sent by the user
    frame_count: AtomicU32,
    created: Instant,
    _resource: AcquiredResource,
}

impl Drop for VencChannelInner {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            log::error!("Error stopping VENC channel [id = {}]: {e}", self.id);
        }
        log::debug!("Destroying VENC channel [id = {}]", self.id);
        unsafe {
            mpi_log_err!(
                ffi::GK_API_VENC_DestroyChn(self.id),
                "Error destroying encoder channel"
            );
        }
    }
}

impl VencChannelInner {
    /// Creates the encoder channel with the id of the resource. The encoder
    /// takes NV12 frames only.
    pub(crate) fn new(resource: AcquiredResource, cfg: &VencConfig) -> Result<Self, Error> {
        if !matches!(cfg.pixel_format, PixelFormat::Nv12) {
            return Err(unsupported("VENC input other than NV12"));
        }
        let channel_id = resource.id as i32;
        let attr = channel_attr(cfg)?;
        unsafe {
            mpi_check!(ffi::GK_API_VENC_CreateChn(channel_id, &attr as *const _));
        }

        // From here on the channel is destroyed on drop
        let mut channel = Self {
            id: channel_id,
            state: AtomicU8::new(state::Initialized::VALUE),
            fd: -1,
            frame_count: AtomicU32::new(0),
            created: Instant::now(),
            _resource: resource,
        };
        let fd = unsafe { ffi::GK_API_VENC_GetFd(channel_id) };
        if fd < 0 {
            mpi_check!(fd);
        }
        channel.fd = fd;
        Ok(channel)
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    pub(crate) fn start(&self) -> Result<(), Error> {
        let recv_param = ffi::VENC_RECV_PIC_PARAM_S { s32RecvPicNum: -1 };
        unsafe {
            mpi_check!(ffi::GK_API_VENC_StartRecvFrame(self.id, &recv_param as *const _));
        }
        self.state.store(state::Started::VALUE, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn stop(&self) -> Result<(), Error> {
        log::debug!("Stopping VENC channel [id = {}]", self.id);
        if self.state.load(Ordering::Relaxed) != state::Started::VALUE {
            return Ok(());
        }
        unsafe {
            mpi_check!(ffi::GK_API_VENC_StopRecvFrame(self.id));
        }
        self.state.store(state::Initialized::VALUE, Ordering::Relaxed);
        Ok(())
    }

    /// Sends a user frame. The frame gets the next time reference (counting by
    /// 2 per frame, as from VI) and the time since the channel was created as PTS
    /// in microseconds, which the encoded stream carries over.
    pub(crate) fn send_frame(&self, frame: &MbFrameInner, timeout: Duration) -> Result<(), Error> {
        let mut frame = *frame.frame();
        let count = self.frame_count.fetch_add(1, Ordering::Relaxed);
        frame.stVFrame.u32TimeRef = count.wrapping_mul(2);
        frame.stVFrame.u64PTS = self.created.elapsed().as_micros() as u64;
        unsafe {
            mpi_check!(
                ffi::GK_API_VENC_SendFrame(self.id, &frame as *const _, timeout_ms(timeout))
            );
        }
        Ok(())
    }

    /// Waits up to `timeout` for an encoded frame. Without one the SDK's
    /// "buffer empty" error is returned.
    pub(crate) fn get_stream<'a>(
        &self,
        buffer: &'a mut StreamBuffer,
        timeout: Duration,
    ) -> Result<VencStreamInner<'a>, Error> {
        let mut poll_fd = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
        // On a timeout or a poll error GetStream below fails with an MPI error
        unsafe { libc::poll(&mut poll_fd, 1, timeout_ms(timeout)) };

        let mut status = unsafe { zeroed::<ffi::VENC_CHN_STATUS_S>() };
        unsafe {
            mpi_check!(ffi::GK_API_VENC_QueryStatus(self.id, &mut status as *mut _));
        }
        let pack_count = status.u32CurPacks.max(1);
        buffer.packs.clear();
        buffer.packs.resize_with(pack_count as usize, || unsafe { zeroed() });
        buffer.stream = unsafe { zeroed() };
        buffer.stream.pstPack = buffer.packs.as_mut_ptr();
        buffer.stream.u32PackCount = pack_count;
        unsafe {
            mpi_check!(ffi::GK_API_VENC_GetStream(self.id, &mut buffer.stream as *mut _, 0));
        }
        // From here on the stream is released on drop
        let stream = VencStreamInner { buffer, channel_id: self.id };
        stream.buffer.locate_data();
        Ok(stream)
    }
}

/// Where the encoder writes the description of a stream
pub(crate) struct StreamBuffer {
    stream: ffi::VENC_STREAM_S,
    packs: Vec<ffi::VENC_PACK_S>,
    /// The packs of a frame that aren't contiguous in the stream buffer
    joined: Vec<u8>,
    data: *const u8,
    data_len: usize,
}

impl StreamBuffer {
    pub(crate) fn new() -> Self {
        StreamBuffer {
            stream: unsafe { zeroed() },
            packs: Vec::new(),
            joined: Vec::new(),
            data: std::ptr::null(),
            data_len: 0,
        }
    }

    /// The payloads of the packs returned by GetStream
    fn pack_payloads(&self) -> impl Iterator<Item = (*const u8, usize)> + '_ {
        let count = self.stream.u32PackCount as usize;
        self.packs[..count].iter().map(|pack| unsafe {
            let offset = pack.u32Offset.min(pack.u32Len);
            (pack.pu8Addr.add(offset as usize) as *const u8, (pack.u32Len - offset) as usize)
        })
    }

    fn locate_data(&mut self) {
        let mut payloads = self.pack_payloads();
        let (start, mut len) = payloads.next().unwrap_or((std::ptr::null(), 0));
        let mut contiguous = true;
        for (ptr, pack_len) in payloads {
            if ptr != start.wrapping_add(len) {
                contiguous = false;
                break;
            }
            len += pack_len;
        }
        if contiguous {
            (self.data, self.data_len) = (start, len);
            return;
        }

        log::trace!("Joining {} packs that aren't contiguous", self.stream.u32PackCount);
        let mut joined = std::mem::take(&mut self.joined);
        joined.clear();
        for (ptr, len) in self.pack_payloads() {
            joined.extend_from_slice(unsafe { slice::from_raw_parts(ptr, len) });
        }
        self.joined = joined;
        (self.data, self.data_len) = (self.joined.as_ptr(), self.joined.len());
    }
}

pub(crate) struct VencStreamInner<'a> {
    buffer: &'a mut StreamBuffer,
    channel_id: i32,
}

impl<'a> Drop for VencStreamInner<'a> {
    fn drop(&mut self) {
        log::trace!("Releasing VENC stream [channel = {}]", self.channel_id);
        unsafe {
            mpi_log_err!(
                ffi::GK_API_VENC_ReleaseStream(self.channel_id, &mut self.buffer.stream as *mut _),
                "Error releasing encoder stream"
            );
        }
    }
}

impl<'a> VencStreamInner<'a> {
    /// The encoded frame: all its NAL units with start codes
    pub(crate) fn data(&self) -> Result<&[u8], Error> {
        if self.buffer.data.is_null() {
            return Err(Error::InvalidFramePointer);
        }
        Ok(unsafe { slice::from_raw_parts(self.buffer.data, self.buffer.data_len) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h264(rate_control: H26xRateControl, profile: H264Profile) -> Codec {
        Codec::H264 { rate_control, profile }
    }

    #[test]
    fn channel_attributes() {
        let cfg = VencConfig {
            pixel_format: PixelFormat::Nv12,
            width: 1920,
            height: 1080,
            codec: h264(H26xRateControl::Cbr { gop: 30, framerate: 25, bitrate_kbps: 4096 }, H264Profile::Main),
            buf_count: 2,
            ref_buf_share: true,
        };
        let attr = channel_attr(&cfg).unwrap();
        let venc = attr.stVencAttr;
        assert_eq!(venc.enType, ffi::PAYLOAD_TYPE_E_PT_H264);
        assert_eq!((venc.u32PicWidth, venc.u32PicHeight), (1920, 1080));
        assert_eq!(venc.u32BufSize % 64, 0);
        assert!(venc.u32BufSize >= 1920 * 1080 * 3 / 4);
        assert_eq!(venc.u32Profile, 1);
        assert_eq!(unsafe { venc.__bindgen_anon_1.stAttrH264e.bRcnRefShareBuf }, 1);
        assert_eq!(attr.stRcAttr.enRcMode, ffi::VENC_RC_MODE_E_VENC_RC_MODE_H264CBR);
        let cbr = unsafe { attr.stRcAttr.__bindgen_anon_1.stH264Cbr };
        assert_eq!((cbr.u32Gop, cbr.u32SrcFrameRate, cbr.fr32DstFrameRate, cbr.u32BitRate), (30, 25, 25, 4096));
        assert_eq!(attr.stGopAttr.enGopMode, ffi::VENC_GOP_MODE_E_VENC_GOPMODE_NORMALP);
    }

    #[test]
    fn hevc_vbr_uses_max_bitrate() {
        let codec = Codec::Hevc {
            rate_control: H26xRateControl::Vbr {
                gop: 50, framerate: 30, bitrate_kbps: 1000, max_bitrate_kbps: 1500, min_bitrate_kbps: 500,
            },
            profile: HevcProfile::Main,
        };
        assert_eq!(payload_type(&codec), ffi::PAYLOAD_TYPE_E_PT_H265);
        let rc = rate_control(&codec);
        assert_eq!(rc.enRcMode, ffi::VENC_RC_MODE_E_VENC_RC_MODE_H265VBR);
        let vbr = unsafe { rc.__bindgen_anon_1.stH265Vbr };
        assert_eq!((vbr.u32Gop, vbr.u32MaxBitRate), (50, 1500));
    }

    #[test]
    fn unsupported_settings() {
        let codec = Codec::Hevc {
            rate_control: H26xRateControl::Cbr { gop: 30, framerate: 30, bitrate_kbps: 1000 },
            profile: HevcProfile::Main10,
        };
        assert!(matches!(profile(&codec), Err(Error::Unsupported { .. })));
    }

    fn pack(data: &mut [u8], offset: u32) -> ffi::VENC_PACK_S {
        let mut pack = unsafe { zeroed::<ffi::VENC_PACK_S>() };
        pack.pu8Addr = data.as_mut_ptr();
        pack.u32Len = data.len() as u32;
        pack.u32Offset = offset;
        pack
    }

    #[test]
    fn contiguous_packs_are_borrowed() {
        let mut ring = *b"\0\0\0\x01SPS\0\0\0\x01IDR";
        let (sps, idr) = ring.split_at_mut(7);
        let mut buffer = StreamBuffer::new();
        buffer.packs = vec![pack(sps, 0), pack(idr, 0)];
        buffer.stream.u32PackCount = 2;
        buffer.locate_data();
        assert_eq!(buffer.data, sps.as_ptr());
        assert_eq!(buffer.data_len, 14);
        assert!(buffer.joined.is_empty());
    }

    #[test]
    fn separate_packs_are_joined() {
        let mut first = *b"xx\0\0\0\x01SPS";
        let mut second = *b"\0\0\0\x01IDR";
        let mut buffer = StreamBuffer::new();
        buffer.packs = vec![pack(&mut first, 2), pack(&mut second, 0)];
        buffer.stream.u32PackCount = 2;
        buffer.locate_data();
        let data = unsafe { slice::from_raw_parts(buffer.data, buffer.data_len) };
        assert_eq!(data, b"\0\0\0\x01SPS\0\0\0\x01IDR");
    }
}
