use std::rc::Rc;

pub(crate) use crate::backend::mb::{MbFrameInner, MemBufferInner, MemBufferPoolInner};
use crate::{Error, PixelFormat, RockitMpi};

pub struct MemBufferPool<'a> {
    inner: MemBufferPoolInner,
    _mpi: &'a RockitMpi,
}

impl<'a> MemBufferPool<'a> {
    pub(crate) fn new(
        mpi: &'a RockitMpi, buf_size: u32,
    ) -> Result<MemBufferPool<'a>, Error> {
        MemBufferPoolInner::new(buf_size)
            .map(|inner| MemBufferPool { _mpi: mpi, inner })
    }

    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    pub fn get_buffer(&self, size: u32) -> Result<MemBuffer<'_>, Error> {
        self.inner.get_buffer(size)
            .map(|inner| MemBuffer { _pool: self, inner })
    }

    pub fn into_owned(self) -> MemBufferPoolOwned {
        MemBufferPoolOwned {
            _mpi: self._mpi.clone(),
            inner: Rc::new(self.inner),
        }
    }
}

pub struct MemBufferPoolOwned {
    inner: Rc<MemBufferPoolInner>,
    _mpi: RockitMpi,
}

impl MemBufferPoolOwned {
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    pub fn get_buffer(&self, size: u32) -> Result<MemBufferOwned, Error> {
        self.inner.get_buffer(size)
            .map(|inner| MemBufferOwned {
                inner: inner,
                _pool: Rc::clone(&self.inner),
                _mpi: self._mpi.clone(),
            })
    }
}

pub struct MemBuffer<'a> {
    inner: MemBufferInner,
    _pool: &'a MemBufferPool<'a>,
}

impl<'a> MemBuffer<'a> {
    pub fn data(&self) -> Result<&[u8], Error> {
        self.inner.data()
    }

    pub fn data_mut(&mut self) -> Result<&mut [u8], Error> {
        self.inner.data_mut()
    }

    pub fn new_frame(
        &self, pixel_format: PixelFormat, width: u16, height: u16
    ) -> MbFrame<'_> {
        MbFrame {
            _buf: self,
            inner: MbFrameInner::new(&self.inner, pixel_format, width, height),
        }
    }
}

pub struct MemBufferOwned {
    inner: MemBufferInner,
    _pool: Rc<MemBufferPoolInner>,
    _mpi: RockitMpi,
}

impl MemBufferOwned {
    pub fn data(&self) -> Result<&[u8], Error> {
        self.inner.data()
    }

    pub fn data_mut(&mut self) -> Result<&mut [u8], Error> {
        self.inner.data_mut()
    }

    pub fn new_frame(
        &self, pixel_format: PixelFormat, width: u16, height: u16
    ) -> MbFrameOwned<'_> {
        MbFrameOwned {
            _mpi: self._mpi.clone(),
            _pool: Rc::clone(&self._pool),
            _buf: &self.inner,
            inner: MbFrameInner::new(&self.inner, pixel_format, width, height),
        }
    }
}

pub struct MbFrame<'a> {
    pub(crate) inner: MbFrameInner,
    _buf: &'a MemBuffer<'a>,
}

pub struct MbFrameOwned<'a> {
    pub(crate) inner: MbFrameInner,
    _buf: &'a MemBufferInner,
    _pool: Rc<MemBufferPoolInner>,
    _mpi: RockitMpi,
}
