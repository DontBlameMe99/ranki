use rune::El;

use crate::app::State as AppState;
use crate::theme;

use super::aggregate::{Trend, TrendBucket, short_date};
use super::chart::{Bar, PLOT_HEIGHT, bar_hue, gap_for, plot};
use super::{StatCard, State, card, grouped};

impl State {
    pub(super) fn trends(&self, state: &AppState, trend: &Trend) -> El {
        let colors = state.colors();
        let peak = trend
            .buckets
            .iter()
            .map(|bucket| bucket.reviews)
            .max()
            .unwrap_or_default();
        let mut bars = plot(
            "stats-trend-bars",
            gap_for(trend.buckets.len()),
            PLOT_HEIGHT,
        );
        let mut shown: Option<String> = None;
        for (index, bucket) in trend.buckets.iter().enumerate() {
            let key = format!("stats-trend-bar-{index}");
            let label = format!(
                "{}, {} reviews",
                self.bucket_span(bucket),
                grouped(bucket.reviews)
            );
            let picked = self.selected_bar.as_deref() == Some(key.as_str());
            shown = picked.then(|| label.clone()).or(shown);
            bars = bars.child(
                Bar {
                    key,
                    value: bucket.reviews,
                    peak,
                    hue: bar_hue(bucket.reviews, colors.surface0, colors.mauve),
                    label,
                    selected: picked,
                    ink: colors.text,
                }
                .build(),
            );
        }
        card(
            colors,
            StatCard {
                key: "stats-card-trends",
                title: "Review trends",
                subtitle: Some(shown.unwrap_or_else(|| trend_summary(trend))),
                side: None,
            },
        )
        .child(bars)
    }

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
}

fn trend_summary(trend: &Trend) -> String {
    format!(
        "{}, {} reviews, {}/day",
        theme::counted(trend.days, "day"),
        grouped(trend.reviews),
        grouped(trend.per_day())
    )
}
