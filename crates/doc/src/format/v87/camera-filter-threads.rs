//! Add photographic lens filter threads (`ThreadItem::CameraFilter`, key `"camera_filter"`) for
//! ISO 1948:1987 / JIS B 7111:2019 screw-in filter sizes (28 metric fine-pitch sizes, #23165).
//! Older designs never save `"camera_filter"`, and designs saved under `iso_metric_coarse` or
//! `iso_metric_fine` with a filter designation (such as `M52x0.75`) continue to open via
//! `SeriesFamily::IsoMetric`. The last release warns about the newer format number, opens what
//! it can read and keeps unread fields and features.
