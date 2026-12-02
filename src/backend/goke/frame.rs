//! Frames taken from VI and VPSS channels, mapped into the process while they
//! are held and handed out as packed NV12 like on Rockit.

use std::cell::OnceCell;
use std::ffi::c_void;
use std::slice;

use goke_sys as ffi;

use crate::{Error, mpi_log_err};

/// The channel a frame was taken from, it goes back there on drop
#[derive(Clone, Copy, Debug)]
pub(crate) enum FrameSource {
    Vi { pipe: i32, channel: i32 },
    Vpss { group: i32, channel: i32 },
}

/// A 4:2:0 semi-planar frame (NV12 or NV21) held from a channel
pub(crate) struct ChannelFrame {
    frame: ffi::VIDEO_FRAME_INFO_S,
    source: FrameSource,
    map: *mut u8,
    map_len: u32,
    /// The frame as packed NV12, made on the first `data`
    nv12: OnceCell<Vec<u8>>,
}

impl Drop for ChannelFrame {
    fn drop(&mut self) {
        log::trace!("Releasing frame [{:?}]", self.source);
        unsafe {
            if !self.map.is_null() {
                mpi_log_err!(
                    ffi::GK_API_SYS_Munmap(self.map as *mut c_void, self.map_len),
                    "Error unmapping frame"
                );
            }
            let frame = &self.frame as *const _;
            match self.source {
                FrameSource::Vi { pipe, channel } => {
                    mpi_log_err!(
                        ffi::GK_API_VI_ReleaseChnFrame(pipe, channel, frame),
                        "Error releasing VI frame"
                    );
                }
                FrameSource::Vpss { group, channel } => {
                    mpi_log_err!(
                        ffi::GK_API_VPSS_ReleaseChnFrame(group, channel, frame),
                        "Error releasing VPSS frame"
                    );
                }
            }
        }
    }
}

impl ChannelFrame {
    /// Takes over a frame got from `source` and maps it
    pub(crate) fn map(frame: ffi::VIDEO_FRAME_INFO_S, source: FrameSource) -> Result<Self, Error> {
        // From here on the frame is released on drop
        let mut inner = Self {
            frame, source, map: std::ptr::null_mut(), map_len: 0, nv12: OnceCell::new(),
        };
        let v = &inner.frame.stVFrame;
        if !matches!(
            v.enPixelFormat,
            ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YVU_SEMIPLANAR_420
                | ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YUV_SEMIPLANAR_420
        ) {
            return Err(Error::Unsupported { what: "frames other than NV12/NV21" });
        }
        let (_, end) = inner.planes();
        inner.map_len = end as u32;
        inner.map = unsafe { ffi::GK_API_SYS_Mmap(v.u64PhyAddr[0], inner.map_len) } as *mut u8;
        if inner.map.is_null() {
            return Err(Error::InvalidFramePointer);
        }
        Ok(inner)
    }

    /// Offsets of the chroma plane and of its end from the start of the luma plane
    fn planes(&self) -> (u64, u64) {
        let v = &self.frame.stVFrame;
        let stride = v.u32Stride[1] as u64;
        let chroma = v.u64PhyAddr[1].saturating_sub(v.u64PhyAddr[0]);
        (chroma, chroma + stride * v.u32Height.div_ceil(2) as u64)
    }

    pub(crate) fn width(&self) -> u32 {
        self.frame.stVFrame.u32Width
    }

    pub(crate) fn height(&self) -> u32 {
        self.frame.stVFrame.u32Height
    }

    /// The frame as NV12: the luma rows then the interleaved U/V rows,
    /// without row padding. Copied (and converted from NV21) on the first call.
    pub(crate) fn data(&self) -> Result<&[u8], Error> {
        let v = &self.frame.stVFrame;
        let layout = Layout {
            chroma: self.planes().0 as usize,
            luma_stride: v.u32Stride[0] as usize,
            chroma_stride: v.u32Stride[1] as usize,
            width: v.u32Width as usize,
            height: v.u32Height as usize,
            swap_chroma: v.enPixelFormat == ffi::PIXEL_FORMAT_E_PIXEL_FORMAT_YVU_SEMIPLANAR_420,
        };
        let mapped = unsafe { slice::from_raw_parts(self.map, self.map_len as usize) };
        Ok(self.nv12.get_or_init(|| pack_nv12(mapped, &layout)))
    }
}

/// Where the planes of a mapped frame are
struct Layout {
    /// Offset of the chroma plane
    chroma: usize,
    luma_stride: usize,
    chroma_stride: usize,
    width: usize,
    height: usize,
    /// NV21: V before U
    swap_chroma: bool,
}

/// Packs the planes of an NV12 or NV21 frame into NV12 without row padding
fn pack_nv12(frame: &[u8], layout: &Layout) -> Vec<u8> {
    let Layout { chroma, luma_stride, chroma_stride, width, height, swap_chroma } = *layout;
    let mut nv12 = Vec::with_capacity(width * height * 3 / 2);
    for row in frame.chunks(luma_stride).take(height) {
        nv12.extend_from_slice(&row[..width]);
    }
    for row in frame[chroma..].chunks(chroma_stride).take(height.div_ceil(2)) {
        if swap_chroma {
            for vu in row[..width].chunks_exact(2) {
                nv12.extend_from_slice(&[vu[1], vu[0]]);
            }
        } else {
            nv12.extend_from_slice(&row[..width]);
        }
    }
    nv12
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4x2 luma with a stride of 6, then one row of chroma pairs
    const FRAME: [u8; 18] = [
        1, 2, 3, 4, 0, 0,
        5, 6, 7, 8, 0, 0,
        b'a', b'b', b'A', b'B', 0, 0,
    ];

    fn layout(swap_chroma: bool) -> Layout {
        Layout { chroma: 12, luma_stride: 6, chroma_stride: 6, width: 4, height: 2, swap_chroma }
    }

    #[test]
    fn nv21_frames_become_nv12() {
        assert_eq!(pack_nv12(&FRAME, &layout(true)), [1, 2, 3, 4, 5, 6, 7, 8, b'b', b'a', b'B', b'A']);
    }

    #[test]
    fn nv12_frames_are_packed() {
        assert_eq!(pack_nv12(&FRAME, &layout(false)), [1, 2, 3, 4, 5, 6, 7, 8, b'a', b'b', b'A', b'B']);
    }
}
