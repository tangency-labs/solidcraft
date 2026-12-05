//! A motion study given in physical time keeps its time base in `MotionStudy::duration_s` and
//! `MotionStudy::sample_rate_hz` (seconds, and steps per second; step `k` is at `k / sample_rate_hz`
//! seconds) (#24217). Both are saved only when set, so studies timed in steps, and every design
//! made before, save byte for byte as they did. The study's keys keep their points in steps (a key
//! given at `time_s` is stored at `time_s * sample_rate_hz`), so playing and exporting are unchanged.
//! Older designs have neither field, default to none, and need no migration step.
//! The last release warns about the newer format and opens the design; it plays the study by its
//! steps as before, and an older release keeps the two fields when it saves (the newer-file
//! handling keeps unknown fields), without using them.
