use std::slice;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use rockit_sys::mpi as ffi;

use super::mb::MbFrameInner;
use super::pixel_format;
use crate::util::align2;
use crate::venc::{Codec, H26xRateControl, H264Profile, HevcProfile, VencConfig, state};
use crate::{AcquiredResource, Error, mpi_check, mpi_log_err};

#[allow(non_camel_case_types)]
type rkVENC_H265_CBR_S = ffi::rkVENC_H264_CBR_S;
#[allow(non_camel_case_types)]
type rkVENC_H265_VBR_S = ffi::rkVENC_H264_VBR_S;
#[allow(non_camel_case_types)]
type rkVENC_H265_AVBR_S = ffi::rkVENC_H264_AVBR_S;

fn codec_id(codec: &Codec) -> ffi::rkCODEC_ID_E {
    match codec {
        Codec::H264 { .. } => ffi::rkCODEC_ID_E_RK_VIDEO_ID_AVC,
        Codec::Hevc { .. } => ffi::rkCODEC_ID_E_RK_VIDEO_ID_HEVC,
    }
}

fn rate_control_mode(codec: &Codec) -> ffi::rkVENC_RC_MODE_E {
    match codec {
        Codec::H264 { rate_control: H26xRateControl::Cbr { .. }, .. } => {
            ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H264CBR
        }
        Codec::H264 { rate_control: H26xRateControl::Vbr { .. }, .. } => {
            ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H264VBR
        }
        Codec::H264 { rate_control: H26xRateControl::Avbr { .. }, .. } => {
            ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H264AVBR
        }
        Codec::Hevc { rate_control: H26xRateControl::Cbr { .. }, .. } => {
            ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H265CBR
        }
        Codec::Hevc { rate_control: H26xRateControl::Vbr { .. }, .. } => {
            ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H265VBR
        }
        Codec::Hevc { rate_control: H26xRateControl::Avbr { .. }, .. } => {
            ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H265AVBR
        }
    }
}

fn profile(codec: &Codec) -> u32 {
    match codec {
        Codec::H264 { profile: H264Profile::Baseline, .. } => {
            ffi::rkH264E_PROFILE_E_H264E_PROFILE_BASELINE
        }
        Codec::H264 { profile: H264Profile::Main, .. } => {
            ffi::rkH264E_PROFILE_E_H264E_PROFILE_MAIN
        }
        Codec::H264 { profile: H264Profile::High, .. } => {
            ffi::rkH264E_PROFILE_E_H264E_PROFILE_HIGH
        }
        Codec::Hevc { profile: HevcProfile::Main, .. } => {
            ffi::rkH265E_PROFILE_E_H265E_PROFILE_MAIN
        }
        Codec::Hevc { profile: HevcProfile::Main10, .. } => {
            ffi::rkH265E_PROFILE_E_H265E_PROFILE_MAIN10
        }
    }
}

fn rate_control_attrs(codec: &Codec) -> ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
    match *codec {
        Codec::H264 {
            rate_control: H26xRateControl::Cbr { framerate, bitrate_kbps, gop },
            ..
        } => {
            ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
                stH264Cbr: ffi::rkVENC_H264_CBR_S {
                    u32Gop: gop as _,
                    fr32DstFrameRateNum: framerate as _,
                    fr32DstFrameRateDen: 1,
                    u32SrcFrameRateNum: framerate as _,
                    u32SrcFrameRateDen: 1,
                    u32BitRate: bitrate_kbps,
                    u32StatTime: 0,
                }
            }
        }
        Codec::H264 {
            rate_control: H26xRateControl::Vbr {
                gop, framerate, bitrate_kbps, max_bitrate_kbps, min_bitrate_kbps
            },
            ..
        } => {
            ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
                stH264Vbr: ffi::rkVENC_H264_VBR_S {
                    u32Gop: gop as _,
                    fr32DstFrameRateNum: framerate as _,
                    fr32DstFrameRateDen: 1,
                    u32SrcFrameRateNum: framerate as _,
                    u32SrcFrameRateDen: 1,
                    u32BitRate: bitrate_kbps,
                    u32MaxBitRate: max_bitrate_kbps,
                    u32MinBitRate: min_bitrate_kbps,
                    u32StatTime: 0,
                }
            }
        }
        Codec::H264 {
            rate_control: H26xRateControl::Avbr {
                gop, framerate, bitrate_kbps, max_bitrate_kbps, min_bitrate_kbps
            },
            ..
        } => {
            ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
                stH264Avbr: ffi::rkVENC_H264_AVBR_S {
                    u32Gop: gop as _,
                    fr32DstFrameRateNum: framerate as _,
                    fr32DstFrameRateDen: 1,
                    u32SrcFrameRateNum: framerate as _,
                    u32SrcFrameRateDen: 1,
                    u32BitRate: bitrate_kbps,
                    u32MaxBitRate: max_bitrate_kbps,
                    u32MinBitRate: min_bitrate_kbps,
                    u32StatTime: 0,
                }
            }
        }
        Codec::Hevc {
            rate_control: H26xRateControl::Cbr { framerate, bitrate_kbps, gop },
            ..
        } => {
            ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
                stH265Cbr: rkVENC_H265_CBR_S {
                    u32Gop: gop as _,
                    fr32DstFrameRateNum: framerate as _,
                    fr32DstFrameRateDen: 1,
                    u32SrcFrameRateNum: framerate as _,
                    u32SrcFrameRateDen: 1,
                    u32BitRate: bitrate_kbps,
                    u32StatTime: 0,
                }
            }
        }
        Codec::Hevc {
            rate_control: H26xRateControl::Vbr {
                gop, framerate, bitrate_kbps, max_bitrate_kbps, min_bitrate_kbps
            },
            ..
        } => {
            ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
                stH265Vbr: rkVENC_H265_VBR_S {
                    u32Gop: gop as _,
                    fr32DstFrameRateNum: framerate as _,
                    fr32DstFrameRateDen: 1,
                    u32SrcFrameRateNum: framerate as _,
                    u32SrcFrameRateDen: 1,
                    u32BitRate: bitrate_kbps,
                    u32MaxBitRate: max_bitrate_kbps,
                    u32MinBitRate: min_bitrate_kbps,
                    u32StatTime: 0,
                }
            }
        }
        Codec::Hevc {
            rate_control: H26xRateControl::Avbr {
                gop, framerate, bitrate_kbps, max_bitrate_kbps, min_bitrate_kbps
            },
            ..
        } => {
            ffi::rkVENC_RC_ATTR_S__bindgen_ty_1 {
                stH265Avbr: rkVENC_H265_AVBR_S {
                    u32Gop: gop as _,
                    fr32DstFrameRateNum: framerate as _,
                    fr32DstFrameRateDen: 1,
                    u32SrcFrameRateNum: framerate as _,
                    u32SrcFrameRateDen: 1,
                    u32BitRate: bitrate_kbps,
                    u32MaxBitRate: max_bitrate_kbps,
                    u32MinBitRate: min_bitrate_kbps,
                    u32StatTime: 0,
                }
            }
        }
    }
}

pub(crate) struct VencChannelInner {
    id: i32,
    state: AtomicU8,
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
                ffi::RK_MPI_VENC_DestroyChn(self.id),
                "Error destroying encoder channel"
            );
        }
    }
}

impl VencChannelInner {
    /// Creates the encoder channel with the id of the resource
    pub(crate) fn new(resource: AcquiredResource, cfg: &VencConfig) -> Result<Self, Error> {
        let channel_id = resource.id as i32;
        let width = cfg.width as u32;
        let height = cfg.height as u32;
        unsafe {
            let channel_attr = ffi::rkVENC_CHN_ATTR_S {
                stRcAttr: ffi::rkVENC_RC_ATTR_S {
                    enRcMode: rate_control_mode(&cfg.codec),
                    __bindgen_anon_1: rate_control_attrs(&cfg.codec),
                },
                stGopAttr: ffi::rkVENC_GOP_ATTR_S {
                    enGopMode: ffi::rkVENC_GOP_MODE_E_VENC_GOPMODE_INIT,
                    s32VirIdrLen: 0,
                    u32MaxLtrCount: 0,
                    u32TsvcPreload: 0,
                },
                stVencAttr: ffi::rkVENC_ATTR_S {
                    enType: codec_id(&cfg.codec),
                    enPixelFormat: pixel_format(cfg.pixel_format),
                    u32Profile: profile(&cfg.codec),
                    u32PicWidth: width,
                    u32PicHeight: height,
                    u32MaxPicWidth: width,
                    u32MaxPicHeight: height,
                    u32VirWidth: align2(width),
                    u32VirHeight: align2(height),
                    u32StreamBufCnt: cfg.buf_count as u32,
                    u32BufSize: cfg.calc_buffer_size(),
                    bByFrame: false as u32,
                    enMirror: ffi::rkMIRROR_E_MIRROR_NONE,
                    __bindgen_anon_1: ffi::rkVENC_ATTR_S__bindgen_ty_1 {
                        stAttrH264e: ffi::rkVENC_ATTR_H264_S {
                            u32Level: 0,
                        }
                    },
                },
            };
            mpi_check!(
                ffi::RK_MPI_VENC_CreateChn(channel_id, &channel_attr as *const _)
            );
        }

        // The channel is destroyed on drop if the following configuration fails
        let channel = Self {
            id: channel_id,
            state: AtomicU8::new(state::Initialized::VALUE),
            _resource: resource,
        };
        if cfg.ref_buf_share {
            channel.enable_ref_buf_share()?;
        }
        Ok(channel)
    }

    pub(crate) fn id(&self) -> i32 {
        self.id
    }

    pub(crate) fn start(&self) -> Result<(), Error> {
        unsafe {
            let recv_param = ffi::rkVENC_RECV_PIC_PARAM_S {
                s32RecvPicNum: -1,
            };
            mpi_check!(
                ffi::RK_MPI_VENC_StartRecvFrame(self.id, &recv_param as *const _)
            );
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
            mpi_check!(ffi::RK_MPI_VENC_StopRecvFrame(self.id));
        }
        self.state.store(state::Initialized::VALUE, Ordering::Relaxed);
        Ok(())
    }

    fn enable_ref_buf_share(&self) -> Result<(), Error> {
        let ref_buf_share = ffi::rkVENC_CHN_REF_BUF_SHARE_S {
            bEnable: true as u32,
        };
        unsafe {
            mpi_check!(
                ffi::RK_MPI_VENC_SetChnRefBufShareAttr(self.id, &ref_buf_share as *const _)
            );
        }
        Ok(())
    }

    pub(crate) fn send_frame(&self, frame: &MbFrameInner, timeout: Duration) -> Result<(), Error> {
        unsafe {
            mpi_check!(
                ffi::RK_MPI_VENC_SendFrame(
                    self.id,
                    frame.frame() as *const _,
                    timeout.as_millis() as i32,
                )
            );
        }
        Ok(())
    }

    pub(crate) fn get_stream<'a>(
        &self,
        buffer: &'a mut StreamBuffer,
        timeout: Duration,
    ) -> Result<VencStreamInner<'a>, Error> {
        unsafe {
            mpi_check!(
                ffi::RK_MPI_VENC_GetStream(
                    self.id, &mut buffer.frame as *mut _, timeout.as_millis() as i32
                )
            );
        }
        Ok(VencStreamInner { buffer, channel_id: self.id })
    }
}

/// Where the encoder writes the description of a stream
pub(crate) struct StreamBuffer {
    frame: ffi::rkVENC_STREAM_S,
    _packet: Box<ffi::VENC_PACK_S>,
}

impl StreamBuffer {
    pub(crate) fn new() -> Self {
        unsafe {
            let mut frame = std::mem::zeroed::<ffi::rkVENC_STREAM_S>();
            // Allocate it on the heap so it has a stable address
            // then we can store its pointer to a `pstPack` field.
            // Could we update a `pstPack` field just before getting encoder stream?
            let mut packet = Box::new(std::mem::zeroed::<ffi::rkVENC_PACK_S>());
            frame.pstPack = &mut *packet;
            StreamBuffer { frame, _packet: packet }
        }
    }
}

pub(crate) struct VencStreamInner<'a> {
    buffer: &'a mut StreamBuffer,
    channel_id: i32,
}

impl<'a> Drop for VencStreamInner<'a> {
    fn drop(&mut self) {
        log::trace!(
            "Releasing VENC stream [channel = {}]", self.channel_id,
        );
        unsafe {
            mpi_log_err!(
                ffi::RK_MPI_VENC_ReleaseStream(
                    self.channel_id, &mut self.buffer.frame as *mut _
                ),
                "Error releasing encoder stream"
            );
        }
    }
}

impl<'a> VencStreamInner<'a> {
    pub(crate) fn data(&self) -> Result<&[u8], Error> {
        let data = unsafe {
            let packet = *self.buffer.frame.pstPack;
            let data_ptr = ffi::RK_MPI_MB_Handle2VirAddr(packet.pMbBlk);
            if data_ptr.is_null() {
                return Err(Error::InvalidFramePointer);
            }
            slice::from_raw_parts(
                data_ptr as *const u8,
                packet.u32Len as usize
            )
        };
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_native_parameters() {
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
        assert_eq!(codec_id(&codec), ffi::rkCODEC_ID_E_RK_VIDEO_ID_HEVC);
        assert_eq!(rate_control_mode(&codec), ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H265VBR);
        assert_eq!(profile(&codec), ffi::rkH265E_PROFILE_E_H265E_PROFILE_MAIN);
        let attrs = rate_control_attrs(&codec);
        let vbr = unsafe { attrs.stH265Vbr };
        assert_eq!(vbr.u32Gop, 50);
        assert_eq!(vbr.u32MaxBitRate, 1500);
        assert_eq!(vbr.u32MinBitRate, 500);
        assert_eq!(vbr.fr32DstFrameRateNum, 25);

        let codec = Codec::H264 {
            rate_control: H26xRateControl::Cbr { gop: 30, framerate: 60, bitrate_kbps: 4000 },
            profile: H264Profile::High,
        };
        assert_eq!(codec_id(&codec), ffi::rkCODEC_ID_E_RK_VIDEO_ID_AVC);
        assert_eq!(rate_control_mode(&codec), ffi::rkVENC_RC_MODE_E_VENC_RC_MODE_H264CBR);
        let cbr = unsafe { rate_control_attrs(&codec).stH264Cbr };
        assert_eq!((cbr.u32Gop, cbr.u32BitRate), (30, 4000));
    }
}
