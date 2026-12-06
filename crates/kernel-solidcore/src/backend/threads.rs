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
