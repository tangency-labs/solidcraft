//! solidcore's thread catalogue ([`Threads`]): each the solidcore-ops call that gives it; its values
//! and refusals are the record's already.

use solidcore_ops::threads;
use solidcore_record::threads::{
    CatalogueItem, CatalogueThread, ClassLimits, CustomProfile, DefaultDrill, FitRule, TapDrill, ThreadClass, ThreadGroove, ThreadItem,
    ThreadRefusal, ThreadSide,
};
use solidcraft_kernel_api::threads::Threads;

use super::Solidcore;

impl Threads for Solidcore {
    fn items(&self) -> Vec<CatalogueItem> {
        threads::items()
    }

    fn item(&self, item: ThreadItem) -> CatalogueItem {
        threads::item(item)
    }

    fn designations(&self, item: ThreadItem) -> Vec<String> {
        threads::designations(item)
    }

    fn designations_on(&self, item: ThreadItem, side: ThreadSide) -> Vec<String> {
        threads::designations_on(item, side)
    }

    fn size_of(&self, item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Option<String> {
        threads::size_of(item, major_mm, pitch_mm)
    }

    fn sizes_at(&self, item: ThreadItem, major_mm: f64) -> Vec<String> {
        threads::sizes_at(item, major_mm)
    }

    fn largest_major(&self, item: ThreadItem) -> Option<f64> {
        threads::largest_major(item)
    }

    fn write_size(&self, item: ThreadItem, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal> {
        threads::write_size(item, major_mm, pitch_mm)
    }

    fn fit(&self, item: ThreadItem, diameter_mm: f64, side: ThreadSide, rule: FitRule) -> Option<String> {
        threads::fit(item, diameter_mm, side, rule)
    }

    fn find(&self, designation: &str) -> Result<CatalogueThread, ThreadRefusal> {
        threads::find(designation)
    }

    fn spell(&self, designation: &str, class: Option<&str>, left_hand: bool) -> Result<String, ThreadRefusal> {
        threads::spell(designation, class, left_hand)
    }

    fn fits(&self, designation: &str, side: ThreadSide, diameter_mm: f64) -> Result<bool, ThreadRefusal> {
        threads::fits(designation, side, diameter_mm)
    }

    fn span(&self, designation: &str, side: ThreadSide) -> Result<(f64, f64), ThreadRefusal> {
        threads::span(designation, side)
    }

    fn default_drill(&self, designation: &str) -> Result<DefaultDrill, ThreadRefusal> {
        threads::default_drill(designation)
    }

    fn tap_drill_range(&self, designation: &str, class: Option<&ThreadClass>) -> Result<(f64, f64), ThreadRefusal> {
        threads::tap_drill_range(designation, class)
    }

    fn groove_width(&self, g: &ThreadGroove, r: f64) -> f64 {
        threads::groove_width(g, r)
    }

    fn groove_extents(&self, g: &ThreadGroove, r: f64) -> (f64, f64) {
        threads::groove_extents(g, r)
    }

    fn groove_major_r(&self, g: &ThreadGroove) -> f64 {
        threads::groove_major_r(g)
    }

    fn groove_at_major(&self, g: &ThreadGroove, major_diameter: f64) -> ThreadGroove {
        threads::groove_at_major(g, major_diameter)
    }

    fn groove_start_major(&self, g: &ThreadGroove) -> f64 {
        threads::groove_start_major(g)
    }

    fn groove_reach(&self, g: &ThreadGroove) -> f64 {
        threads::groove_reach(g)
    }

    fn groove_section(&self, g: &ThreadGroove, face_r: f64) -> (Vec<[f64; 2]>, f64) {
        threads::groove_section(g, face_r)
    }

    fn custom_designation(&self, profile: CustomProfile, major_mm: f64, pitch_mm: f64) -> Result<String, ThreadRefusal> {
        threads::custom_designation(profile, major_mm, pitch_mm)
    }

    fn limits(&self, designation: &str, class: &ThreadClass) -> Result<ClassLimits, ThreadRefusal> {
        threads::limits(designation, class)
    }

    fn tap_drills(&self, designation: &str) -> Result<Vec<TapDrill>, ThreadRefusal> {
        threads::tap_drills(designation)
    }

    fn groove(&self, designation: &str, side: ThreadSide) -> Result<ThreadGroove, ThreadRefusal> {
        threads::groove(designation, side)
    }

    fn modelled_groove(&self, designation: &str, side: ThreadSide, class: Option<&ThreadClass>) -> Result<ThreadGroove, ThreadRefusal> {
        threads::modelled_groove(designation, side, class)
    }

    fn modelled_crest_diameter(&self, designation: &str, side: ThreadSide, class: Option<&ThreadClass>) -> Result<f64, ThreadRefusal> {
        threads::modelled_crest_diameter(designation, side, class)
    }

    fn default_tap_drill(&self, designation: &str) -> Result<f64, ThreadRefusal> {
        threads::default_tap_drill(designation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The router gives what the catalogue gives: the same thread, its 2B limits and its drills.
    #[test]
    fn the_adapters_thread_is_the_catalogues() {
        let routed = Solidcore.find("1/4-20 UNC").unwrap();
        assert_eq!(routed, solidcore_ops::threads::find("1/4-20 UNC").unwrap());
        let two_b = routed.classes.iter().find(|c| c.name == "2B" && c.side == ThreadSide::Internal).unwrap();
        assert_eq!(Solidcore.limits("1/4-20 UNC", two_b).unwrap(), solidcore_ops::threads::limits("1/4-20 UNC", two_b).unwrap());
        assert_eq!(Solidcore.tap_drills("1/4-20 UNC").unwrap(), solidcore_ops::threads::tap_drills("1/4-20 UNC").unwrap());
        assert_eq!(Solidcore.designations(ThreadItem::Unc), solidcore_ops::threads::designations(ThreadItem::Unc));
        assert_eq!(Solidcore.items(), solidcore_ops::threads::items());
        assert!(Solidcore.find("a screw").is_err());
    }

    /// The router's groove and default drill are the catalogue's, and so is a size off its lists.
    #[test]
    fn the_adapters_groove_drill_and_custom_size_are_the_catalogues() {
        for side in [ThreadSide::External, ThreadSide::Internal] {
            assert_eq!(Solidcore.groove("M8", side), solidcore_ops::threads::groove("M8", side));
        }
        assert_eq!(Solidcore.default_tap_drill("1/4-20 UNC"), Ok(5.1054));
        assert_eq!(Solidcore.default_tap_drill("M8"), solidcore_ops::threads::default_tap_drill("M8"));
        let custom = Solidcore.find("M7x0.9").unwrap();
        assert!(!custom.listed);
        assert_eq!(custom, solidcore_ops::threads::find("M7x0.9").unwrap());
        assert!(Solidcore.groove("Rd 40 x 1/6", ThreadSide::External).is_err());
    }

    /// The router's modelled groove and face diameter are the catalogue's, in a class and with no
    /// class; with no class the face is the basic crest (an M6 shaft's 6 mm), and a class of the other
    /// side is refused.
    #[test]
    fn the_adapters_modelled_groove_and_face_are_the_catalogues() {
        let six_g = ThreadClass { name: "6g".to_string(), side: ThreadSide::External };
        for (side, class) in [(ThreadSide::External, Some(&six_g)), (ThreadSide::External, None), (ThreadSide::Internal, None)] {
            assert_eq!(Solidcore.modelled_groove("M6", side, class), solidcore_ops::threads::modelled_groove("M6", side, class));
            assert_eq!(Solidcore.modelled_crest_diameter("M6", side, class), solidcore_ops::threads::modelled_crest_diameter("M6", side, class));
        }
        assert_eq!(Solidcore.modelled_crest_diameter("M6", ThreadSide::External, None), Ok(6.0));
        assert_eq!(Solidcore.modelled_groove("M6", ThreadSide::External, None), Solidcore.groove("M6", ThreadSide::External));
        let refused = Solidcore.modelled_groove("M6", ThreadSide::Internal, Some(&six_g));
        assert!(matches!(refused, Err(ThreadRefusal::Invalid { .. })), "{refused:?}");
    }

    /// The router passes a custom thread through as the catalogue gives it: the last item, `Custom`, lists no
    /// sizes; `Custom Tr20x2.5` is unlisted with no classes, its grooves are the catalogue's, and its one drill is
    /// its internal basic minor diameter, D1 = 20 - 2.5 = 17.5 mm; a V's angle below 20 degrees is refused.
    #[test]
    fn the_adapters_custom_thread_is_the_catalogues() {
        let last = Solidcore.items().pop().unwrap();
        assert_eq!((last.item, last.name.as_str()), (ThreadItem::Custom, "Custom"));
        assert!(Solidcore.designations(ThreadItem::Custom).is_empty());
        let routed = Solidcore.find("Custom Tr20x2.5").unwrap();
        assert_eq!(routed, solidcore_ops::threads::find("Custom Tr20x2.5").unwrap());
        assert!(!routed.listed && routed.classes.is_empty());
        for side in [ThreadSide::External, ThreadSide::Internal] {
            assert_eq!(Solidcore.groove("Custom Tr20x2.5", side), solidcore_ops::threads::groove("Custom Tr20x2.5", side));
        }
        assert_eq!(Solidcore.tap_drills("Custom Tr20x2.5").map(|drills| drills.len()), Ok(1));
        assert_eq!(Solidcore.default_tap_drill("Custom Tr20x2.5"), Ok(17.5));
        assert!(matches!(Solidcore.find("Custom 10x1.5x19"), Err(ThreadRefusal::Invalid { .. })));
    }

    /// The router's series facts, sizes, fit, drills, spelling and groove geometry are the catalogue's: ISO 7-1's holes
    /// Rc and Rp, ISO 261's M8 by its numbers and `M8.5x1` written off its lists, M12 for a 12 mm hole drawn at its
    /// nominal, M8 in 6H drilled from 6.647 to 6.912 mm (ISO 965-1), and a designation read as its standard writes it
    /// (`1/4-20 UNF` is UNC's 1/4-20).
    #[test]
    fn the_adapters_series_and_its_sizes_are_the_catalogues() {
        use solidcore_ops::threads as ops;
        assert_eq!(Solidcore.item(ThreadItem::BsptR), ops::item(ThreadItem::BsptR));
        let (shaft, hole) = (ThreadSide::External, ThreadSide::Internal);
        assert_eq!(Solidcore.designations_on(ThreadItem::BsptR, hole), ops::designations_on(ThreadItem::BsptR, hole));
        assert_eq!(Solidcore.size_of(ThreadItem::IsoMetricCoarse, 8.0, 1.25).as_deref(), Some("M8"));
        assert_eq!(Solidcore.sizes_at(ThreadItem::IsoMetricFine, 8.0), ops::sizes_at(ThreadItem::IsoMetricFine, 8.0));
        assert_eq!(Solidcore.largest_major(ThreadItem::IsoMetricCoarse), Some(68.0));
        assert_eq!(Solidcore.write_size(ThreadItem::IsoMetricCoarse, 8.5, 1.0).as_deref(), Ok("M8.5x1"));
        assert_eq!(Solidcore.fit(ThreadItem::IsoMetricCoarse, 12.0, hole, FitRule::Nominal).as_deref(), Some("M12"));
        assert_eq!(Solidcore.fits("M8", hole, 6.8), ops::fits("M8", hole, 6.8));
        assert_eq!(Solidcore.span("M8", shaft), ops::span("M8", shaft));
        assert_eq!(Solidcore.default_drill("1/4-20 UNC"), ops::default_drill("1/4-20 UNC"));
        let six_h = ThreadClass { name: "6H".to_string(), side: hole };
        assert_eq!(Solidcore.tap_drill_range("M8", Some(&six_h)), Ok((6.647, 6.912)));
        assert_eq!(Solidcore.spell("M8x1", Some("6g"), true).as_deref(), Ok("M8x1-6g-LH"));
        assert_eq!(Solidcore.custom_designation(CustomProfile::V(60.0), 10.0, 1.5).as_deref(), Ok("Custom 10x1.5x60"));
        let symbol = ThreadRefusal::SymbolMismatch { named: ThreadItem::Unf, found: "1/4-20 UNC".to_string() };
        assert_eq!(Solidcore.find("1/4-20 UNF"), Err(symbol));
        let g = Solidcore.groove("M10", shaft).unwrap();
        assert_eq!(Solidcore.groove_width(&g, 4.5), ops::groove_width(&g, 4.5));
        assert_eq!(Solidcore.groove_extents(&g, 4.5), ops::groove_extents(&g, 4.5));
        assert_eq!(Solidcore.groove_major_r(&g), g.crest_r);
        assert_eq!(Solidcore.groove_at_major(&g, 11.0), ops::groove_at_major(&g, 11.0));
        assert_eq!(Solidcore.groove_start_major(&g), 10.0);
        assert_eq!(Solidcore.groove_reach(&g), ops::groove_reach(&g));
        assert_eq!(Solidcore.groove_section(&g, 5.0), ops::groove_section(&g, 5.0));
    }
}
