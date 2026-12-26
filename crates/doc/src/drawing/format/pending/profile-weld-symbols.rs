//! A drawing's drafting profile now names the standard its weld symbols follow (#40775):
//! `"weld_symbols": "iso2553"` or `"aws_a2_4"`, saved with every profile, so a copy keeps it under
//! any id. A profile saved without it takes what the last release drew, which went by the profile's
//! id: AWS A2.4 for `asme_y14_5`, ISO 2553 for any other. It is filled in as the profile is read
//! (`DraftingProfile`'s `Deserialize`), so nothing is rewritten here and older drawings look the
//! same. The last release opens a drawing whose profile has the field with a newer-format warning,
//! shows it with the built-in profile of its standard, and keeps the profile it cannot read.
