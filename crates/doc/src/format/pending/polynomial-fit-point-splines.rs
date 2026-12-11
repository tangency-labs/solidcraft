//! A polynomial fit-point spline has explicit, increasing parameter values and differentiability.
//! An unparameterized degree-three fit-point spline continues to use chord-scaled tangent handles;
//! a parameterized degree-three spline uses explicit polynomial Hermite spans. Older designs
//! without the parameter values retain the chord-scaled cubic behavior. The last release warns
//! when opening a design with this format change and keeps data it cannot read.
