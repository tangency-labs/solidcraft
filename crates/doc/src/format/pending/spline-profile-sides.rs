//! For a profile with a pair of splines, `ProfileSel::Curves` can record
//! the side of each curve in the outer loop. Without these data, SolidCraft
//! can use the curve IDs and span counts to identify the profile before the cuts.
//! The last release shows a warning about the higher format number.
//! It opens the data it can read and keeps the other data.
