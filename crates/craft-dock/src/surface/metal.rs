//! macOS: Metal textures backed by an IOSurface, found in the other process by its id.
//!
//! Both processes create a Metal texture over the same IOSurface, so they share the pixels with
//! no copy. The guest creates the surface; the host looks it up by id.
//!
//! PROTOTYPE SHORTCUT: lookup by id needs the surface to be created "global", a property Apple
//! deprecated long ago in favour of passing a Mach port (`IOSurfaceCreateMachPort`) or an XPC
//! object. It is the smallest thing that can work without Mach IPC between host and guest, and
//! it is the first thing to replace: any process of the same user that guesses the id can open
//! a global surface. See the README.
//!
//! IOSurface and CoreFoundation are called through hand-written declarations (a dozen C
//! functions) rather than a binding crate, to keep the dependency set to what wgpu already has.
//!
//! Hence the `unsafe_code` allowance on this module (the crate denies it, see Cargo.toml): creating and looking up IOSurfaces, making Metal textures over them, and wrapping those for wgpu (`create_texture_from_hal`) have no safe API.

#![allow(unsafe_code)]

use std::ffi::c_void;

use objc2::encode::{Encoding, RefEncode};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTexture, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage};
use wgpu::hal;
use wgpu::hal::api::Metal;

use super::{ExportedPool, FORMAT, ImportSource, SharedTexture, SurfaceError, descriptor, err};
use crate::protocol::TextureHandle;
use crate::transport::desktop::Fd;

/// Nothing extra to keep alive: each Metal texture retains its IOSurface.
pub struct Keep;

/// `struct __IOSurface`, only ever seen behind a pointer.
#[repr(C)]
struct IOSurface {
    _private: [u8; 0],
}

// SAFETY: this is the Objective-C type encoding of `IOSurfaceRef`.
unsafe impl RefEncode for IOSurface {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__IOSurface", &[]));
}

/// The CoreFoundation callback tables, used only by address.
#[repr(C)]
struct Opaque {
    _private: [u8; 0],
}

type CFTypeRef = *const c_void;

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    static kIOSurfaceWidth: CFTypeRef;
    static kIOSurfaceHeight: CFTypeRef;
    static kIOSurfaceBytesPerElement: CFTypeRef;
    static kIOSurfacePixelFormat: CFTypeRef;
    static kIOSurfaceIsGlobal: CFTypeRef;

    fn IOSurfaceCreate(properties: CFTypeRef) -> *mut IOSurface;
    fn IOSurfaceLookup(id: u32) -> *mut IOSurface;
    fn IOSurfaceGetID(surface: *mut IOSurface) -> u32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Opaque;
    static kCFTypeDictionaryValueCallBacks: Opaque;
    static kCFBooleanTrue: CFTypeRef;

    fn CFDictionaryCreateMutable(allocator: CFTypeRef, capacity: isize, keys: *const Opaque, values: *const Opaque) -> *mut c_void;
    fn CFDictionarySetValue(dictionary: *mut c_void, key: CFTypeRef, value: CFTypeRef);
    fn CFNumberCreate(allocator: CFTypeRef, number_type: isize, value: *const c_void) -> CFTypeRef;
    fn CFRelease(object: CFTypeRef);
}

/// `kCFNumberSInt32Type`.
const CF_NUMBER_SINT32: isize = 3;
/// The four-character code `'BGRA'`.
const PIXEL_FORMAT_BGRA: i32 = 0x4247_5241;

/// An IOSurface reference we own (+1), released on drop.
struct Surface(*mut IOSurface);

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: we hold one reference to a live IOSurface.
        unsafe { CFRelease(self.0 as CFTypeRef) };
    }
}

fn create_surface(width: u32, height: u32) -> Result<Surface, SurfaceError> {
    // SAFETY: plain CoreFoundation calls with valid arguments; every object created here is
    // released before returning, except the surface, which the caller owns.
    unsafe {
        let properties = CFDictionaryCreateMutable(std::ptr::null(), 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
        if properties.is_null() {
            return err("CFDictionaryCreateMutable failed");
        }
        let set_number = |key: CFTypeRef, value: i32| {
            let number = CFNumberCreate(std::ptr::null(), CF_NUMBER_SINT32, (&value as *const i32).cast());
            if !number.is_null() {
                CFDictionarySetValue(properties, key, number);
                CFRelease(number);
            }
        };
        set_number(kIOSurfaceWidth, width as i32);
        set_number(kIOSurfaceHeight, height as i32);
        set_number(kIOSurfaceBytesPerElement, 4);
        set_number(kIOSurfacePixelFormat, PIXEL_FORMAT_BGRA);
        CFDictionarySetValue(properties, kIOSurfaceIsGlobal, kCFBooleanTrue);
        let surface = IOSurfaceCreate(properties as CFTypeRef);
        CFRelease(properties as CFTypeRef);
        if surface.is_null() {
            return err("IOSurfaceCreate failed");
        }
        Ok(Surface(surface))
    }
}

fn not_metal<T>() -> Result<T, SurfaceError> {
    err("the wgpu device is not on the Metal backend")
}

/// A wgpu texture over `surface`. The Metal texture retains the surface.
fn wrap(device: &wgpu::Device, surface: &Surface, width: u32, height: u32) -> Result<SharedTexture, SurfaceError> {
    let hal_texture = {
        // SAFETY: the raw device is used only while the guard is alive.
        let Some(hal_device) = (unsafe { device.as_hal::<Metal>() }) else { return not_metal() };
        let metal_device: &ProtocolObject<dyn MTLDevice> = hal_device.raw_device();

        // The storage mode is left at the platform default, which is the one an IOSurface-backed
        // texture needs on both Apple silicon and Intel.
        #[allow(unused_unsafe)]
        let raw: Option<Retained<ProtocolObject<dyn MTLTexture>>> = unsafe {
            let descriptor = MTLTextureDescriptor::new();
            descriptor.setTextureType(MTLTextureType::Type2D);
            descriptor.setWidth(width as usize);
            descriptor.setHeight(height as usize);
            descriptor.setMipmapLevelCount(1);
            descriptor.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            // -[MTLDevice newTextureWithDescriptor:iosurface:plane:]
            msg_send![metal_device, newTextureWithDescriptor: &*descriptor, iosurface: surface.0, plane: 0usize]
        };
        let Some(raw) = raw else { return err("Metal could not create a texture over the IOSurface") };
        // SAFETY: `raw` is a 2D BGRA texture of this size with one mip level and one layer.
        unsafe { hal::metal::Device::texture_from_raw(raw, FORMAT, MTLTextureType::Type2D, 1, 1, hal::CopyExtent { width, height, depth: 1 }, None) }
    };
    // SAFETY: created on this device and matching the descriptor. Metal has no layouts to track.
    let texture = unsafe { device.create_texture_from_hal::<Metal>(hal_texture, &descriptor(width, height), wgpu::TextureUses::UNINITIALIZED) };
    Ok(SharedTexture::new(texture))
}

pub fn export_pool(device: &wgpu::Device, width: u32, height: u32, count: usize) -> Result<ExportedPool, SurfaceError> {
    let mut textures = Vec::with_capacity(count);
    let mut handles = Vec::with_capacity(count);
    for _ in 0..count {
        let surface = create_surface(width, height)?;
        // SAFETY: `surface.0` is a live IOSurface.
        let id = unsafe { IOSurfaceGetID(surface.0) };
        textures.push(wrap(device, &surface, width, height)?);
        handles.push(TextureHandle::IoSurfaceGlobal { id });
    }
    Ok(ExportedPool { textures, handles, fds: Vec::new(), _keep: Keep })
}

pub fn import_pool(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    handles: &[TextureHandle],
    _fds: Vec<Fd>,
    _source: &ImportSource<'_>,
) -> Result<Vec<SharedTexture>, SurfaceError> {
    let mut textures = Vec::with_capacity(handles.len());
    for handle in handles {
        let TextureHandle::IoSurfaceGlobal { id } = *handle else {
            return err("the guest sent a texture handle of another platform");
        };
        // SAFETY: IOSurfaceLookup returns a new reference, or null when no such surface exists.
        let surface = unsafe { IOSurfaceLookup(id) };
        if surface.is_null() {
            return err(format!("IOSurface {id} was not found; global lookup may be unavailable on this system"));
        }
        let surface = Surface(surface);
        textures.push(wrap(device, &surface, width, height)?);
    }
    Ok(textures)
}
