//! The hasher of the numbers a design file keeps.

use std::hash::Hasher;

/// The hasher of every number a design file keeps to tell whether a saved result still fits its
/// design: std's, with each length, count and choice (an enum's variant, `Some` or `None`) hashed as
/// 8 bytes. Those are 4 bytes in a browser, so the same design had other numbers there. On a 64-bit
/// machine the numbers are those of older files.
#[derive(Clone, Debug, Default)]
pub(crate) struct FileHasher(std::collections::hash_map::DefaultHasher);

impl Hasher for FileHasher {
    fn finish(&self) -> u64 {
        self.0.finish()
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }

    fn write_usize(&mut self, n: usize) {
        self.0.write_u64(n as u64);
    }

    fn write_isize(&mut self, n: isize) {
        self.0.write_i64(n as i64);
    }
}
