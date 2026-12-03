use std::marker::PhantomData;
use std::rc::Rc;
use std::time::Duration;

pub(crate) use crate::backend::vpss::{VpssChannelInner, VpssFrameInner, VpssGroupInner};
use crate::backend::Endpoint;
use crate::{ChannelBind, Error, PixelFormat, RockitMpi};
use crate::mb::{MbFrame, MbFrameOwned};
use crate::vi::{CameraInner, ViChannel, ViChannelInner, ViChannelOwned};

#[derive(Debug, Clone, Copy)]
pub struct VpssGroupConfig {
    pub pixel_format: PixelFormat,
    pub max_width: u16,
    pub max_height: u16,
    pub frame_rate: FrameRateControl,
}

#[derive(Debug, Clone, Copy)]
pub struct VpssChannelConfig {
    pub pixel_format: PixelFormat,
    pub width: u16,
    pub height: u16,
    pub frame_rate: FrameRateControl,
    pub mirror: bool,
    pub flip: bool,
    pub queue_size: u8,
    pub frame_buffer_count: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct FrameRateControl {
    pub src: u8,
    pub dst: u8,
}

pub mod state {
    pub struct Initialized;
    pub struct Started;

    #[repr(u8)]
    pub(crate) enum Runtime {
        Initialized,
        Started,
    }
}

/// VI feeds the whole group: as a bind destination VPSS is addressed by the group
/// id with channel 0.
fn bind_vi(group: &VpssGroupInner, vi_pipe_id: i32, vi_channel_id: i32) -> Result<ChannelBind, Error> {
    ChannelBind::new(
        Endpoint::Vi { pipe: vi_pipe_id, channel: vi_channel_id },
        Endpoint::Vpss { group: group.id(), channel: 0 },
    )
}

pub struct VpssGroup<'a, S> {
    inner: VpssGroupInner,
    _mpi: &'a RockitMpi,
    _marker: PhantomData<S>,
}

impl<'a, S> VpssGroup<'a, S> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn channel(
        &'a self, cfg: &VpssChannelConfig
    ) -> Result<VpssChannel<'a, channel_state::Disabled>, Error> {
        self.inner.channel(cfg)
            .map(|inner| VpssChannel {
                inner,
                group: &self.inner,
                _mpi: &self._mpi,
                _marker: PhantomData,
            })
    }    
}

impl<'a> VpssGroup<'a, state::Initialized> {
    pub(crate) fn new(
        mpi: &'a RockitMpi, cfg: &VpssGroupConfig
    ) -> Result<VpssGroup<'a, state::Initialized>, Error> {
        VpssGroupInner::new(mpi.vpss_groups.acqure()?, cfg, mpi.context())
            .map(|inner| VpssGroup {
                inner: inner,
                _mpi: mpi,
                _marker: PhantomData,
            })
    }

    pub fn start(self) -> Result<VpssGroup<'a, state::Started>, Error> {
        self.inner.start()?;
        Ok(VpssGroup {
            inner: self.inner,
            _mpi: self._mpi,
            _marker: PhantomData,
        })
    }

    pub fn into_owned(self) -> VpssGroupOwned<state::Initialized> {
        VpssGroupOwned {
            inner: Rc::new(self.inner),
            _mpi: self._mpi.clone(),
            _marker: self._marker,
        }
    }
}

impl<'a> VpssGroup<'a, state::Started> {
    pub fn send_frame(
        &self, pipe_id: u8, frame: &mut MbFrame, timeout: Duration
    ) -> Result<(), Error> {
        self.inner.send_frame(pipe_id as i32, &mut frame.inner, timeout)
    }

    pub fn bind_vi<'s, 'b>(
        &'s self, vi_channel: &'b ViChannel
    ) -> Result<VpssViBind<'s, 'b>, Error> {
        bind_vi(&self.inner, vi_channel.pipe_id(), vi_channel.id())
            .map(|inner| VpssViBind {
                _inner: inner,
                _group: &self.inner,
                _vi_channel: vi_channel,
            })
    }
}

pub struct VpssGroupOwned<S> {
    inner: Rc<VpssGroupInner>,
    _mpi: RockitMpi,
    _marker: PhantomData<S>,
}

impl<S> VpssGroupOwned<S> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn channel(
        &self, cfg: &VpssChannelConfig
    ) -> Result<VpssChannelOwned<channel_state::Disabled>, Error> {
        self.inner.channel(cfg)
            .map(|inner| VpssChannelOwned {
                inner: Rc::new(inner),
                group: Rc::clone(&self.inner),
                _mpi: self._mpi.clone(),
                _marker: PhantomData,
            })
    }    
}

impl VpssGroupOwned<state::Initialized> {
    pub fn start(self) -> Result<VpssGroupOwned<state::Started>, Error> {
        self.inner.start()?;
        Ok(VpssGroupOwned {
            inner: self.inner,
            _mpi: self._mpi,
            _marker: PhantomData,
        })
    }
}

impl VpssGroupOwned<state::Started> {
    pub fn send_frame(
        &self, pipe_id: u8, frame: &mut MbFrameOwned, timeout: Duration
    ) -> Result<(), Error> {
        self.inner.send_frame(pipe_id as i32, &mut frame.inner, timeout)
    }

    pub fn bind_vi(&self, vi_channel: &ViChannelOwned) -> Result<VpssViBindOwned, Error> {
        bind_vi(&self.inner, vi_channel.pipe_id(), vi_channel.id())
            .map(|inner| VpssViBindOwned {
                _inner: inner,
                _group: Rc::clone(&self.inner),
                _vi_channel: Rc::clone(&vi_channel.inner),
                _camera: Rc::clone(&vi_channel.camera),
                _mpi: self._mpi.clone(),
            })
    }
}

pub mod channel_state {
    pub struct Disabled;
    pub struct Enabled;

    #[repr(u8)]
    pub(crate) enum Runtime {
        Disabed,
        Enabled,
    }
}

pub struct VpssChannel<'a, S> {
    pub(crate) inner: VpssChannelInner,
    pub(crate) group: &'a VpssGroupInner,
    _mpi: &'a RockitMpi,
    _marker: PhantomData<S>,
}

impl<'a, S> VpssChannel<'a, S> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn group_id(&self) -> i32 {
        self.inner.group_id()
    }
}

impl<'a> VpssChannel<'a, channel_state::Disabled> {
    pub fn enable(self) -> Result<VpssChannel<'a, channel_state::Enabled>, Error> {
        self.inner.enable()?;
        Ok(VpssChannel {
            inner: self.inner,
            group: &self.group,
            _mpi: &self._mpi,
            _marker: PhantomData,
        })
    }
}

impl<'a> VpssChannel<'a, channel_state::Enabled> {
    pub fn get_frame(&'a self, timeout: Duration) -> Result<VpssFrame<'a>, Error> {
        self.inner.get_frame(timeout)
            .map(|inner| VpssFrame {
                inner,
                _channel: &self.inner,
                _group: &self.group,
                _mpi: self._mpi.clone(),
            })
    }

    pub fn disable(self) -> Result<VpssChannel<'a, channel_state::Disabled>, Error> {
        self.inner.disable()?;
        Ok(VpssChannel {
            inner: self.inner,
            group: &self.group,
            _mpi: &self._mpi,
            _marker: PhantomData,
        })
    }
}

pub struct VpssChannelOwned<S> {
    pub(crate) inner: Rc<VpssChannelInner>,
    pub(crate) group: Rc<VpssGroupInner>,
    _mpi: RockitMpi,
    _marker: PhantomData<S>,
}

impl<S> VpssChannelOwned<S> {
    pub fn id(&self) -> i32 {
        self.inner.id()
    }

    pub fn group_id(&self) -> i32 {
        self.inner.group_id()
    }
    
    pub fn enable(self) -> Result<VpssChannelOwned<channel_state::Enabled>, Error> {
        self.inner.enable()?;
        Ok(VpssChannelOwned {
            inner: self.inner,
            group: self.group,
            _mpi: self._mpi,
            _marker: PhantomData,
        })
    }
}

impl VpssChannelOwned<channel_state::Enabled> {
    pub fn get_frame(&self, timeout: Duration) -> Result<VpssFrameOwned, Error> {
        self.inner.get_frame(timeout)
            .map(|inner| VpssFrameOwned {
                inner,
                _channel: Rc::clone(&self.inner),
                _group: Rc::clone(&self.group),
                _mpi: self._mpi.clone(),
            })
    }

    pub fn disable(self) -> Result<VpssChannelOwned<channel_state::Disabled>, Error> {
        self.inner.disable()?;
        Ok(VpssChannelOwned {
            inner: Rc::clone(&self.inner),
            group: Rc::clone(&self.group),
            _mpi: self._mpi.clone(),
            _marker: PhantomData,
        })
    }
}

/// Binding of a VI channel to a VPSS group. Frames are taken from the group's channels.
/// Unbinds on drop.
pub struct VpssViBind<'a, 'b> {
    _inner: ChannelBind,
    _group: &'a VpssGroupInner,
    _vi_channel: &'b ViChannel<'b>,
}

pub struct VpssViBindOwned {
    // Unbind before the group and the VI channel are dropped
    _inner: ChannelBind,
    _group: Rc<VpssGroupInner>,
    _vi_channel: Rc<ViChannelInner>,
    _camera: Rc<CameraInner>,
    _mpi: RockitMpi,
}

pub struct VpssFrame<'a> {
    inner: VpssFrameInner,
    _channel: &'a VpssChannelInner,
    _group: &'a VpssGroupInner,
    _mpi: RockitMpi,
}

impl<'a> VpssFrame<'a> {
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

pub struct VpssFrameOwned {
    inner: VpssFrameInner,
    _channel: Rc<VpssChannelInner>,
    _group: Rc<VpssGroupInner>,
    _mpi: RockitMpi,
}

impl VpssFrameOwned {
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
