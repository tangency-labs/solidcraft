//! Dashes along polylines clipped to a rectangular view.

/// Appends the visible dash segments of a polyline, preserving the pattern's phase from its start.
/// Each input item is a segment; `None` breaks the polyline without restarting its phase. `pattern`
/// gives each dash length and following gap length. At most `max_additional_dashes` are appended,
/// so callers can bound the work and memory used to draw an unusually long projected line.
///
/// Points and bounds are `[x, y]` pairs. Invalid coordinates, bounds or patterns produce no dashes.
pub fn append_clipped_polyline_dashes(
    segments: impl IntoIterator<Item = Option<[[f64; 2]; 2]>>,
    clip: [[f64; 2]; 2],
    pattern: &[(f64, f64)],
    max_additional_dashes: usize,
    output: &mut Vec<[[f64; 2]; 2]>,
) -> usize {
    let [[left, top], [right, bottom]] = clip;
    if max_additional_dashes == 0
        || ![left, top, right, bottom]
            .iter()
            .all(|value| value.is_finite())
        || left >= right
        || top >= bottom
        || pattern.is_empty()
        || !pattern
            .iter()
            .all(|(dash, gap)| dash.is_finite() && *dash > 0.0 && gap.is_finite() && *gap > 0.0)
    {
        return 0;
    }
    let cycle = pattern.iter().map(|(dash, gap)| dash + gap).sum::<f64>();
    if !cycle.is_finite() || cycle <= 0.0 {
        return 0;
    }

    let initial_len = output.len();
    let mut path_distance = 0.0_f64;
    for segment in segments {
        let Some([[x0, y0], [x1, y1]]) = segment else {
            continue;
        };
        let (dx, dy) = (x1 - x0, y1 - y0);
        let length = crate::det::hypot(dx, dy);
        if !length.is_finite() || length <= 0.0 {
            continue;
        }
        if let Some((start, end)) = clip_segment(x0, y0, dx, dy, [left, top, right, bottom]) {
            let clipped_start_along = length * start;
            let mut along = clipped_start_along;
            let end_along = length * end;
            let clipped_start = [x0 + dx * start, y0 + dy * start];
            while along < end_along && output.len() - initial_len < max_additional_dashes {
                let (draw, section) = phase(path_distance + along, cycle, pattern);
                let next = (along + section).min(end_along);
                if draw && next > along {
                    // Interpolate from the clipped start so a large off-screen origin does not
                    // erase the precision of a short visible dash through cancellation.
                    let point_at = |distance: f64| {
                        let t = (distance - clipped_start_along) / length;
                        [
                            (clipped_start[0] + dx * t).clamp(left, right),
                            (clipped_start[1] + dy * t).clamp(top, bottom),
                        ]
                    };
                    output.push([point_at(along), point_at(next)]);
                }
                if next <= along {
                    break;
                }
                along = next;
            }
        }
        path_distance += length;
        if output.len() - initial_len >= max_additional_dashes {
            break;
        }
    }
    output.len() - initial_len
}

/// Parameters of a segment inside the rectangle, as fractions along it.
fn clip_segment(
    x0: f64,
    y0: f64,
    dx: f64,
    dy: f64,
    [left, top, right, bottom]: [f64; 4],
) -> Option<(f64, f64)> {
    let (mut start, mut end) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-dx, x0 - left),
        (dx, right - x0),
        (-dy, y0 - top),
        (dy, bottom - y0),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let ratio = q / p;
            if p < 0.0 {
                start = start.max(ratio);
            } else {
                end = end.min(ratio);
            }
            if start > end {
                return None;
            }
        }
    }
    Some((start, end))
}

/// Whether the distance lies in a dash and the distance to that dash or gap's end.
fn phase(distance: f64, cycle: f64, pattern: &[(f64, f64)]) -> (bool, f64) {
    let mut phase = distance.rem_euclid(cycle);
    for (dash, gap) in pattern {
        if phase < *dash {
            return (true, dash - phase);
        }
        phase -= dash;
        if phase < *gap {
            return (false, gap - phase);
        }
        phase -= gap;
    }
    (false, cycle)
}

#[cfg(test)]
mod tests {
    use super::append_clipped_polyline_dashes;

    const PATTERN: [(f64, f64); 3] = [(6.0, 2.0), (2.0, 2.0), (2.0, 6.0)];
    const CLIP: [[f64; 2]; 2] = [[0.0, 0.0], [100.0, 100.0]];

    #[test]
    fn a_huge_projected_guide_is_clipped_before_generating_a_bounded_number_of_dashes() {
        let mut dashes = Vec::new();
        let count = append_clipped_polyline_dashes(
            [Some([[-10_000_000.0, 50.0], [10_000_000.0, 50.0]])],
            CLIP,
            &PATTERN,
            4,
            &mut dashes,
        );

        assert_eq!(count, 4);
        assert_eq!(dashes.len(), 4);
        assert_eq!(dashes[0], [[0.0, 50.0], [6.0, 50.0]]);
        assert!(
            dashes
                .iter()
                .flatten()
                .flatten()
                .all(|coordinate| (0.0..=100.0).contains(coordinate))
        );
    }

    #[test]
    fn clipped_segments_keep_their_original_dash_phase() {
        let segments = [
            Some([[-8.0, 50.0], [4.0, 50.0]]),
            Some([[4.0, 50.0], [104.0, 50.0]]),
            Some([[104.0, 50.0], [108.0, 50.0]]),
        ];
        let mut dashes = Vec::new();
        append_clipped_polyline_dashes(segments, CLIP, &PATTERN, 5, &mut dashes);

        assert_eq!(dashes[0], [[0.0, 50.0], [2.0, 50.0]]);
        assert_eq!(dashes[1], [[4.0, 50.0], [6.0, 50.0]]);
        assert!(
            dashes
                .iter()
                .flatten()
                .flatten()
                .all(|coordinate| (0.0..=100.0).contains(coordinate))
        );
    }
}
