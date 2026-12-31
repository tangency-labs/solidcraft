//! The property **Spacing** of a point cloud (#39298): how far each point lies from its nearest
//! neighbours, to colour the cloud by and to hide the points that stand apart from the scanned
//! part. It is one more property of the cloud, beside those of its file, so the filters, the
//! range tracks and everything that reads the shown points take it as any other.

use std::ops::RangeInclusive;

use crate::point_cloud::{Column, Floats, Keep, On, PointCloud};

/// What the property is called, unless the file has one of that name.
pub const SPACING: &str = "Spacing";
/// How many nearest neighbours the spacing may be taken over, and over how many it is unless said.
pub const NEIGHBOURS: RangeInclusive<u32> = 3..=50;
pub const DEFAULT_NEIGHBOURS: u32 = 8;

impl PointCloud {
    /// The spacing worked out for this cloud's points, and over how many neighbours.
    pub fn spacing(&self) -> Option<(&Column, u32)> {
        self.complex.columns.iter().find_map(|c| c.neighbours.map(|n| (c, n)))
    }

    /// Take `values`, one for each point, as the spacing over `neighbours` neighbours, in the place
    /// of the one it had. `before` is the name that one had: the property keeps it, and with it its
    /// filters and the colouring, unless the file has a property of that name now, when they follow
    /// the spacing to its new name.
    pub fn set_spacing(&mut self, values: Vec<f32>, neighbours: u32, before: Option<&str>) -> String {
        self.complex.columns.retain(|c| c.neighbours.is_none());
        let free = |name: &str| !self.property_names().any(|n| n == name);
        let numbered = (2..).map(|k| format!("{SPACING} ({k})"));
        let name = before.map(str::to_owned).into_iter().chain([SPACING.to_owned()]).chain(numbered).find(|n| free(n)).unwrap_or_default();
        if let Some(before) = before.filter(|b| *b != name) {
            for f in self.filters.iter_mut().filter(|f| f.property == before) {
                f.property.clone_from(&name);
            }
            if self.color_property.as_deref() == Some(before) {
                self.color_property = Some(name.clone());
            }
        }
        let values = Floats(values.into());
        self.complex.columns.push(Column { name: name.clone(), on: On::Point, integer: false, neighbours: Some(neighbours), values });
        name
    }

    /// The points were scaled by `f` (another unit for the file): the spacing, its filters and the
    /// ramp over it with them, so the same points stay hidden.
    pub fn scale_spacing(&mut self, f: f64) {
        let Some(name) = self.spacing().map(|(c, _)| c.name.clone()) else { return };
        for c in self.complex.columns.iter_mut().filter(|c| c.neighbours.is_some()) {
            c.values = Floats(c.values.0.iter().map(|v| (f64::from(*v) * f) as f32).collect());
        }
        for filter in self.filters.iter_mut().filter(|x| x.property == name) {
            if let Keep::Range { range } = &mut filter.keep {
                *range = range.map(|v| v * f);
            }
        }
        if self.color_property.as_ref() == Some(&name) {
            self.height_range = self.height_range.map(|r| r.map(|v| v * f));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::point_cloud::{ColorBy, Filter};

    fn cloud() -> PointCloud {
        let mut c = crate::point_cloud::tests::cloud(vec![0.0; 6], Vec::new());
        c.color_by = ColorBy::Property;
        c
    }
    fn file_property(name: &str) -> Column {
        Column { name: name.into(), on: On::Point, integer: false, neighbours: None, values: Floats(vec![7.0, 7.0].into()) }
    }

    #[test]
    fn the_spacing_takes_a_free_name_and_its_filters_follow_it() {
        let mut c = cloud();
        assert_eq!(c.set_spacing(vec![1.0, 9.0], 8, None), "Spacing");
        c.filters = vec![Filter { property: "Spacing".into(), keep: Keep::Range { range: [0.0, 3.0] } }];
        c.color_property = Some("Spacing".into());
        // Again over other neighbours: the same property, once.
        assert_eq!(c.set_spacing(vec![2.0, 8.0], 4, Some("Spacing")), "Spacing");
        assert_eq!((c.complex.columns.len(), c.spacing().map(|(s, n)| (s.values.0[1], n))), (1, Some((8.0, 4))));
        // The file, read again, has a property of that name now.
        c.complex.columns = vec![file_property("Spacing")];
        assert_eq!(c.set_spacing(vec![2.0, 8.0], 4, Some("Spacing")), "Spacing (2)");
        assert_eq!((c.filters[0].property.as_str(), c.color_property.as_deref()), ("Spacing (2)", Some("Spacing (2)")));
        // Once numbered it stays so, or a filter on the file's property would become one on this.
        c.complex.columns.clear();
        assert_eq!(c.set_spacing(vec![2.0, 8.0], 4, Some("Spacing (2)")), "Spacing (2)");
        c.check().unwrap();
        // Which property is worked out is saved with the design; one of the file says nothing.
        let saved = serde_json::to_value(&c.complex).unwrap();
        assert_eq!(saved["columns"][0]["neighbours"], 4);
        assert!(serde_json::to_value(file_property("t")).unwrap().get("neighbours").is_none());
    }

    #[test]
    fn a_scaled_cloud_hides_the_same_points() {
        let mut c = cloud();
        c.complex.columns = vec![file_property("t")];
        c.set_spacing(vec![1.0, 9.0], 8, None);
        let keep = |property: &str| Filter { property: property.into(), keep: Keep::Range { range: [0.0, 3.0] } };
        c.filters = vec![keep("Spacing"), keep("t")];
        c.color_property = Some("Spacing".into());
        c.height_range = Some([1.0, 2.0]);
        c.scale_spacing(1000.0);
        assert_eq!(c.spacing().map(|(s, _)| s.values.0.to_vec()), Some(vec![1000.0, 9000.0]));
        assert_eq!((c.filters[0].range(), c.filters[1].range()), (Some([0.0, 3000.0]), Some([0.0, 3.0])));
        assert_eq!((c.height_range, c.complex.columns[0].values.0[0]), (Some([1000.0, 2000.0]), 7.0));
    }
}
