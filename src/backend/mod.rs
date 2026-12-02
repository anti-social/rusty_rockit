//! The vendor side of the crate: every FFI call lives in a backend module.
//!
//! The public modules (`vi`, `vpss`, `venc`, `mb`) hold the typestate and the
//! borrowed/owned wrappers and stay free of `unsafe`. Each backend provides the
//! same crate-private items with the same signatures: `SysContext`, `sys_init`, `sys_exit`,
//! `bind`, `unbind`, `pixel_format`, the `MAX_*` limits and the `*Inner` types
//! in its `vi`, `vpss`, `venc` and `mb` modules. Exactly one backend is
//! compiled in, selected by a cargo feature.

#[cfg(not(any(feature = "rockit", feature = "goke")))]
compile_error!("enable a backend with a cargo feature: `rockit` or `goke`");
#[cfg(all(feature = "rockit", feature = "goke"))]
compile_error!(
    "the `rockit` and `goke` backends are exclusive, \
     build goke with `--no-default-features --features goke`"
);

#[cfg(feature = "rockit")]
pub(crate) mod rockit;
#[cfg(feature = "rockit")]
pub(crate) use rockit::*;

#[cfg(feature = "goke")]
pub(crate) mod goke;
#[cfg(all(feature = "goke", not(feature = "rockit")))]
pub(crate) use goke::*;

/// One side of a binding between modules, the data flows from the source to
/// the destination. Each backend maps it to its `MPP_CHN_S`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Endpoint {
    Vi { pipe: i32, channel: i32 },
    /// As a destination a group is fed as a whole: `channel` is 0.
    Vpss { group: i32, channel: i32 },
    Venc { channel: i32 },
}
