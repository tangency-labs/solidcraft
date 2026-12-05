//! Original single-part, uncompressed OpenEXR scanline writer from the public
//! OpenEXR layout documentation. No third-party implementation is incorporated.
//! RGB is scene-linear sRGB/D65, coverage-premultiplied, before presentation.
use super::{CancelToken, ErrorCode, JobError, Result};

fn invalid(message: &str) -> JobError {
    JobError::new(ErrorCode::InvalidRequest, message)
}

/// Conservative encoded bound, including header, offsets and row metadata.
/// The writer checks exact dimensions and payload before reserving any output.
pub fn encoded_limit(width: u32, height: u32) -> Result<u64> {
    let (w, h) = (u64::from(width), u64::from(height));
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > super::MAX_OUTPUT_PIXELS {
        return Err(invalid("linear EXR requires 1..8192 sides and at most 33554432 pixels"));
    }
    Ok(w * h * 16 + h * 16 + 4096)
}

fn attribute(out: &mut Vec<u8>, name: &[u8], kind: &[u8], value: &[u8]) -> Result<()> {
    if name.len() > 31 || kind.len() > 31 || value.len() > 2048 {
        return Err(invalid("EXR internal attribute exceeds its fixed header bound"));
    }
    out.extend_from_slice(name);
    out.push(0);
    out.extend_from_slice(kind);
    out.push(0);
    let length = i32::try_from(value.len()).map_err(|_| invalid("EXR attribute length overflow"))?;
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(value);
    Ok(())
}

pub(super) fn header(width: u32, height: u32) -> Result<Vec<u8>> {
    header_for(width, height, b"SolidCraft native GPU path")
}
#[cfg(feature = "raytrace-cpu")]
pub(super) fn cpu_header(width: u32, height: u32) -> Result<Vec<u8>> {
    header_for(width, height, b"SolidCraft native CPU raytrace")
}
/// Accept only this writer's exact native profiles, never external EXR metadata.
pub(super) fn native_header(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let gpu = header(width, height)?;
    if bytes.starts_with(&gpu) {
        return Ok(gpu);
    }
    #[cfg(feature = "raytrace-cpu")]
    {
        let cpu = cpu_header(width, height)?;
        if bytes.starts_with(&cpu) {
            return Ok(cpu);
        }
    }
    Err(invalid("master is not a retained native FLOAT32 linear-sRGB/D65 profile"))
}
const RAW_COMMENT:&[u8]=b"Raw scene-linear sRGB/D65; RGB coverage-premultiplied; before exposure, denoising, finishing, backdrop and tone mapping. Relative radiance, not calibrated SI units.";
fn header_for(width: u32, height: u32, software: &[u8]) -> Result<Vec<u8>> {
    header_for_kind(width,height,software,RAW_COMMENT)
}
fn header_for_kind(width:u32,height:u32,software:&[u8],comment:&[u8])->Result<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(4096).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "EXR header allocation failed"))?;
    out.extend_from_slice(&20_000_630_u32.to_le_bytes());
    out.extend_from_slice(&2_u32.to_le_bytes());
    let mut channels = Vec::new();
    channels.try_reserve_exact(73).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "EXR channel header allocation failed"))?;
    for name in *b"ABGR" {
        channels.extend_from_slice(&[name, 0]);
        channels.extend_from_slice(&2_i32.to_le_bytes());
        channels.extend_from_slice(&[0; 4]); // pLinear + three reserved bytes
        channels.extend_from_slice(&1_i32.to_le_bytes());
        channels.extend_from_slice(&1_i32.to_le_bytes());
    }
    channels.push(0);
    attribute(&mut out, b"channels", b"chlist", &channels)?;
    attribute(&mut out, b"compression", b"compression", &[0])?;
    let mut window = Vec::new();
    window.try_reserve_exact(16).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "EXR window header allocation failed"))?;
    for value in [0, 0, (width - 1) as i32, (height - 1) as i32] {
        window.extend_from_slice(&value.to_le_bytes());
    }
    attribute(&mut out, b"dataWindow", b"box2i", &window)?;
    attribute(&mut out, b"displayWindow", b"box2i", &window)?;
    attribute(&mut out, b"lineOrder", b"lineOrder", &[0])?;
    attribute(&mut out, b"pixelAspectRatio", b"float", &1_f32.to_le_bytes())?;
    attribute(&mut out, b"screenWindowCenter", b"v2f", &[0; 8])?;
    attribute(&mut out, b"screenWindowWidth", b"float", &1_f32.to_le_bytes())?;
    let mut chromaticities = Vec::new();
    chromaticities.try_reserve_exact(32).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "EXR chromaticities header allocation failed"))?;
    for value in [0.64_f32, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290] {
        chromaticities.extend_from_slice(&value.to_le_bytes());
    }
    attribute(&mut out, b"chromaticities", b"chromaticities", &chromaticities)?;
    attribute(&mut out, b"software", b"string", software)?;
    attribute(&mut out,b"comments",b"string",comment)?;
    out.push(0);
    Ok(out)
}

/// Bounded-memory raw EXR encoder for producers that already emit ordered rows.
/// The sink is not published by this type; commit it only after `finish` succeeds.
pub struct ExrScanlineWriter<W> {
    output: W,
    width: usize,
    height: u32,
    row: u32,
    buffer: Vec<u8>,
    sink_failed: bool,
    cancel: CancelToken,
}
impl<W: std::io::Write> ExrScanlineWriter<W> {
    pub fn new(mut output: W, width: u32, height: u32, cancel: CancelToken) -> Result<Self> {
        encoded_limit(width, height)?;
        cancel.check()?;
        let header = header(width, height)?;
        let first = header.len() as u64 + u64::from(height) * 8;
        let row_bytes = u64::from(width) * 16;
        let mut buffer = Vec::new();
        buffer.try_reserve_exact((row_bytes + 8) as usize).map_err(|e| JobError::new(ErrorCode::AllocationFailed, e.to_string()))?;
        output.write_all(&header).map_err(write_error)?;
        for row in 0..height {
            output.write_all(&(first + u64::from(row) * (row_bytes + 8)).to_le_bytes()).map_err(write_error)?;
        }
        Ok(Self { output, width: width as usize, height, row: 0, buffer, sink_failed: false, cancel })
    }

    pub fn write_row(&mut self, row: u32, rgba: &[[f32; 4]]) -> Result<()> {
        self.cancel.check()?;
        self.check_sink()?;
        if row != self.row || row >= self.height || rgba.len() != self.width {
            return Err(invalid("EXR scanline is out of order or differs from its declared dimensions"));
        }
        self.buffer.clear();
        append_scanline(&mut self.buffer, row, rgba)?;
        if let Err(error) = self.output.write_all(&self.buffer) {
            // Write can accept a prefix before returning an error. Repeating
            // this row would append at the wrong offset, even if IO recovers.
            self.sink_failed = true;
            return Err(write_error(error));
        }
        self.row += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<W> {
        self.cancel.check()?;
        self.check_sink()?;
        if self.row != self.height {
            return Err(invalid("EXR encoder is not complete"));
        }
        self.output.flush().map_err(write_error)?;
        Ok(self.output)
    }

    fn check_sink(&self) -> Result<()> {
        if self.sink_failed {
            Err(JobError::new(ErrorCode::EncodingFailed, "EXR sink failed during a scanline; discard partial output"))
        } else {
            Ok(())
        }
    }
}
fn write_error(error: std::io::Error) -> JobError {
    JobError::new(ErrorCode::EncodingFailed, error.to_string())
}
fn append_scanline(bytes: &mut Vec<u8>, row: u32, pixels: &[[f32; 4]]) -> Result<()> {
    if pixels.iter().any(|p| p.iter().any(|v| !v.is_finite() || *v < 0.0) || p[3] > 1.0) {
        return Err(invalid("EXR requires finite nonnegative radiance and coverage in 0..1"));
    }
    bytes.extend_from_slice(&(row as i32).to_le_bytes());
    bytes.extend_from_slice(&((pixels.len() * 16) as i32).to_le_bytes());
    for channel in [3, 2, 1, 0] {
        for pixel in pixels {
            bytes.extend_from_slice(&pixel[channel].to_le_bytes());
        }
    }
    Ok(())
}

/// Owns raw pixels and encodes a bounded number of rows per worker advance.
/// No user path or file is involved. The job host later publishes immutable bytes.
pub struct ExrTask {
    pixels: Vec<[f32; 4]>,
    bytes: Vec<u8>,
    width: usize,
    height: usize,
    row: usize,
    cancel: CancelToken,
}
impl ExrTask {
    pub fn new(width: u32, height: u32, pixels: Vec<[f32; 4]>, cancel: CancelToken) -> Result<Self> {
        encoded_limit(width, height)?;
        Self::with_header(width, height, pixels, cancel, header(width, height)?)
    }
    pub(super) fn new_filtered(width:u32,height:u32,pixels:Vec<[f32;4]>,cancel:CancelToken)->Result<Self> {
        encoded_limit(width,height)?;
        const DERIVATIVE:&[u8]=b"Filtered derivative; scene-linear sRGB/D65; RGB coverage-premultiplied; original alpha retained; before presentation. Not the raw master.";
        let h=header_for_kind(width,height,b"SolidCraft filtered EXR derivative",DERIVATIVE)?;
        Self::with_header(width,height,pixels,cancel,h)
    }
    #[cfg(feature = "raytrace-cpu")]
    pub(crate) fn new_cpu(width: u32, height: u32, pixels: Vec<[f32; 4]>, cancel: CancelToken) -> Result<Self> {
        encoded_limit(width, height)?;
        Self::with_header(width, height, pixels, cancel, cpu_header(width, height)?)
    }
    fn with_header(width: u32, height: u32, pixels: Vec<[f32; 4]>, cancel: CancelToken, mut bytes: Vec<u8>) -> Result<Self> {
        let limit = encoded_limit(width, height)?;
        if pixels.len() as u64 != u64::from(width) * u64::from(height) {
            return Err(invalid("EXR pixel count differs from dimensions"));
        }
        cancel.check()?;
        let row_bytes = u64::from(width) * 16;
        let first = bytes.len() as u64 + u64::from(height) * 8;
        let total = first + u64::from(height) * (row_bytes + 8);
        if total > limit {
            return Err(invalid("EXR output exceeds its admission"));
        }
        let additional = usize::try_from(total).ok().and_then(|n| n.checked_sub(bytes.len())).ok_or_else(|| invalid("EXR address space exceeded"))?;
        bytes.try_reserve_exact(additional).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "EXR output allocation failed"))?;
        for y in 0..height {
            bytes.extend_from_slice(&(first + u64::from(y) * (row_bytes + 8)).to_le_bytes());
        }
        Ok(Self { pixels, bytes, width: width as usize, height: height as usize, row: 0, cancel })
    }
    /// Returns false until all rows are encoded; repeated completion is harmless.
    pub fn step(&mut self, rows: usize) -> Result<bool> {
        self.cancel.check()?;
        for _ in 0..rows.clamp(1, 16) {
            if self.row == self.height {
                break;
            }
            let start = self.row * self.width;
            let scanline = self.pixels.get(start..start + self.width).ok_or_else(|| invalid("missing EXR scanline"))?;
            append_scanline(&mut self.bytes, self.row as u32, scanline)?;
            self.row += 1;
            self.cancel.check()?;
        }
        Ok(self.row == self.height)
    }
    pub fn finish(self) -> Result<(Vec<u8>, Vec<[f32; 4]>)> {
        self.cancel.check()?;
        if self.row != self.height {
            return Err(invalid("EXR encoder is not complete"));
        }
        Ok((self.bytes, self.pixels))
    }
    pub fn completed_rows(&self) -> u64 {
        self.row as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encode(pixels: Vec<[f32; 4]>, w: u32, h: u32) -> Vec<u8> {
        let mut task = ExrTask::new(w, h, pixels, CancelToken::default()).unwrap();
        while !task.step(1).unwrap() {}
        task.finish().unwrap().0
    }
    #[test]
    fn scanline_layout_retains_hdr_values_alpha_and_signed_zero_bit_patterns() {
        let pixels = vec![[8.0, 0.25, 1234.5, 0.5], [0.0, -0.0, 0.0000001, 0.0], [1.0, 2.0, 3.0, 1.0], [4.0, 5.0, 6.0, 1.0]];
        let bytes = encode(pixels.clone(), 2, 2);
        assert_eq!(&bytes[..8], &[0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0]);
        // Independent attribute traversal and absolute row offsets, not writer helpers.
        let mut cursor = 8;
        while bytes[cursor] != 0 {
            while bytes[cursor] != 0 {
                cursor += 1;
            }
            cursor += 1;
            while bytes[cursor] != 0 {
                cursor += 1;
            }
            cursor += 1;
            let n = i32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
            cursor += 4 + n;
        }
        cursor += 1;
        for y in 0..2 {
            let offset = u64::from_le_bytes(bytes[cursor + y * 8..cursor + y * 8 + 8].try_into().unwrap()) as usize;
            assert_eq!(i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()), y as i32);
            assert_eq!(i32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()), 32);
            for (plane, channel) in [3, 2, 1, 0].into_iter().enumerate() {
                for x in 0..2 {
                    let p = offset + 8 + plane * 8 + x * 4;
                    assert_eq!(u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap()), pixels[y * 2 + x][channel].to_bits());
                }
            }
        }
        assert!((bytes.len() as u64) <= encoded_limit(2, 2).unwrap());
    }
    #[test]
    fn short_write_then_error_permanently_invalidates_scanline_stream() {
        #[derive(Default)]
        struct Sink {
            bytes: Vec<u8>,
            remaining: Option<usize>,
        }
        impl std::io::Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                let count = self.remaining.map_or(bytes.len(), |left| bytes.len().min(left));
                if count == 0 && !bytes.is_empty() {
                    return Err(std::io::Error::other("injected partial write"));
                }
                self.bytes.extend_from_slice(&bytes[..count]);
                if let Some(left) = &mut self.remaining {
                    *left -= count;
                }
                Ok(count)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut writer = ExrScanlineWriter::new(Sink::default(), 1, 1, CancelToken::default()).unwrap();
        let initial_size = writer.output.bytes.len();
        writer.output.remaining = Some(5);
        assert!(matches!(writer.write_row(0, &[[1.; 4]]), Err(error) if error.code == ErrorCode::EncodingFailed));
        assert_eq!(writer.output.bytes.len(), initial_size + 5);
        writer.output.remaining = None;
        assert!(matches!(writer.write_row(0, &[[1.; 4]]), Err(error) if error.code == ErrorCode::EncodingFailed));
        assert_eq!(writer.output.bytes.len(), initial_size + 5);
        assert!(matches!(writer.finish(), Err(error) if error.code == ErrorCode::EncodingFailed));
    }

    #[test]
    fn rejected_row_before_io_does_not_invalidate_scanline_stream() {
        let mut writer = ExrScanlineWriter::new(Vec::new(), 1, 1, CancelToken::default()).unwrap();
        let initial_size = writer.output.len();
        assert!(writer.write_row(1, &[[1.; 4]]).is_err());
        assert!(writer.write_row(0, &[[f32::NAN, 1., 1., 1.]]).is_err());
        assert_eq!(writer.output.len(), initial_size);
        writer.write_row(0, &[[1.; 4]]).unwrap();
        assert_eq!(writer.finish().unwrap().len(), initial_size + 24);
    }

    #[test]
    fn malformed_dimensions_radiance_partial_output_and_cancel_fail_closed() {
        for (w, h) in [(0, 1), (1, 0), (8193, 1), (8192, 8192), (u32::MAX, u32::MAX)] {
            assert!(encoded_limit(w, h).is_err());
        }
        assert!(ExrTask::new(2, 2, vec![], CancelToken::default()).is_err());
        assert!(ExrTask::new(1, 1, vec![[1.0; 4]], CancelToken::default()).unwrap().finish().is_err());
        for p in [[f32::NAN, 0., 0., 1.], [f32::INFINITY, 0., 0., 1.], [-1., 0., 0., 1.], [0., 0., 0., 1.01]] {
            let mut task = ExrTask::new(1, 1, vec![p], CancelToken::default()).unwrap();
            assert!(task.step(1).is_err());
        }
        let cancel = CancelToken::default();
        let mut task = ExrTask::new(1, 1, vec![[1.; 4]], cancel.clone()).unwrap();
        cancel.cancel();
        assert_eq!(task.step(1).unwrap_err().code, ErrorCode::Cancelled);
    }
}
