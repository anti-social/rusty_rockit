use std::cell::OnceCell;
use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

/// Raw bindings of the backend's MPI
#[cfg(feature = "rockit")]
pub use rockit_sys::mpi as ffi;
/// Raw bindings of the backend's MPI
#[cfg(all(feature = "goke", not(feature = "rockit")))]
pub use goke_sys as ffi;
use snafu::Snafu;

mod backend;
use backend::Endpoint;
#[cfg(feature = "aiq")]
pub use backend::rockit::aiq;
pub mod encoder;
pub use encoder::{CameraEncoder, SimpleEncoder};
pub mod mb;
use mb::MemBufferPool;
#[cfg(feature = "goke")]
pub mod sensor;
#[cfg(feature = "goke")]
pub use sensor::SensorConfig;
pub mod venc;
use venc::{VencChannel, VencConfig};
pub mod vi;
use vi::{Camera, CameraId};
use vpss::{VpssGroup, VpssGroupConfig};
pub mod vpss;
mod util;
pub use util::RatioU32;

/// Return code of a successful MPI call, the same for all backends
const MPI_SUCCESS: i32 = 0;

static MPI_SYS_INIT: Mutex<OnceCell<()>> = Mutex::new(OnceCell::new());

/// An error code returned by the vendor MPI. Rockit and the HiSilicon-derived
/// SDKs share the layout:
///
/// ```text
/// | 1 | app id: 7 bits | module: 8 bits | level: 3 bits | error id: 13 bits |
/// ```
///
/// The values of `module`, `level` and `id` are backend specific.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpiErr {
    pub id: u32,
    pub level: u32,
    pub module: u32,
}

impl MpiErr {
    pub const fn from_code(code: i32) -> Self {
        let id = (code & 0b0001_1111_1111_1111) as u32;
        let level = ((code >> 13) & 0b0111) as u32;
        let module = ((code >> 16) & 0b1111_1111) as u32;
        Self { id, level, module }
    }
}

#[non_exhaustive]
#[derive(Clone, Debug, Snafu)]
pub enum Error {
    #[snafu(display("MPI is already initialized"))]
    MpiAlreadyInitialized,
    #[snafu(display("Resource unavailable {name}: {id:?}"))]
    ResourceUnavailable { name: String, id: Option<usize> },
    #[snafu(display("Invalid camera id: {id}"))]
    InvalidCameraId { id: u8 },
    #[snafu(display("Invalid channel id: {id}"))]
    InvalidChannelId { id: u8 },
    #[snafu(display("Invalid frame pointer"))]
    InvalidFramePointer,
    #[snafu(display("Invalid pool id"))]
    CreatePool,
    #[snafu(display("Cannot get buffer"))]
    GetBuffer,
    #[snafu(display("MPI lock is poisoned"))]
    LockPoisoned,
    #[snafu(display("MPI error code: {err:?}"))]
    Mpi { err: MpiErr },
    #[snafu(display("Not supported by the backend: {what}"))]
    Unsupported { what: &'static str },
    /// A sensor configuration that can't be used (Goke)
    #[cfg(feature = "goke")]
    #[snafu(display("Sensor configuration: {reason}"))]
    SensorConfig { reason: String },
    #[snafu(display("{what}: {message}"))]
    Io { what: String, message: String },
}

/// Returns `Error::Mpi` from the enclosing function if the MPI call failed
macro_rules! mpi_check {
    ($fn:expr) => {
        let ret_code = $fn;
        if ret_code != crate::MPI_SUCCESS {
            log::debug!("{} failed: {:#x}", stringify!($fn), ret_code);
            return Err(crate::Error::Mpi { err: crate::MpiErr::from_code(ret_code) });
        }
    };
}
pub(crate) use mpi_check;

/// Logs a failed MPI call, for cleanup paths that can't return an error
macro_rules! mpi_log_err {
    ($fn:expr, $msg:literal) => {
        let ret_code = $fn;
        if ret_code != crate::MPI_SUCCESS {
            log::error!("{}: {}", $msg, ret_code);
        }
    };
}
pub(crate) use mpi_log_err;

struct ResourceState {
    available: BTreeSet<usize>,
    busy: HashSet<usize>,
}

#[derive(Clone)]
pub(crate) struct ResourceManager {
    name: String,
    state: Arc<Mutex<ResourceState>>,
}

impl ResourceManager {
    pub(crate) fn new(name: String, capacity: usize) -> Self {
        let mut available = BTreeSet::new();
        for i in 0..capacity {
            available.insert(i);
        }
        Self {
            name: name.to_string(),
            state: Arc::new(Mutex::new(ResourceState { available, busy: HashSet::new() })),
        }
    }

    pub(crate) fn acqure(&self) -> Result<AcquiredResource, Error> {
        let mut state = self.state.lock().map_err(|_| Error::LockPoisoned)?;
        let Some(id) = state.available.pop_first() else {
            return Err(Error::ResourceUnavailable { name: self.name.clone(), id: None });
        };
        state.busy.insert(id);
        Ok(AcquiredResource { id, resource: self.clone() })
    }

    pub(crate) fn acqure_specific(&self, id: usize) -> Result<AcquiredResource, Error> {
        let mut state = self.state.lock().map_err(|_| Error::LockPoisoned)?;
        if !state.available.remove(&id) {
            return Err(Error::ResourceUnavailable { name: self.name.clone(), id: Some(id) });
        }
        state.busy.insert(id);
        Ok(AcquiredResource { id, resource: self.clone() })
    }
    
    pub(crate) fn release(&self, id: usize) -> Result<(), Error> {
        let mut state = self.state.lock().map_err(|_| Error::LockPoisoned)?;
        if !state.busy.remove(&id) {
            return Err(Error::ResourceUnavailable { name: self.name.clone(), id: Some(id) });
        };
        state.available.insert(id);
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct AcquiredResource {
    id: usize,
    resource: ResourceManager,
}

impl Drop for AcquiredResource {
    fn drop(&mut self) {
        log::debug!("Releasing resource [name = {}, id = {}]", self.resource.name, self.id);
        if let Err(e) = self.resource.release(self.id) {
            log::error!(
                "Error releasing resource [name {}, id = {}]: {e}",
                self.resource.name, self.id
            );
        }
    }
}

/// MPI setup that has to be decided before anything is created
#[derive(Clone, Debug, Default)]
pub struct MpiConfig {
    /// The camera sensor, which the application brings up on Goke (Rockit
    /// finds it through V4L2, set up by the kernel). VI and VPSS take their
    /// buffers from common pools that are sized for it at init. Without a
    /// sensor there are no common pools, no camera and no VPSS; VENC and
    /// memory buffers still work.
    #[cfg(feature = "goke")]
    pub sensor: Option<SensorConfig>,
}

#[derive(Clone)]
pub struct RockitMpi {
    sys: Arc<RockitSysInner>,
    pub(crate) cameras: ResourceManager,
    pub(crate) venc_channels: ResourceManager,
    pub(crate) vpss_groups: ResourceManager,
}

impl RockitMpi {
    pub fn init() -> Result<Self, Error> {
        Self::init_with_config(&MpiConfig::default())
    }

    pub fn init_with_config(cfg: &MpiConfig) -> Result<Self, Error> {
        let mpi_sys_init = MPI_SYS_INIT.lock().unwrap();
        if mpi_sys_init.get().is_some() {
            return Err(Error::MpiAlreadyInitialized);
        }
        let context = backend::sys_init(cfg)?;
        let _ = mpi_sys_init.set(());
        Ok(Self {
            sys: Arc::new(RockitSysInner { context }),
            cameras: ResourceManager::new("camera".to_string(), backend::MAX_CAMERAS),
            venc_channels: ResourceManager::new(
                "venc_channel".to_string(), backend::MAX_VENC_CHANNELS
            ),
            vpss_groups: ResourceManager::new(
                "vpss_group".to_string(), backend::MAX_VPSS_GROUPS
            ),
        })
    }

    pub fn camera<'a>(&'a self, camera_id: CameraId) -> Result<Camera<'a>, Error> {
        Camera::new(self, camera_id)
    }

    /// What the backend set up at init
    pub(crate) fn context(&self) -> &backend::SysContext {
        &self.sys.context
    }

    pub fn venc_channel<'a>(
        &'a self, cfg: &VencConfig
    ) -> Result<VencChannel<'a, venc::state::Initialized>, Error> {
        VencChannel::with_resource(self, self.venc_channels.acqure()?, cfg)
    }

    pub fn pool<'a>(
        &'a self, buf_size: u32
    ) -> Result<MemBufferPool<'a>, Error> {
        MemBufferPool::new(self, buf_size)
    }

    pub fn vpss_group<'a>(
        &'a self, cfg: &VpssGroupConfig
    ) -> Result<VpssGroup<'a, vpss::state::Initialized>, Error> {
        VpssGroup::<vpss::state::Initialized>::new(self, cfg)
    }
}

struct RockitSysInner {
    context: backend::SysContext,
}

impl Drop for RockitSysInner {
    fn drop(&mut self) {
        log::info!("Exiting MPI");
        if let Err(e) = backend::sys_exit() {
            log::error!("Error exiting from MPI: {e}");
        }
        let mut mpi_sys_init = MPI_SYS_INIT.lock().unwrap();
        mpi_sys_init.take();
    }
}

/// A binding between modules, unbinds on drop
pub(crate) struct ChannelBind {
    src: Endpoint,
    dst: Endpoint,
}

impl Drop for ChannelBind {
    fn drop(&mut self) {
        log::debug!("Unbinding channels: {:?} -> {:?}", self.src, self.dst);
        if let Err(e) = backend::unbind(self.src, self.dst) {
            log::error!("Error unbinding channels: {e}");
        }
    }
}

impl ChannelBind {
    pub(crate) fn new(src: Endpoint, dst: Endpoint) -> Result<Self, Error> {
        backend::bind(src, dst)?;
        Ok(ChannelBind { src, dst })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PixelFormat {
    Nv12,
    Yuyv,
    Rgb24,
}

impl PixelFormat {
    pub fn bytes_per_pixel(&self) -> RatioU32 {
        use PixelFormat::*;

        match self {
            Nv12 => RatioU32::new(3, 2),
            Yuyv => 2.into(),
            Rgb24 => 3.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpi_err_from_code() {
        // app id | module 8 | level 4 | error id 7
        let err = MpiErr::from_code((0xA000_0000u32 | (8 << 16) | (4 << 13) | 7) as i32);
        assert_eq!(err, MpiErr { module: 8, level: 4, id: 7 });
    }

    #[test]
    fn resource_manager_acquires_lowest_free_id() {
        let manager = ResourceManager::new("test".to_string(), 3);
        let r0 = manager.acqure().unwrap();
        let r1 = manager.acqure().unwrap();
        assert_eq!((r0.id, r1.id), (0, 1));
        drop(r0);
        assert_eq!(manager.acqure().unwrap().id, 0);
    }

    #[test]
    fn resource_manager_exhaustion() {
        let manager = ResourceManager::new("test".to_string(), 2);
        let _r0 = manager.acqure().unwrap();
        let _r1 = manager.acqure().unwrap();
        assert!(matches!(
            manager.acqure(),
            Err(Error::ResourceUnavailable { id: None, .. })
        ));
    }

    #[test]
    fn resource_manager_specific() {
        let manager = ResourceManager::new("test".to_string(), 3);
        let r2 = manager.acqure_specific(2).unwrap();
        assert!(matches!(
            manager.acqure_specific(2),
            Err(Error::ResourceUnavailable { id: Some(2), .. })
        ));
        assert!(manager.acqure_specific(3).is_err());
        assert_eq!(manager.acqure().unwrap().id, 0);
        drop(r2);
        assert_eq!(manager.acqure_specific(2).unwrap().id, 2);
    }

    #[test]
    fn resource_manager_release_unknown_id() {
        let manager = ResourceManager::new("test".to_string(), 1);
        assert!(manager.release(0).is_err());
    }

    #[test]
    fn pixel_format_bytes_per_pixel() {
        assert_eq!((PixelFormat::Nv12.bytes_per_pixel() * 4).ceil(), 6);
        assert_eq!((PixelFormat::Yuyv.bytes_per_pixel() * 4).ceil(), 8);
        assert_eq!((PixelFormat::Rgb24.bytes_per_pixel() * 4).ceil(), 12);
    }
}
