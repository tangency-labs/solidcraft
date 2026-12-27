//! For a profile with a pair of splines, `ProfileSel::Curves` can record
//! the side of each curve in the outer loop. For older designs without these
//! data, SolidCraft can use the curve IDs and span counts to find the profile.
//!
//! The last release shows a warning about the higher format number.
//! It opens the data it can read and keeps the other data.
//! When it rebuilds the feature, it ignores the recorded spline sides.
//! It can select a different profile with the same span counts.
//! You must update SolidCraft to select the profile by its recorded spline sides.
