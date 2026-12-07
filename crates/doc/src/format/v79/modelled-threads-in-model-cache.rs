//! A design's model cache keeps each modelled thread beside the cosmetic ones, by feature, so
//! `model.threads` and the Thread's own reply still list it after the design is opened again
//! (#26387). A cache saved before this has no such records: its states read as if the design had no
//! modelled threads until it is evaluated again, and the next save writes them. The last release
//! ignores the records it does not know.