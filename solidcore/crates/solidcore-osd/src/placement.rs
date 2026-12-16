/// Column-major OpenGL placement. OSD circle reconstruction needs a rigid
/// transform; accept the rounding error of matrices persisted from floats.
pub struct Placement([f64; 16]);
impl Placement {
    pub fn new(m: [f64; 16]) -> Result<Self, String> {
        if !m.iter().all(|v| v.is_finite()) || [m[3], m[7], m[11], m[15]] != [0., 0., 0., 1.] {
            return Err("Invalid affine OSD placement".into());
        }
        let tolerance = 2e-5;
        for i in 0..3 {
            for j in i..3 {
                let dot: f64 = (0..3).map(|k| m[4 * i + k] * m[4 * j + k]).sum();
                // Compare axis length, not squared length, with the unit-length tolerance.
                // Keep the separate orthogonality check on the dot product.
                let deviation = if i == j { dot.sqrt() - 1. } else { dot };
                if deviation.abs() > tolerance {
                    return Err("Unsupported scaled or sheared OSD placement".into());
                }
            }
        }
        let det = m[0] * (m[5] * m[10] - m[6] * m[9]) - m[4] * (m[1] * m[10] - m[2] * m[9])
            + m[8] * (m[1] * m[6] - m[2] * m[5]);
        if det <= 0. {
            return Err("Unsupported reflected OSD placement".into());
        }
        Ok(Self(m))
    }
    pub fn vector(&self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| self.0[i] * p[0] + self.0[4 + i] * p[1] + self.0[8 + i] * p[2])
    }
    pub fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let v = self.vector(p);
        std::array::from_fn(|i| v[i] + self.0[12 + i])
    }
}
