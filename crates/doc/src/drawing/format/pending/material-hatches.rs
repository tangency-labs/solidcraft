//! A drawing can give a material its own section hatch (`material_hatches`: a list of
//! `{"material": "Plywood", "pattern": {...}, "scale": 3, "angle": 0.5}`), so a section view hatches
//! each cut part of that material with that pattern. Written only when the list has an entry. An
//! older drawing has none and hatches as it did: plain lines picked by each part's name. The last
//! release warns about the newer format number, opens what it can read and keeps the rest.
