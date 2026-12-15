//! Textures that two processes can both use: the guest renders into them, the host samples them.
//!
//! wgpu has no portable call for this, so each platform has a small backend that creates (or
//! opens) the native texture with the operating system's sharing mechanism and then hands it to
//! wgpu through `create_texture_from_hal`. From there on it is an ordinary `wgpu::Texture`.
//!
//! | Platform | Native object | What crosses the channel |
//! |---|---|---|
//! | Linux | Vulkan image on exportable memory | an opaque file descriptor (SCM_RIGHTS) |
//! | Windows | Direct3D 12 committed resource on a shared heap | an NT handle value |
//! | macOS | Metal texture backed by an IOSurface | the IOSurface id |
//!
//! Both sides must be on the same GPU, with the same backend. The answer to `session.hello` tells
//! the guest which.

use std::fmt;

use crate::protocol::TextureHandle;
use crate::transport::desktop::Fd;

#[cfg(all(unix, not(target_vendor = "apple")))]
mod vulkan;
#[cfg(all(unix, not(target_vendor = "apple")))]
use vulkan as backend;

#[cfg(windows)]
mod dx12;
#[cfg(windows)]
use dx12 as backend;

#[cfg(target_os = "macos")]
mod metal;
#[cfg(target_os = "macos")]
use metal as backend;

/// The backend textures are shared on, on this platform: Direct3D 12 on Windows, Metal on macOS,
/// Vulkan elsewhere. A host's window draws on it, and the guest opens a device of it.
pub const BACKEND: wgpu::Backends = if cfg!(windows) {
    wgpu::Backends::DX12
} else if cfg!(target_vendor = "apple") {
    wgpu::Backends::METAL
} else {
    wgpu::Backends::VULKAN
};

/// The one pixel format shared textures use. BGRA because it is the format every platform's
/// sharing mechanism is happiest with (it is what IOSurface and DXGI swap chains use natively).
/// egui draws gamma-space colour into it, and the host's egui samples it the same way.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// How many textures a guest keeps: one on the host's screen, one being drawn, one spare so a
/// frame is never held up waiting for the host to release the last.
pub const POOL_SIZE: usize = 3;

#[derive(Debug)]
pub struct SurfaceError(pub String);

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SurfaceError {}

pub(crate) fn err<T>(message: impl Into<String>) -> Result<T, SurfaceError> {
    Err(SurfaceError(message.into()))
}

/// The usages both sides declare. They are the same on purpose: on Vulkan an imported image must
/// be created with exactly the parameters of the exported one.
pub(crate) const USAGES: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

/// The same usages in wgpu-hal's vocabulary. Only the Vulkan backend builds a hal descriptor.
#[cfg(all(unix, not(target_vendor = "apple")))]
pub(crate) const HAL_USES: wgpu::TextureUses =
    wgpu::TextureUses::COLOR_TARGET.union(wgpu::TextureUses::RESOURCE).union(wgpu::TextureUses::COPY_SRC).union(wgpu::TextureUses::COPY_DST);

pub(crate) fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

pub(crate) fn descriptor(width: u32, height: u32) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some("craft-dock shared texture"),
        size: extent(width, height),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: USAGES,
        view_formats: &[],
    }
}

/// One shared texture as wgpu sees it.
pub struct SharedTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

impl SharedTexture {
    pub(crate) fn new(texture: wgpu::Texture) -> Self {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { texture, view }
    }
}

/// What the guest gets from [`export_pool`]: its textures, and what to send the host.
pub struct ExportedPool {
    pub textures: Vec<SharedTexture>,
    pub handles: Vec<TextureHandle>,
    /// Descriptors to attach to the `texture.added` notes, one each (Linux only; empty elsewhere). They are
    /// closed here once sent: the host's copies keep the memory alive on its side.
    pub fds: Vec<Fd>,
    /// Keeps platform resources that must outlive the textures (Windows share handles).
    pub(crate) _keep: backend::Keep,
}

/// Guest side: create `count` textures of this size that the host can open.
pub fn export_pool(device: &wgpu::Device, width: u32, height: u32, count: usize) -> Result<ExportedPool, SurfaceError> {
    if width == 0 || height == 0 {
        return err("a shared texture cannot be empty");
    }
    backend::export_pool(device, width, height, count)
}

/// Where the host finds the guest's handles. Only Windows needs the guest process itself.
pub struct ImportSource<'a> {
    pub guest: &'a std::process::Child,
}

/// Host side: open the textures a guest announced in `texture.added`.
pub fn import_pool(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    handles: &[TextureHandle],
    fds: Vec<Fd>,
    source: &ImportSource<'_>,
) -> Result<Vec<SharedTexture>, SurfaceError> {
    if width == 0 || height == 0 {
        return err("a shared texture cannot be empty");
    }
    backend::import_pool(device, width, height, handles, fds, source)
}
