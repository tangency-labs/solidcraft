//! Optional Windows x64 STEP worker. Build separately for each target CPU, without host pins.
//! The host passes an import-store identity and one whole STEP document, never file paths.
//! Only the kernel's completed native cache record and its actual key go back to the parent.

use solidcraft_kernel_solidcore::{ImportStore, step_import_shared, wait_for_kept_imports, with_import_store};
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct Response {
    identity: String,
    sent: AtomicBool,
}

impl ImportStore for Response {
    fn identity(&self) -> &str {
        &self.identity
    }

    fn read(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    fn write(&self, key: &str, bytes: &[u8]) {
        let mut out = io::stdout().lock();
        if key.len() == 64
            && out.write_all(key.as_bytes()).is_ok()
            && out.write_all(&(bytes.len() as u64).to_le_bytes()).is_ok()
            && out.write_all(bytes).is_ok()
            && out.flush().is_ok()
        {
            self.sent.store(true, Ordering::Release);
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = io::stdin().lock();
    let mut size = [0; 2];
    input.read_exact(&mut size)?;
    let mut identity = vec![0; u16::from_le_bytes(size) as usize];
    input.read_exact(&mut identity)?;
    let store = Arc::new(Response { identity: String::from_utf8(identity)?, sent: AtomicBool::new(false) });
    let mut text = String::new();
    const LIMIT: u64 = 512 * 1024 * 1024;
    if input.take(LIMIT + 1).read_to_string(&mut text)? as u64 > LIMIT {
        return Err("STEP input exceeds the worker budget".into());
    }
    // Keep the import alive until its asynchronous checks have delivered the complete record.
    let import = with_import_store(store.clone(), || step_import_shared(&text))?;
    wait_for_kept_imports();
    drop(import);
    if !store.sent.load(Ordering::Acquire) {
        return Err("STEP import did not produce a complete record".into());
    }
    Ok(())
}
