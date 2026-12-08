//! Codec memory allowance accounting for PNG metadata chunks.
use super::PngMetadata;
use crate::texture_input::{MAX_CODEC_BYTES, Result, invalid};

// png 0.18.1 uses a 128 KiB row-ring shift threshold and 18 KiB boxed
// Huffman tables. This covers ring growth/relocation, bounded rows,
// palette and fixed parser metadata for the admitted texture dimensions;
// variable chunk/text/EXIF allocations are counted separately below.
const FIXED_CODEC_BYTES: u64 = 2 * 1024 * 1024;

impl PngMetadata {
    fn text_capacities(&self) -> Result<[u64; 3]> {
        let mut capacities = [0; 3];
        for (out, count) in capacities.iter_mut().zip(self.text_counts) {
            *out = if count == 0 { 0 } else { count.checked_next_power_of_two().ok_or_else(|| invalid("PNG text capacity overflow"))?.max(4) };
        }
        Ok(capacities)
    }

    fn text_backing(&self) -> Result<u64> {
        // ISO8859-1 expands to at most 2 UTF8 bytes per source byte. Up to
        // four owned strings/vectors per text record also get their small
        // growth backing; compressed text stays compressed in these callers.
        self.text_payload
            .checked_mul(2)
            .and_then(|n| n.checked_add(self.text_counts.into_iter().zip([16_u64, 16, 32]).map(|(count, backing)| count * backing).sum::<u64>()))
            .ok_or_else(|| invalid("PNG text storage overflow"))
    }

    pub(super) fn codec_storage(&mut self, length: usize) -> Result<()> {
        use png::text_metadata::{ITXtChunk, TEXtChunk, ZTXtChunk};
        let sizes = [std::mem::size_of::<TEXtChunk>() as u64, std::mem::size_of::<ZTXtChunk>() as u64, std::mem::size_of::<ITXtChunk>() as u64];
        let prior = self.text_capacities()?;
        let vector_bytes = |counts: [u64; 3]| counts.into_iter().zip(sizes).map(|(n, size)| n * size).sum::<u64>();
        let raw = (length as u64).checked_next_power_of_two().ok_or_else(|| invalid("PNG raw capacity overflow"))?.max(128).max(self.raw_capacity);
        // The chunk buffer grows by doubling from 128. Include the old
        // allocation during its final growth before any new parsed value exists.
        let growth = if raw > self.raw_capacity { raw + raw / 2 } else { raw };
        let growing = FIXED_CODEC_BYTES + growth + self.exif_bytes + self.text_backing()? + vector_bytes(prior);
        if growing > MAX_CODEC_BYTES {
            return Err(invalid("PNG metadata exceeds the existing 64 MiB codec allowance"));
        }
        self.raw_capacity = raw;
        if self.kind == *b"eXIf" {
            self.exif_bytes = length as u64;
        }
        let text = [*b"tEXt", *b"zTXt", *b"iTXt"].iter().position(|kind| *kind == self.kind);
        if let Some(index) = text {
            self.text_counts[index] += 1;
            self.text_payload += length as u64;
        }
        let current = self.text_capacities()?;
        let old_vectors = prior.into_iter().zip(current).zip(sizes).filter_map(|((old, new), size)| (new > old).then_some(old * size)).sum::<u64>();
        // Latin1 tEXt collect reserves its input character count, then may
        // grow while emitting two UTF8 bytes per character. Keep the old
        // current-record backing too; final String capacity alone is not peak.
        // zTXt/iTXt only use Latin1 for their bounded keyword; their payload
        // is copied with exact capacity or retained compressed, never inflated.
        let string_growth = match text {
            Some(0) => length as u64 + 256,
            Some(_) => 256,
            None => 0,
        };
        let parsed = FIXED_CODEC_BYTES + raw + self.exif_bytes + self.text_backing()? + vector_bytes(current) + old_vectors + string_growth;
        // image's orientation getter owns another EXIF copy after read_info.
        let getters = FIXED_CODEC_BYTES + raw + 2 * self.exif_bytes + self.text_backing()? + vector_bytes(current);
        if parsed.max(getters) > MAX_CODEC_BYTES {
            return Err(invalid("PNG metadata exceeds the existing 64 MiB codec allowance"));
        }
        Ok(())
    }
}
