#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
// Empty C structs (VENC_STREAM_ADVANCE_INFO_JPEG_S, ...) become zero-sized,
// which matches GCC's layout but trips the lint
#![allow(improper_ctypes)]
// In bindgen's bitfield accessors
#![allow(unnecessary_transmutes)]

// One bindgen run over all enabled headers: the MPI and ISP headers share
// types (VI_PIPE, SIZE_S, ...) that would be incompatible if generated twice.
include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
