//! Opt-in offline companion export; not registered with CAD or installed UI.
#[cfg(unix)]
#[path = "penumbra_caustic_camera/oidn_preview_backend.rs"]
#[allow(dead_code)]
mod oidn;
#[cfg(unix)]
use solidcraft_render::job::{
    CancelToken, ErrorCode, JobError,
    master_derivative::{MAX_DERIVATIVE_PIXELS, filter_native_master},
};
#[cfg(unix)]
use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
};

#[cfg(unix)]
fn publish(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let temporary = parent.join(format!(".penumbra-derivative-{}", std::process::id()));
    let mut f = OpenOptions::new().create_new(true).write(true).open(&temporary)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::hard_link(&temporary, path)
    })();
    let _ = fs::remove_file(temporary);
    result
}
#[cfg(unix)]
fn main() -> Result<(), Box<dyn Error>> {
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 6 {
        return Err("usage: penumbra_oidn_derivative WIDTH HEIGHT RAW.exr NEW.exr /path/to/oidnDenoise".into());
    }
    let w: u32 = a[1].to_str().ok_or("width")?.parse()?;
    let h: u32 = a[2].to_str().ok_or("height")?.parse()?;
    let out = Path::new(&a[4]);
    if out.symlink_metadata().is_ok() {
        return Err("derivative destination already exists".into());
    }
    let k = Path::new(&a[5]);
    if !k.is_absolute() || !k.is_file() {
        return Err("supply a verified absolute OIDN executable".into());
    }
    let cap = (MAX_DERIVATIVE_PIXELS * 16 + 20_480) as u64;
    let mut raw = Vec::new();
    fs::File::open(&a[3])?.take(cap + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > cap {
        return Err("raw native EXR exceeds the derivative input limit".into());
    }
    let c = CancelToken::default();
    let result = filter_native_master(&raw, w, h, &c, |size, rgb, cancel| {
        oidn::filter_bounded(k, size, rgb, MAX_DERIVATIVE_PIXELS, || cancel.is_cancelled())
            .map_err(|e| JobError::new(ErrorCode::Internal, format!("offline OIDN CPU filter did not produce output: {e}")))
    })?;
    publish(out, result.exr())?;
    println!("native companion; {w}x{h}; protected pixels={}; unmodified raw master", result.protected_pixels());
    Ok(())
}

#[cfg(not(unix))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("The offline OIDN derivative tool is supported only on Unix.".into())
}
