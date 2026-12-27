//! Split Face by 3D curves saves `closed_loops`: curves that meet end to end and close, such as a
//! rectangle's four sides projected onto a cylinder, cut as the one closed curve they make, not each
//! run on past its ends (#37971). An older design has no such field and cuts with each curve on its
//! own, as it was saved, so what is built on those pieces still finds them. The last release warns
//! about the newer format number, opens what it can read and keeps the rest: it ignores
//! `closed_loops` and cuts with each curve on its own.
