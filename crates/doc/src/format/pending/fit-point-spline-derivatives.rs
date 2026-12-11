//! Fit-point spline records store dense derivative-handle rows and a differentiability value.
//! Each handle row follows fit-point order, with derivative order increasing from the first slot.
//! Cubic tangents serialize as one flat handle ID per fit point; higher-degree handles serialize
//! as nested rows. Solver-owned derivative handles retain concrete point IDs and cached positions.
//! A handle at derivative order `k` is offset from its fit point by the derivative divided by
//! `3^k`; odd-order handles at the final fit point use the outward direction convention.
//! An explicit parameter list stores one finite, increasing value per fit point and determines
//! each span's parameter interval; Hermite spans without the list use unit intervals. Degree-three
//! C1 splines without explicit parameters use the chord-scaled tangent policy. Explicit Hermite
//! derivative data may retain the list even when its intervals are equal. The last release warns
//! when opening a design with this format change and keeps data it cannot read.
