use std::rc::Rc;
use std::time::Duration;

pub(crate) use crate::backend::vi::{CameraInner, ViChannelInner, ViFrameInner};
use crate::{Error, RockitMpi};

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default)]
pub enum CameraId {
    #[default]
    Zero = 0,
    One = 1,
    Two = 2,
}

impl TryFrom<u8> for CameraId {
    type Error = Error;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Ok(match value {
            0 => Self::Zero,
            1 => Self::One,
            2 => Self::Two,
            _ => return Err(Error::InvalidCameraId { id: value }),
        })
    }
}

pub struct CameraOwned {
    inner: Rc<CameraInner>,
    _mpi: RockitMpi,
}

impl CameraOwned {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn pipe(&self) -> ViPipeOwned {
        ViPipeOwned {
            _mpi: self._mpi.clone(),
            camera: Rc::clone(&self.inner),
            id: self.inner.pipe_id(),
        }
    }
}

pub struct Camera<'a> {
    inner: CameraInner,
    _mpi: &'a RockitMpi,
}

impl<'a> Camera<'a> {
    pub(crate) fn new(mpi: &'a RockitMpi, camera_id: CameraId) -> Result<Self, Error> {
        let resource = mpi.cameras.acqure_specific(camera_id as usize)?;
        let inner = CameraInner::new(resource, mpi.context())?;
        Ok(Self { _mpi: mpi, inner })
    }

    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn pipe(&self) -> ViPipe<'_> {
        ViPipe::new(self, self.inner.pipe_id())
    }

    pub fn into_owned(self) -> CameraOwned {
        CameraOwned {
            _mpi: self._mpi.clone(),
            inner: Rc::new(self.inner),
        }
    }
}

pub struct ViPipe<'a> {
    _dev: &'a Camera<'a>,
    id: i32,
}

pub struct ViPipeOwned {
    id: i32,
    camera: Rc<CameraInner>,
    _mpi: RockitMpi,
}

impl ViPipeOwned {
    pub fn id(&self) -> i32 {
        self.id
    }

    pub fn create_channel(
        &self, channel_id: u8, width: u16, height: u16
    ) -> Result<ViChannelOwned, Error> {
        ViChannelInner::new(self.id, channel_id, width, height)
            .map(|inner| ViChannelOwned {
                _mpi: self._mpi.clone(),
                camera: Rc::clone(&self.camera),
                inner: Rc::new(inner),
            })
    } 
}

impl<'a> ViPipe<'a> {
    fn new(dev: &'a Camera<'a>, id: i32) -> Self {
        Self { _dev: dev, id }
    }

    pub fn id(&self) -> i32 {
        self.id
    }

    pub fn create_channel(
        &self, channel_id: u8, width: u16, height: u16
    ) -> Result<ViChannel<'_>, Error> {
        ViChannelInner::new(self.id, channel_id, width, height)
            .map(|inner| ViChannel { pipe: self, inner })
    } 
}

pub struct ViChannelOwned {
    pub(crate) inner: Rc<ViChannelInner>,
    pub(crate) camera: Rc<CameraInner>,
    _mpi: RockitMpi,
}

impl ViChannelOwned {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn pipe_id(&self) -> i32 {
        self.inner.pipe_id()
    }

    pub fn get_frame(&self, timeout: Duration) -> Result<ViFrameOwned, Error> {
        self.inner.get_frame(timeout)
            .map(|inner| ViFrameOwned {
                _mpi: self._mpi.clone(),
                _camera: Rc::clone(&self.camera),
                _channel: Rc::clone(&self.inner),
                inner,
            })
    }
}

pub struct ViChannel<'a> {
    pipe: &'a ViPipe<'a>,
    inner: ViChannelInner,
}

impl<'a> ViChannel<'a> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn pipe_id(&self) -> i32 {
        self.pipe.id
    }

    pub fn get_frame(&self, timeout: Duration) -> Result<ViFrame<'_>, Error> {
        self.inner.get_frame(timeout)
            .map(|inner| ViFrame { _channel: self, inner })
    }
}

pub struct ViFrame<'a> {
    inner: ViFrameInner,
    _channel: &'a ViChannel<'a>,
}

impl<'a> ViFrame<'a> {
    pub fn width(&self) -> u32 {
        self.inner.width()
    }

    pub fn height(&self) -> u32 {
        self.inner.height()
    }

    pub fn data(&self) -> Result<&[u8], Error> {
        self.inner.data()
    }
}

pub struct ViFrameOwned {
    inner: ViFrameInner,
    _channel: Rc<ViChannelInner>,
    _camera: Rc<CameraInner>,
    _mpi: RockitMpi,
}

impl ViFrameOwned {
    pub fn width(&self) -> u32 {
        self.inner.width()
    }

    pub fn height(&self) -> u32 {
        self.inner.height()
    }

    pub fn data(&self) -> Result<&[u8], Error> {
        self.inner.data()
    }
}
