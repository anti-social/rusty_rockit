//! Rockchip Rockit MPI (RV1103/RV1106).

#[cfg(feature = "aiq")]
pub mod aiq;
pub(crate) mod mb;
pub(crate) mod venc;
pub(crate) mod vi;
pub(crate) mod vpss;

use rockit_sys::mpi as ffi;

use super::Endpoint;
use crate::{Error, MpiConfig, PixelFormat, mpi_check};

pub(crate) const MAX_CAMERAS: usize = ffi::VI_MAX_DEV_NUM as usize;
pub(crate) const MAX_VENC_CHANNELS: usize = ffi::VENC_MAX_CHN_NUM as usize;
pub(crate) const MAX_VPSS_GROUPS: usize = ffi::VPSS_MAX_GRP_NUM as usize;

const RK_ERR_APPID: u32 = 0x80000000 + 0x20000000;

/// `RK_DEF_ERR`
pub(crate) const fn rk_def_err(module: i32, level: i32, errid: i32) -> i32 {
    RK_ERR_APPID as i32 | ((module) << 16 ) | ((level) << 13) | (errid)
}

/// Nothing to keep: Rockit finds the sensor through V4L2
pub(crate) struct SysContext;

pub(crate) fn sys_init(_cfg: &MpiConfig) -> Result<SysContext, Error> {
    unsafe {
        mpi_check!(ffi::RK_MPI_SYS_Init());
    }
    Ok(SysContext)
}

pub(crate) fn sys_exit() -> Result<(), Error> {
    unsafe {
        mpi_check!(ffi::RK_MPI_SYS_Exit());
    }
    Ok(())
}

fn mpp_channel(endpoint: Endpoint) -> ffi::rkMPP_CHN_S {
    let (module, dev_id, channel_id) = match endpoint {
        Endpoint::Vi { pipe, channel } => (ffi::rkMOD_ID_E_RK_ID_VI, pipe, channel),
        Endpoint::Vpss { group, channel } => (ffi::rkMOD_ID_E_RK_ID_VPSS, group, channel),
        Endpoint::Venc { channel } => (ffi::rkMOD_ID_E_RK_ID_VENC, 0, channel),
    };
    ffi::rkMPP_CHN_S { enModId: module, s32DevId: dev_id, s32ChnId: channel_id }
}

pub(crate) fn bind(src: Endpoint, dst: Endpoint) -> Result<(), Error> {
    let src = mpp_channel(src);
    let dst = mpp_channel(dst);
    unsafe {
        mpi_check!(ffi::RK_MPI_SYS_Bind(&src as *const _, &dst as *const _));
    }
    Ok(())
}

pub(crate) fn unbind(src: Endpoint, dst: Endpoint) -> Result<(), Error> {
    let src = mpp_channel(src);
    let dst = mpp_channel(dst);
    unsafe {
        mpi_check!(ffi::RK_MPI_SYS_UnBind(&src as *const _, &dst as *const _));
    }
    Ok(())
}

pub(crate) fn pixel_format(format: PixelFormat) -> ffi::rkPIXEL_FORMAT_E {
    match format {
        PixelFormat::Nv12 => ffi::rkPIXEL_FORMAT_E_RK_FMT_YUV420SP,
        PixelFormat::Yuyv => ffi::rkPIXEL_FORMAT_E_RK_FMT_YUV422_YUYV,
        PixelFormat::Rgb24 => ffi::rkPIXEL_FORMAT_E_RK_FMT_RGB888,
    }
}

// TODO
// #define RK_ERR_VI_INVALID_PARA        RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_ILLEGAL_PARAM)
// #define RK_ERR_VI_INVALID_DEVID       RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_INVALID_DEVID)
// #define RK_ERR_VI_INVALID_PIPEID      RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_INVALID_PIPEID)
// #define RK_ERR_VI_INVALID_CHNID       RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_INVALID_CHNID)
// #define RK_ERR_VI_INVALID_NULL_PTR    RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NULL_PTR)
// #define RK_ERR_VI_FAILED_NOTCONFIG    RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NOT_CONFIG)
// #define RK_ERR_VI_SYS_NOTREADY        RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NOTREADY)
// #define RK_ERR_VI_BUF_EMPTY           RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_BUF_EMPTY)
// #define RK_ERR_VI_BUF_FULL            RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_BUF_FULL)
// #define RK_ERR_VI_NOMEM               RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NOMEM)
// #define RK_ERR_VI_NOT_SUPPORT         RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NOT_SUPPORT)
// #define RK_ERR_VI_BUSY                RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_BUSY)
// #define RK_ERR_VI_NOT_PERM            RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NOT_PERM)
// /* try to enable or initialize system,device or pipe or channel, before configing attribute */
// #define RK_ERR_VI_NOT_CONFIG          RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_NOT_CONFIG)
// /* channel exists */
// #define RK_ERR_VI_EXIST               RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_EXIST)
// /* the channel is not existed  */
// #define RK_ERR_VI_UNEXIST             RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_UNEXIST)
// /* the dev exists */
// #define RK_ERR_VI_DEV_EXIST           RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_DEV_EXIST)
// /* the dev is not existed */
// #define RK_ERR_VI_DEV_UNEXIST         RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_DEV_UNEXIST)
// /* the pipe exists */
// #define RK_ERR_VI_PIPE_EXIST          RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_PIPE_EXIST)
// /* the pipe is not existed */
// #define RK_ERR_VI_PIPE_UNEXIST        RK_DEF_ERR(RK_ID_VI, RK_ERR_LEVEL_ERROR, RK_ERR_PIPE_UNEXIST)

// typedef enum rkMOD_ID_E {
//     RK_ID_CMPI    = 0,
//     RK_ID_MB      = 1,
//     RK_ID_SYS     = 2,
//     RK_ID_RGN     = 3,
//     RK_ID_VENC    = 4,
//     RK_ID_VDEC    = 5,
//     RK_ID_VPSS    = 6,
//     RK_ID_VGS     = 7,
//     RK_ID_VI      = 8,
//     RK_ID_VO      = 9,
//     RK_ID_AI      = 10,
//     RK_ID_AO      = 11,
//     RK_ID_AENC    = 12,
//     RK_ID_ADEC    = 13,
//     RK_ID_TDE     = 14,
//     RK_ID_ISP     = 15,
//     RK_ID_WBC     = 16,
//     RK_ID_AVS     = 17,
//     RK_ID_RGA     = 18,
//     RK_ID_AF      = 19,
//     RK_ID_IVS     = 20,
//     RK_ID_GPU     = 21,
//     RK_ID_NN      = 22,
//     RK_ID_AIISP   = 23,

//     RK_ID_BUTT,
// } MOD_ID_E;

// typedef enum rkERR_LEVEL_E {
//     RK_ERR_LEVEL_DEBUG = 0,  /* debug-level                                  */
//     RK_ERR_LEVEL_INFO,       /* informational                                */
//     RK_ERR_LEVEL_NOTICE,     /* normal but significant condition             */
//     RK_ERR_LEVEL_WARNING,    /* warning conditions                           */
//     RK_ERR_LEVEL_ERROR,      /* error conditions                             */
//     RK_ERR_LEVEL_CRIT,       /* critical conditions                          */
//     RK_ERR_LEVEL_ALERT,      /* action must be taken immediately             */
//     RK_ERR_LEVEL_FATAL,      /* just for compatibility with previous version */
//     RK_ERR_LEVEL_BUTT
// } ERR_LEVEL_E;

// #define RK_ERR_APPID  (0x80000000L + 0x20000000L)

// /******************************************************************************
// |----------------------------------------------------------------|
// | 1 |   APP_ID   |   MOD_ID    | ERR_LEVEL |   ERR_ID            |
// |----------------------------------------------------------------|
// |<--><--7bits----><----8bits---><--3bits---><------13bits------->|
// ******************************************************************************/

// #define RK_DEF_ERR(module, level, errid) \
//     ((RK_S32)((RK_ERR_APPID) | ((module) << 16 ) | ((level) << 13) | (errid)))

// /* NOTE! the following defined all common error code,
// ** all module must reserved 0~63 for their common error code
// */
// typedef enum rkEN_ERR_CODE_E {
//     // invlalid device ID
//     RK_ERR_INVALID_DEVID = 1,
//     // invlalid channel ID
//     RK_ERR_INVALID_CHNID = 2,
//     /*
//      * at lease one parameter is illagal
//      * eg, an illegal enumeration value
//      */
//     RK_ERR_ILLEGAL_PARAM = 3,
//     // resource exists
//     RK_ERR_EXIST         = 4,
//     // resource unexists
//     RK_ERR_UNEXIST       = 5,
//     // using a NULL point
//     RK_ERR_NULL_PTR      = 6,
//     /*
//      * try to enable or initialize system, device
//      * or channel, before configing attribute
//      */
//     RK_ERR_NOT_CONFIG    = 7,
//     // operation or type is not supported by NOW
//     RK_ERR_NOT_SUPPORT   = 8,
//     /*
//      * operation is not permitted
//      * eg, try to change static attribute
//      */
//     RK_ERR_NOT_PERM      = 9,
//     // invlalid pipe ID
//     RK_ERR_INVALID_PIPEID = 10,
//     // invlalid stitch group ID
//     RK_ERR_INVALID_STITCHGRPID  = 11,
//     // failure caused by malloc memory
//     RK_ERR_NOMEM         = 12,
//     // failure caused by malloc buffer
//     RK_ERR_NOBUF         = 13,
//     // no data in buffer
//     RK_ERR_BUF_EMPTY     = 14,
//     // no buffer for new data
//     RK_ERR_BUF_FULL      = 15,
//     /*
//      * System is not ready,maybe not initialed or
//      * loaded. Returning the error code when opening
//      * a device file failed.
//      */
//     RK_ERR_NOTREADY      = 16,
//     /*
//      * bad address,
//      * eg. used for copy_from_user & copy_to_user
//      */
//     RK_ERR_BADADDR       = 17,
//     /*
//      * resource is busy,
//      * eg. destroy a venc chn without unregister it
//      */
//     RK_ERR_BUSY          = 18,
//     // buffer size is smaller than the actual size required
//     RK_ERR_SIZE_NOT_ENOUGH = 19,
//     /*
//      * dev resource exists
//      */
//     RK_ERR_DEV_EXIST       = 20,
//     /*
//      * dev resource unexists
//      */
//     RK_ERR_DEV_UNEXIST     = 21,
//     /*
//      * pipe resource exists
//      */
//     RK_ERR_PIPE_EXIST      = 22,
//     /*
//      * pipe resource unexists
//      */
//     RK_ERR_PIPE_UNEXIST    = 23,
//     /*
//      * group resource exists
//      */
//     RK_ERR_GROUP_EXIST      = 24,
//     /*
//      * group resource unexists
//      */
//     RK_ERR_GROUP_UNEXIST    = 25,
//     /*
//      * maxium code, private error code of all modules
//      * must be greater than it
//      */
//     RK_ERR_BUTT          = 63,
// }RK_ERR_CODE_E;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MpiErr;

    #[test]
    fn mpi_err_decodes_rk_def_err() {
        let code = rk_def_err(
            ffi::rkMOD_ID_E_RK_ID_VI as i32,
            ffi::rkERR_LEVEL_E_RK_ERR_LEVEL_ERROR as i32,
            ffi::rkEN_ERR_CODE_E_RK_ERR_NOT_CONFIG as i32,
        );
        let err = MpiErr::from_code(code);
        assert_eq!(err.module, ffi::rkMOD_ID_E_RK_ID_VI);
        assert_eq!(err.level, ffi::rkERR_LEVEL_E_RK_ERR_LEVEL_ERROR);
        assert_eq!(err.id, ffi::rkEN_ERR_CODE_E_RK_ERR_NOT_CONFIG);

        let code = rk_def_err(
            ffi::rkMOD_ID_E_RK_ID_AIISP as i32,
            ffi::rkERR_LEVEL_E_RK_ERR_LEVEL_FATAL as i32,
            ffi::rkEN_ERR_CODE_E_RK_ERR_BUTT as i32,
        );
        let err = MpiErr::from_code(code);
        assert_eq!(err.module, ffi::rkMOD_ID_E_RK_ID_AIISP);
        assert_eq!(err.level, ffi::rkERR_LEVEL_E_RK_ERR_LEVEL_FATAL);
        assert_eq!(err.id, ffi::rkEN_ERR_CODE_E_RK_ERR_BUTT);
    }

    #[test]
    fn endpoints_map_to_mpp_channels() {
        let vi = mpp_channel(Endpoint::Vi { pipe: 1, channel: 2 });
        assert_eq!((vi.enModId, vi.s32DevId, vi.s32ChnId), (ffi::rkMOD_ID_E_RK_ID_VI, 1, 2));
        let vpss = mpp_channel(Endpoint::Vpss { group: 3, channel: 0 });
        assert_eq!((vpss.enModId, vpss.s32DevId, vpss.s32ChnId), (ffi::rkMOD_ID_E_RK_ID_VPSS, 3, 0));
        let venc = mpp_channel(Endpoint::Venc { channel: 4 });
        assert_eq!((venc.enModId, venc.s32DevId, venc.s32ChnId), (ffi::rkMOD_ID_E_RK_ID_VENC, 0, 4));
    }
}
