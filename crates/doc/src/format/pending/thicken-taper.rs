//! A Thicken feature may save `taper` (#34045): a thickness that changes across the sheet, the
//! feature's `thickness` at `taper.from` changing at a constant rate to `taper.to_thickness` at
//! `taper.to`. A Thicken given one thickness saves none, as before, so older designs need no
//! transformation. The last release warns about the newer format number; it can't read `taper`,
//! so it keeps what it can't read and thickens the sheet by `thickness` everywhere, the thickness
//! at `from`. If it changes that thickness, the reopened feature runs from the new thickness at
//! `from` to the kept one at `to`.
