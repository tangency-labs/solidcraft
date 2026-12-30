//! Trim by sketch curves (`TrimCurves.curves`) can name 3D curves of its sketch, and with none
//! named takes every 3D curve of a sketch that has no planar curves. Older designs name planar
//! curves only, and a trim by a sketch without any was refused, so nothing in them is rewritten.
//! The last release opens a design saved by this build with a warning about its newer format
//! number, and reports such a trim's curve as unknown.
