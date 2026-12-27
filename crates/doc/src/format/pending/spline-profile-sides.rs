//! For a profile with a pair of splines, `ProfileSel::Curves` can record
//! the side of each curve in the outer loop. For older designs without these
//! data, SolidCraft can use the curve IDs and span counts to find the profile.
//!
//! Each recorded spline side includes `"spline": true`. The last release
//! warns about the newer format and keeps the feature as unread. This
//! prevents it from cutting a different profile with the same span counts.
//! Update SolidCraft to rebuild the feature.
