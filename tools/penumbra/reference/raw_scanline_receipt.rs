//! CPU-only real-disk receipt tests for the production raw EXR writer.
//! Run: rustc --edition 2024 --test raw_scanline_receipt.rs -o /tmp/raw-receipt
//! This exercises the encoder and a reference filesystem transaction, not
//! the GPU callback, native UI export, or 8K completion.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

const MAX_OUTPUT_PIXELS: u64 = 33_554_432;
type Result<T> = std::result::Result<T, JobError>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorCode {
    InvalidRequest,
    AllocationFailed,
    EncodingFailed,
    Cancelled,
}
#[derive(Debug)]
struct JobError {
    code: ErrorCode,
}
impl JobError {
    fn new(code: ErrorCode, _detail: impl Into<String>) -> Self {
        Self { code }
    }
}
#[derive(Clone, Default)]
struct CancelToken(Arc<AtomicBool>);
impl CancelToken {
    fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            Err(JobError::new(ErrorCode::Cancelled, "cancelled"))
        } else {
            Ok(())
        }
    }
}

#[allow(dead_code)] // companion in-memory encoder is imported unchanged
#[path = "../../../crates/render/src/job/linear_exr.rs"]
mod linear_exr;

struct PendingDisk {
    directory: PathBuf,
    temporary: PathBuf,
    final_path: PathBuf,
}
impl PendingDisk {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let directory = loop {
            let p = std::env::temp_dir().join(format!(
                "penumbra-raw-receipt-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => break p,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        Ok(Self {
            temporary: directory.join("unpublished.part"),
            final_path: directory.join("published.exr"),
            directory,
        })
    }

    fn open(&self) -> io::Result<File> {
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&self.temporary)
    }

    fn publish_no_replace(&self, finished: File) -> io::Result<()> {
        // Tests only call this with the File returned by a successful finish.
        // Same-directory hard link makes the completed inode visible without
        // replacing an existing final. This test does not claim crash durability.
        finished.sync_all()?;
        drop(finished);
        fs::hard_link(&self.temporary, &self.final_path)?;
        fs::remove_file(&self.temporary)
    }
}
impl Drop for PendingDisk {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temporary);
        let _ = fs::remove_file(&self.final_path);
        let _ = fs::remove_dir(&self.directory);
    }
}

fn read_exact_at<const N: usize>(path: &Path, offset: u64) -> [u8; N] {
    let mut f = File::open(path).unwrap();
    f.seek(SeekFrom::Start(offset)).unwrap();
    let mut bytes = [0; N];
    f.read_exact(&mut bytes).unwrap();
    bytes
}

#[test]
fn actual_8k_header_and_first_row_stay_staged_then_cancel() {
    let (width, height) = (7680, 4320);
    let cancel = CancelToken::default();
    let stage = PendingDisk::new().unwrap();
    let mut writer =
        linear_exr::ExrScanlineWriter::new(stage.open().unwrap(), width, height, cancel.clone())
            .unwrap();
    let header = linear_exr::header(width, height).unwrap().len() as u64;
    let first = header + u64::from(height) * 8;
    let pixel_bytes = u64::from(width) * 16;
    let row = vec![[4.0, 2.0, 1.0, 0.5]; width as usize];
    writer.write_row(0, &row).unwrap();
    assert_eq!(
        u64::from_le_bytes(read_exact_at(&stage.temporary, header)),
        first
    );
    assert_eq!(
        u64::from_le_bytes(read_exact_at(
            &stage.temporary,
            header + u64::from(height - 1) * 8
        )),
        first + u64::from(height - 1) * (pixel_bytes + 8)
    );
    assert_eq!(
        fs::metadata(&stage.temporary).unwrap().len(),
        first + pixel_bytes + 8
    );
    assert!(fs::metadata(&stage.temporary).unwrap().len() < 160 * 1024);
    assert_eq!(
        f32::from_le_bytes(read_exact_at(&stage.temporary, first + 8)),
        0.5
    );
    assert!(!stage.final_path.exists());
    cancel.cancel();
    assert_eq!(
        writer.write_row(1, &row).unwrap_err().code,
        ErrorCode::Cancelled
    );
    assert_eq!(writer.finish().unwrap_err().code, ErrorCode::Cancelled);
    let directory = stage.directory.clone();
    drop(stage);
    assert!(!directory.exists());
}

#[test]
fn last_row_does_not_authorize_publication_after_cancellation() {
    let stage = PendingDisk::new().unwrap();
    let cancel = CancelToken::default();
    let mut writer =
        linear_exr::ExrScanlineWriter::new(stage.open().unwrap(), 1, 1, cancel.clone()).unwrap();
    writer.write_row(0, &[[1.; 4]]).unwrap();
    cancel.cancel();
    assert_eq!(writer.finish().unwrap_err().code, ErrorCode::Cancelled);
    assert!(!stage.final_path.exists());
}

#[test]
fn completed_disk_receipt_retains_float32_and_does_not_overwrite() {
    let build = |stage: &PendingDisk| {
        let mut writer =
            linear_exr::ExrScanlineWriter::new(stage.open().unwrap(), 1, 2, CancelToken::default())
                .unwrap();
        writer.write_row(0, &[[1.25, 2.5, 4000., 0.5]]).unwrap();
        writer.write_row(1, &[[3., 4., 5., 1.]]).unwrap();
        assert!(!stage.final_path.exists());
        writer.finish().unwrap()
    };
    let stage = PendingDisk::new().unwrap();
    stage.publish_no_replace(build(&stage)).unwrap();
    let header = linear_exr::header(1, 2).unwrap().len() as u64;
    let offset = u64::from_le_bytes(read_exact_at(&stage.final_path, header));
    assert_eq!(
        fs::metadata(&stage.final_path).unwrap().len(),
        offset + 2 * 24
    );
    assert_eq!(
        f32::from_le_bytes(read_exact_at(&stage.final_path, offset + 12)),
        4000.
    );
    assert_eq!(
        f32::from_le_bytes(read_exact_at(&stage.final_path, offset + 20)),
        1.25
    );
    assert!(!stage.temporary.exists());

    let other = PendingDisk::new().unwrap();
    let finished = build(&other);
    fs::write(&other.final_path, b"existing").unwrap();
    assert_eq!(
        other.publish_no_replace(finished).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&other.final_path).unwrap(), b"existing");
}
