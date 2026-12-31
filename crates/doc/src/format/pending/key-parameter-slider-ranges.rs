//! A design may save `slider_ranges`: by parameter name, the smallest and largest value and the step
//! of the slider a key parameter has in the Parameters window, with the unit those numbers are in
//! (#28295). A design without it has none, and its sliders are as before; no step is needed. It
//! changes no value and no shape. The last release opens a design with it with a warning about the
//! newer format, shows the sliders without their ranges and keeps the ranges.
