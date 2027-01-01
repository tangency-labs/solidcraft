//! A sketch link may save `LinkSource::FeatureBodies { feature }`: an upstream feature id whose
//! live created bodies are projected (silhouette) or intersected (section) into the sketch on
//! every rebuild, tracking body-count changes automatically. Only links created with a feature
//! reference save it; designs saved before it have none. The last release opens a design that
//! has it with a warning about the newer format number and cannot read that link variant.
