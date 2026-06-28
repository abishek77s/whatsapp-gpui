use std::{ops::Range, time::Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RenderRangeStats {
    pub requested_start: usize,
    pub requested_end: usize,
    pub rendered_start: usize,
    pub rendered_end: usize,
    pub rendered_count: usize,
    pub total_count: usize,
}

pub(super) fn clamp_render_range(range: Range<usize>, total_count: usize) -> Range<usize> {
    let start = range.start.min(total_count);
    let end = range.end.min(total_count).max(start);
    start..end
}

pub(super) fn range_stats(
    requested: Range<usize>,
    rendered: Range<usize>,
    total_count: usize,
) -> RenderRangeStats {
    RenderRangeStats {
        requested_start: requested.start,
        requested_end: requested.end,
        rendered_start: rendered.start,
        rendered_end: rendered.end,
        rendered_count: rendered.end.saturating_sub(rendered.start),
        total_count,
    }
}

pub(super) fn render_timer(target: &'static str) -> Option<Instant> {
    log::log_enabled!(target: target, log::Level::Debug).then(Instant::now)
}

pub(super) fn log_render_range(
    target: &'static str,
    list_name: &'static str,
    stats: RenderRangeStats,
    started_at: Option<Instant>,
) {
    let Some(started_at) = started_at else {
        return;
    };

    log::debug!(
        target: target,
        "rendered {list_name} rows requested={}..{} rendered={}..{} count={} total={} elapsed_us={}",
        stats.requested_start,
        stats.requested_end,
        stats.rendered_start,
        stats.rendered_end,
        stats.rendered_count,
        stats.total_count,
        started_at.elapsed().as_micros(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_render_range_caps_to_total_count() {
        assert_eq!(clamp_render_range(3..10, 6), 3..6);
        assert_eq!(clamp_render_range(8..12, 6), 6..6);
    }

    #[test]
    fn range_stats_reports_requested_and_rendered_counts() {
        let stats = range_stats(2..9, 2..5, 5);

        assert_eq!(stats.requested_start, 2);
        assert_eq!(stats.requested_end, 9);
        assert_eq!(stats.rendered_count, 3);
        assert_eq!(stats.total_count, 5);
    }
}
