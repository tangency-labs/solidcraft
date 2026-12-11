//! Opt-in pilot backend for MatchedMattePreview::protected_derivative.
//! Uses a locally supplied OIDN executable; not linked to app or default jobs.
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

const LIMIT: usize = 65_536;
static SEQ: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> io::Result<Self> {
        for _ in 0..64 {
            let path = std::env::temp_dir().join(format!("penumbra-oidn-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("could not create private OIDN scratch directory"))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read_pfm(file: File, [w, h]: [usize; 2]) -> io::Result<Vec<[f32; 3]>> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "invalid OIDN PFM output");
    let mut file = BufReader::new(file);
    let mut line = Vec::new();
    for field in 0..3 {
        line.clear();
        (&mut file).take(64).read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            return Err(bad());
        }
        let value = std::str::from_utf8(&line).map_err(|_| bad())?.trim();
        if field == 0 && value != "PF" {
            return Err(bad());
        }
        if field == 1 && value.split_whitespace().collect::<Vec<_>>() != [w.to_string(), h.to_string()] {
            return Err(bad());
        }
        if field == 2 && value.parse::<f32>().ok() != Some(-1.) {
            return Err(bad());
        }
    }
    let mut image = vec![[0.; 3]; w * h];
    let mut byte = [0; 4];
    for row in image.chunks_exact_mut(w).rev() {
        for px in row {
            for c in px {
                file.read_exact(&mut byte)?;
                *c = f32::from_le_bytes(byte);
                if !c.is_finite() || *c < 0. {
                    return Err(bad());
                }
            }
        }
    }
    if file.read(&mut byte)? != 0 {
        return Err(bad());
    }
    Ok(image)
}

pub fn filter(executable: &Path, size: [usize; 2], rgb: &[[f32; 3]], should_stop: impl Fn() -> bool) -> io::Result<Vec<[f32; 3]>> {
    filter_bounded(executable, size, rgb, LIMIT, should_stop)
}
pub(super) fn filter_bounded(
    executable: &Path,
    size @ [w, h]: [usize; 2],
    rgb: &[[f32; 3]],
    limit: usize,
    should_stop: impl Fn() -> bool,
) -> io::Result<Vec<[f32; 3]>> {
    if !executable.is_absolute()
        || w == 0
        || h == 0
        || w.checked_mul(h) != Some(rgb.len())
        || limit > solidcraft_render::job::master_derivative::MAX_DERIVATIVE_PIXELS
        || rgb.len() > limit
        || rgb.iter().flatten().any(|c| !c.is_finite() || *c < 0.)
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected bounded nonnegative linear RGB and an absolute OIDN executable"));
    }
    if should_stop() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "OIDN cancelled"));
    }
    let dir = Scratch::new()?;
    let input = dir.0.join("color.pfm");
    let output = dir.0.join("denoised.pfm");
    {
        let mut file = BufWriter::new(File::create(&input)?);
        write!(file, "PF\n{w} {h}\n-1.0\n")?;
        for row in rgb.chunks_exact(w).rev() {
            for px in row {
                for c in px {
                    file.write_all(&c.to_le_bytes())?;
                }
            }
        }
        file.flush()?;
    }
    let mut child = Command::new(executable)
        .args(["-d", "cpu", "-q", "high", "--threads", "4", "--hdr"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        let stop = should_stop();
        let decision = if stop {
            Err(io::Error::new(io::ErrorKind::Interrupted, "OIDN cancelled"))
        } else if start.elapsed() >= Duration::from_secs(30) {
            Err(io::Error::new(io::ErrorKind::TimedOut, "OIDN exceeded 30 seconds"))
        } else {
            child.try_wait()
        };
        match decision {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Err(io::Error::other(format!("OIDN exited: {status}"))),
            Ok(None) => thread::sleep(Duration::from_millis(15)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        }
    }
    read_pfm(File::open(output)?, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_input_and_cancel_before_spawn() {
        let bin = Path::new("/does-not-exist");
        assert_eq!(filter(bin, [1, 1], &[[f32::NAN; 3]], || false).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(filter(bin, [1, 1], &[[1.; 3]], || true).unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn real_cpu_backend_reduces_hdr_noise() {
        let bin = PathBuf::from(std::env::var_os("PENUMBRA_OIDN_TEST").expect("point at a verified oidnDenoise binary"));
        let size = [96, 64];
        let raw: Vec<[f32; 3]> = (0_u32..(size[0] * size[1]) as u32)
            .map(|p| {
                let z = p.wrapping_mul(747796405).wrapping_add(2891336453);
                let z = ((z >> ((z >> 28) + 4)) ^ z).wrapping_mul(277803737);
                [2. + ((z >> 22) as f32 / 1023. - 0.5) * 1.5; 3]
            })
            .collect();
        let output = filter(&bin, size, &raw, || false).unwrap();
        let mse = |m: &[[f32; 3]]| m.iter().map(|p| (p[0] - 2.).powi(2)).sum::<f32>() / m.len() as f32;
        eprintln!("input MSE {:.6}; OIDN MSE {:.6}", mse(&raw), mse(&output));
        assert!(mse(&output) < 0.2 * mse(&raw));
        assert!(output.iter().all(|p| p[0] > 1.));
    }
}
