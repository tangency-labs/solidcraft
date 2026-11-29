//! Georeferencing: where the model's local coordinate system sits in a
//! projected CRS, plus the site's geodetic coordinates.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Georeference {
    /// EPSG code of the projected CRS, e.g. 5514 (S-JTSK / Krovak East North).
    pub epsg: u32,
    /// Easting of the local origin in the projected CRS, metres.
    pub eastings_m: f64,
    /// Northing of the local origin in the projected CRS, metres.
    pub northings_m: f64,
    /// Height of the local origin, metres.
    #[serde(default)]
    pub orthogonal_height_m: f64,
    /// Angle of the model's X axis from grid east, degrees counter-clockwise
    /// (equally: of the model's Y axis from grid north).
    #[serde(default)]
    pub rotation_deg: f64,
    /// Scale from local lengths to CRS lengths (usually 1.0).
    #[serde(default = "one")]
    pub scale: f64,
    /// Site latitude, decimal degrees (WGS84).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_latitude_deg: Option<f64>,
    /// Site longitude, decimal degrees (WGS84).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_longitude_deg: Option<f64>,
    /// Site elevation above sea level, metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_elevation_m: Option<f64>,
}

fn one() -> f64 {
    1.0
}

impl Georeference {
    /// X-axis abscissa/ordinate pair of the rotation, as IfcMapConversion
    /// stores it (unit vector of the local X axis expressed in the CRS).
    pub fn x_axis(&self) -> (f64, f64) {
        solidcraft_kernel::services::faceted_exchange::geometry::heading_direction(self.rotation_deg.to_radians())
    }

    /// Split decimal degrees into an IFC compound plane angle
    /// (degrees, minutes, seconds, millionths of a second).
    pub fn to_dms(deg: f64) -> [i64; 4] {
        let sign = if deg < 0.0 { -1 } else { 1 };
        // Counted in whole millionths of a second, so that rounding carries
        // into the seconds, minutes and degrees and no part overflows.
        let total = (deg.abs() * 3600.0 * 1e6).round() as i64;
        let (seconds, millionth) = (total / 1_000_000, total % 1_000_000);
        [sign * (seconds / 3600), sign * (seconds / 60 % 60), sign * (seconds % 60), sign * millionth]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dms_splits_degrees() {
        let dms = Georeference::to_dms(50.087465);
        assert_eq!(dms[0], 50);
        assert_eq!(dms[1], 5);
        assert_eq!(dms[2], 14);
        assert!((dms[3] - 874_000).abs() <= 1000);
        let neg = Georeference::to_dms(-14.5);
        assert_eq!(neg[0], -14);
        assert_eq!(neg[1], -30);
        // A hair under a whole second rounds up into it, not to a
        // millionth part of a million.
        assert_eq!(Georeference::to_dms(52.0 + 8.0 / 60.0 + 59.999_999_9 / 3600.0), [52, 9, 0, 0]);
        assert_eq!(Georeference::to_dms(-0.999_999_999_99), [-1, 0, 0, 0]);
    }

    #[test]
    fn x_axis_is_a_unit_vector() {
        let g = Georeference {
            epsg: 5514,
            eastings_m: 0.0,
            northings_m: 0.0,
            orthogonal_height_m: 0.0,
            rotation_deg: 30.0,
            scale: 1.0,
            site_latitude_deg: None,
            site_longitude_deg: None,
            site_elevation_m: None,
        };
        let (a, o) = g.x_axis();
        assert!((a * a + o * o - 1.0).abs() < 1e-12);
        assert!((o - 0.5).abs() < 1e-12);
    }
}
