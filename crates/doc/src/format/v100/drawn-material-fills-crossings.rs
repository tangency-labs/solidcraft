//! A solid feature made or picked now saves its default profiles as
//! `{"type": "drawn_material_filled"}`, which keeps what a self-crossing outline covers twice.
//! A design that holds `{"type": "drawn_material"}` leaves those regions out, as it was built.
//! The last release warns about the newer format number, opens the design and keeps a feature
//! with such a pick as a feature it can't read.
