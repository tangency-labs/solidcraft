//! A Tab and Slot may save `"tab_plate_features"` and `"slot_plate_features"`: upstream feature
//! ids whose live created bodies are dynamically resolved as tab or slot plates on every rebuild
//! alongside explicit `"tab_plates"` and `"slot_plates"`. Only a Tab and Slot given feature
//! picks saves them; designs saved before them have none and keep their explicit plate lists.
//! The last release opens a design that has them with a warning about the newer format number,
//! keeps the fields it doesn't read, and cuts only the explicit plates.
