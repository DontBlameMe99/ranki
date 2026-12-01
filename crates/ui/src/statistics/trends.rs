//! Review trends card: reviews per day, week, or month over the chosen range.

use rune::{El, col};

use crate::{app::State as AppState, theme::Palette};

use super::aggregate::{Trend, TrendBucket, short_date};
use super::chart::{
    LABEL_ROOM, PLOT_HEIGHT, axis_cell, axis_ends, axis_row, bar, bar_hue,
    geometry, peak_label, plot,
};
use super::{CARD_PADDING_X, State, card, days_copy, grouped};

impl State {
    #[expect(
        clippy::too_many_arguments,
        reason = "the plot needs the viewport width it is drawn in"
    )]
    pub(super) fn trends(
        &self,
        state: &AppState,
        trend: &Trend,
        width: f32,
    ) -> El {
        let colors = state.colors();
        let (gap, bar_width) =
            geometry(width - 2.0 * CARD_PADDING_X, trend.buckets.len());
        let peak = trend
            .buckets
            .iter()
            .map(|bucket| bucket.reviews)
            .max()
            .unwrap_or_default();
        let mut bars = plot("stats-trend-bars", gap, PLOT_HEIGHT);
        for (index, bucket) in trend.buckets.iter().enumerate() {
            bars = bars.child(bar(
                format!("stats-trend-bar-{index}"),
                bucket.reviews,
                peak,
                bar_hue(bucket.reviews, colors.surface0, colors.mauve),
                format!(
                    "{}, {} reviews",
                    self.bucket_span(bucket),
                    grouped(bucket.reviews)
                ),
            ));
        }
        card(
            colors,
            "stats-card-trends",
            "Review trends",
            Some(trend_summary(trend)),
            None,
        )
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(peak_label(
                    format!("max {}/{}", grouped(peak), self.range.unit()),
                    colors,
                ))
                .child(bars)
                .child(self.trend_axis(
                    colors,
                    trend,
                    gap,
                    bar_width >= LABEL_ROOM,
                )),
        )
    }

    /// The days one bar covers, for its accessible name.
    fn bucket_span(&self, bucket: &TrendBucket) -> String {
        if bucket.first_day == bucket.last_day {
            return short_date(bucket.first_day, self.collection_start);
        }
        format!(
            "{} to {}",
            short_date(bucket.first_day, self.collection_start),
            short_date(bucket.last_day, self.collection_start)
        )
    }

    /// Dates under the bars: one per bar, or the two ends when they fit.
    #[expect(
        clippy::too_many_arguments,
        reason = "an axis needs the trend it labels, their gaps, and its ink"
    )]
    fn trend_axis(
        &self,
        colors: Palette,
        trend: &Trend,
        gap: f32,
        labelled: bool,
    ) -> El {
        let (Some(first), Some(last)) =
            (trend.buckets.first(), trend.buckets.last())
        else {
            return axis_row("stats-trend-axis", gap);
        };
        if !labelled {
            return axis_ends(
                "stats-trend-axis",
                short_date(first.first_day, self.collection_start),
                short_date(last.last_day, self.collection_start),
                colors,
            );
        }
        let mut dates = axis_row("stats-trend-axis", gap);
        for bucket in &trend.buckets {
            dates = dates.child(axis_cell(
                self.range.bucket_label(bucket, self.collection_start),
                colors,
            ));
        }
        dates
    }
}

fn trend_summary(trend: &Trend) -> String {
    format!(
        "{}, {} reviews, {}/day",
        days_copy(trend.days),
        grouped(trend.reviews),
        grouped(trend.per_day())
    )
}
