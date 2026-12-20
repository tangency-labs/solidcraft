//! Optional CPU-specific STEP helpers for native x64 builds. No pins means no
//! subprocess or file probe. A missing or incompatible helper is a cache miss.
use super::{ImportStore, StepImport, store};
use crate::watch;
use sha2::{Digest, Sha256};
use std::arch::x86_64::{__cpuid, CpuidResult};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const AMD: Option<&str> = option_env!("SOLIDCRAFT_STEP_ZEN2_SHA256");
const V3: Option<&str> = option_env!("SOLIDCRAFT_STEP_V3_SHA256");
const MAX_REPLY: u64 = 2 << 30;
const MIN_TEXT: usize = 64 * 1024;
const MAX_TEXT: usize = 512 * 1024 * 1024;

macro_rules! enabled {
    ($($feature:tt),+ $(,)?) => {
        true $(&& std::arch::is_x86_feature_detected!($feature))+
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CpuVendor {
    Amd,
    Intel,
    Other,
}

impl CpuVendor {
    fn from_cpuid(leaf_zero: CpuidResult) -> Self {
        let mut signature = [0; 12];
        signature[..4].copy_from_slice(&leaf_zero.ebx.to_le_bytes());
        signature[4..8].copy_from_slice(&leaf_zero.edx.to_le_bytes());
        signature[8..].copy_from_slice(&leaf_zero.ecx.to_le_bytes());
        match &signature {
            b"AuthenticAMD" => Self::Amd,
            b"GenuineIntel" => Self::Intel,
            _ => Self::Other,
        }
    }
}

fn supports_zen2_worker() -> bool {
    supports_avx2_worker() && enabled!("sse4a", "adx", "aes", "pclmulqdq", "rdrand", "rdseed", "sha", "xsavec", "xsaveopt", "xsaves",)
}

fn supports_avx2_worker() -> bool {
    // x86-64-v3 includes the long-mode LAHF/SAHF bit. std's AVX checks
    // also check whether the OS made the XMM and YMM registers available.
    __cpuid(0x8000_0000).eax >= 0x8000_0001
        && __cpuid(0x8000_0001).ecx & 1 != 0
        && enabled!(
            "sse3",
            "ssse3",
            "sse4.1",
            "sse4.2",
            "popcnt",
            "cmpxchg16b",
            "avx",
            "avx2",
            "bmi1",
            "bmi2",
            "f16c",
            "fma",
            "lzcnt",
            "movbe",
            "xsave",
        )
}

fn choose_worker<T>(vendor: CpuVendor, amd: impl FnOnce() -> Option<T>, avx2: impl FnOnce() -> Option<T>) -> Option<(T, &'static str)> {
    if vendor == CpuVendor::Amd
        && let Some(executable) = amd()
    {
        return Some((executable, "znver2"));
    }
    avx2().map(|executable| (executable, "x86-64-v3"))
}

/// Only load the adjacent helper fixed by the packager when compiling the host.
/// Hold the handle without write/delete sharing until the process is launched.
fn pinned(host: &Path, name: &str, pin: Option<&str>) -> Option<(PathBuf, File)> {
    let expected = pin?;
    let exe = host.with_file_name(name);
    let mut file = OpenOptions::new().read(true).share_mode(1).open(&exe).ok()?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).ok()?;
    (format!("{:x}", hash.finalize()) == expected).then_some((exe, file))
}

fn response(mut input: impl Read, key: &str, budget: u64) -> io::Result<Vec<u8>> {
    let mut header = [0; 64];
    input.read_exact(&mut header)?;
    if header != key.as_bytes() {
        return Err(io::Error::other("wrong STEP cache key"));
    }
    let mut length = [0; 8];
    input.read_exact(&mut length)?;
    let n = u64::from_le_bytes(length);
    if n == 0 || n > budget.min(MAX_REPLY) {
        return Err(io::Error::other("STEP response exceeds budget"));
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(n as usize).map_err(io::Error::other)?;
    bytes.resize(n as usize, 0);
    input.read_exact(&mut bytes)?;
    if input.read(&mut [0])? != 0 {
        return Err(io::Error::other("wrong STEP response size"));
    }
    Ok(bytes)
}

fn exchange(exe: &Path, identity: &str, text: &str, key: &str, budget: u64) -> io::Result<Vec<u8>> {
    let len = u16::try_from(identity.len()).map_err(io::Error::other)?;
    let mut child = Command::new(exe).creation_flags(0x0800_0000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let outcome = std::thread::scope(|scope| {
        let mut writer = child.stdin.take().ok_or_else(|| io::Error::other("no STEP input pipe"))?;
        let reader = child.stdout.take().ok_or_else(|| io::Error::other("no STEP output pipe"))?;
        // Keep the calling thread free to cancel both a blocked write and a blocked read.
        let task = std::thread::Builder::new().spawn_scoped(scope, move || {
            writer.write_all(&len.to_le_bytes())?;
            writer.write_all(identity.as_bytes())?;
            writer.write_all(text.as_bytes())?;
            drop(writer);
            response(reader, key, budget)
        })?;
        let start = Instant::now();
        let success = loop {
            match child.try_wait() {
                Ok(Some(exit)) => break exit.success(),
                Ok(None) if !watch::cancelled() && start.elapsed() < Duration::from_secs(240) => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    break false;
                }
            }
        };
        let answer = task.join().map_err(|_| io::Error::other("STEP pipe stopped"))?;
        if !success {
            return Err(io::Error::other("STEP worker unavailable"));
        }
        answer
    });
    if outcome.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    outcome
}

pub(super) fn read(text: &str, store: &dyn ImportStore, key: &str) -> Option<StepImport> {
    if AMD.is_none() && V3.is_none() || !(MIN_TEXT..=MAX_TEXT).contains(&text.len()) || watch::cancelled() {
        return None;
    }
    let budget = crate::available_memory_bytes()?.saturating_sub(2 << 30) / 4;
    if budget < text.len() as u64 {
        return None;
    }
    let host = std::env::current_exe().ok()?;
    let vendor = CpuVendor::from_cpuid(__cpuid(0));
    let ((exe, _guard), target) = choose_worker(
        vendor,
        || if AMD.is_some() && supports_zen2_worker() { pinned(&host, "solidcraft-step-worker.exe", AMD) } else { None },
        || if V3.is_some() && supports_avx2_worker() { pinned(&host, "solidcraft-step-worker-avx2.exe", V3) } else { None },
    )?;
    let _span = solidcraft_profile::span("import", "step.worker").arg("target", target);
    let bytes = exchange(&exe, store.identity(), text, key, budget).ok()?;
    if watch::cancelled() {
        return None;
    }
    let result = store::decode(&bytes).ok()?;
    if watch::cancelled() {
        return None;
    }
    store.write(key, &bytes);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn step_worker_checks_cpu_and_can_stay_in_process() {
        let vendor = |bytes: &[u8; 12]| {
            CpuVendor::from_cpuid(CpuidResult {
                eax: 0,
                ebx: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
                edx: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
                ecx: u32::from_le_bytes(bytes[8..].try_into().unwrap()),
            })
        };
        let amd = vendor(b"AuthenticAMD");
        let intel = vendor(b"GenuineIntel");
        assert_eq!(amd, CpuVendor::Amd);
        assert_eq!(intel, CpuVendor::Intel);
        let yes = || Some(());
        let no = || None;
        assert_eq!(choose_worker(amd, yes, yes), Some(((), "znver2")));
        assert_eq!(choose_worker(amd, no, yes), Some(((), "x86-64-v3")));
        assert_eq!(choose_worker(intel, yes, yes), Some(((), "x86-64-v3")));
        assert_eq!(choose_worker(intel, yes, no), None);
        assert_eq!(choose_worker(CpuVendor::Other, no, no), None);
        let here = std::env::current_exe().unwrap();
        assert!(pinned(&here, "solidcraft-step-worker.exe", None).is_none());
        assert!(pinned(&here, "solidcraft-step-worker.exe", Some("wrong")).is_none());
    }

    #[test]
    fn step_worker_refuses_a_wrong_key_truncation_trailing_data_or_excess() {
        let key = "a".repeat(64);
        let data = [key.as_bytes(), &3_u64.to_le_bytes(), b"abc"].concat();
        assert_eq!(response(data.as_slice(), &key, 3).unwrap(), b"abc");
        assert!(response(data.as_slice(), &"b".repeat(64), 3).is_err());
        assert!(response(&data[..74], &key, 3).is_err());
        assert!(response([data.as_slice(), b"!"].concat().as_slice(), &key, 4).is_err());
        assert!(response(data.as_slice(), &key, 2).is_err());
    }
}
