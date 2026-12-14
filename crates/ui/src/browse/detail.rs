use crate::components::Tip;
use rune::{El, ScrollSpec, TextStyle, col, row, text};

use crate::{
    app::State as AppState,
    card_view, components,
    theme::{self, Bordered},
};

use super::data::plain_text;
use super::metrics::{
    FIELD_PAD_X, FIELD_PAD_Y, MOBILE_PREVIEW_MIN_HEIGHT, PREVIEW_GAP,
    PREVIEW_KV_GAP, PREVIEW_STICKY_TOP, PREVIEW_WIDTH,
};
use crate::theme::Pad;
use crate::theme::Space;

const VALUE_STYLE: TextStyle = TextStyle::new(15.0, 400.0);

impl super::State {
    #[expect(
        clippy::too_many_lines,
        reason = "one preview panel builds the deck, key values, and fields"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the preview needs state, width, the measured height, and the field width"
    )]
    pub(super) fn detail(
        &self,
        state: &AppState,
        wide: bool,
        max_height: f32,
        field_width: f32,
    ) -> El {
        let style = theme::Style::new(state.colors(), state.theme());
        let colors = style.colors;
        let kit = state.kit();
        let detail_key = self
            .selection
            .primary()
            .map_or_else(String::new, |id| format!("-{id}"));
        let mut detail = col()
            .key(format!("browse-detail{detail_key}"))
            .w(if wide { PREVIEW_WIDTH } else { 0.0 })
            .min_w(0.0);
        if !wide {
            detail = detail.w_full().min_h(MOBILE_PREVIEW_MIN_HEIGHT);
        }
        detail = detail.max_h(max_height).scroll(ScrollSpec::default());
        // Bottom padding sits on the content: a scroll viewport sizes to its last child and never shows its own bottom padding.
        let mut content = col()
            .key("browse-preview-content")
            .w_full()
            .min_w(0.0)
            .gap_by(PREVIEW_GAP)
            .pad(theme::PANEL_PADDING);
        let Some(id) = self.selection.primary() else {
            return preview_panel(
                components::scrolling_panel(&kit, style, detail.child(content)),
                wide,
            );
        };
        let Some(card) = self.rows.get(id) else {
            return preview_panel(
                components::scrolling_panel(&kit, style, detail.child(content)),
                wide,
            );
        };
        content.push_child(
            text("Card preview")
                .key("browse-preview-title")
                .font(theme::text_style(18.0, 600.0))
                .color(colors.text),
        );
        let path = self
            .hits
            .iter()
            .find(|hit| hit.card_id == *id)
            .map_or(card.deck.as_str(), |hit| hit.deck_path.as_str());
        let deck_label = components::deck_label(path);
        content.push_child(pair(
            "Deck",
            &deck_label,
            "browse-preview-deck",
            "Note type",
            &card.model,
            "browse-preview-note-type",
            colors,
            Some("Deck this card belongs to."),
            Some("Note type this card was made from."),
        ));
        let last_review = card
            .last_review_secs
            .map_or_else(|| String::from("-"), day_label);
        content.push_child(pair(
            "Due",
            &card.due,
            "browse-preview-due",
            "Last review",
            &last_review,
            "browse-preview-last-review",
            colors,
            Some("When this card is next due."),
            Some("When this card was last reviewed."),
        ));
        content.push_child(pair(
            "Reps",
            &card.reps.to_string(),
            "browse-preview-reps",
            "Lapses",
            &card.lapses.to_string(),
            "browse-preview-lapses",
            colors,
            Some("Times this card was reviewed."),
            Some("Times this card was forgotten."),
        ));
        content.push_child(pair(
            "Ease factor",
            &ease_label(card.factor),
            "browse-preview-ease",
            "Interval",
            &interval_text(card.interval),
            "browse-preview-interval",
            colors,
            Some("Higher ease means longer gaps after a good answer."),
            Some("Gap until the next review."),
        ));
        if !card.tags.is_empty() {
            content.push_child(
                fact("Tags", tag_row(&card.tags, colors), colors)
                    .tip("Tags on this note."),
            );
        }
        let model = state
            .models
            .iter()
            .find(|entry| entry.id == card.note.model_id);
        let labels: &[String] =
            model.map_or(&[], |entry| entry.fields.as_slice());
        let occlusion = model
            .filter(|entry| entry.is_image_occlusion())
            .map(|entry| {
                card_view::build(
                    entry,
                    &card.note,
                    card.ordinal,
                    card_view::Side::Question,
                )
            })
            .filter(|rendered| rendered.occlusion.is_some());
        for (index, label, value) in fields_to_draw(labels, &card.note.fields) {
            content = content.child(field_preview(
                state,
                index,
                label,
                value,
                colors,
                field_width,
                occlusion.as_ref(),
            ));
        }
        preview_panel(
            components::scrolling_panel(&kit, style, detail.child(content)),
            wide,
        )
    }
}

fn preview_panel(scrolled: El, wide: bool) -> El {
    if wide {
        scrolled.sticky_top(PREVIEW_STICKY_TOP.px())
    } else {
        scrolled
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a field preview needs its index, label, value, palette, and width"
)]
fn field_preview(
    state: &AppState,
    index: usize,
    label: &str,
    value: &str,
    colors: theme::Palette,
    field_width: f32,
    occlusion: Option<&card_view::Rendered>,
) -> El {
    let key = if index == 0 {
        "browse-preview-front".to_owned()
    } else if index == 1 {
        "browse-preview-back".to_owned()
    } else {
        format!("browse-preview-field-{index}")
    };
    let (size, weight, ink, line_height) = if index == 1 {
        (20.0, 600.0, colors.mauve, 30.0)
    } else {
        (15.0, 400.0, colors.text, 22.5)
    };
    let picture = occlusion.and_then(|rendered| {
        occlusion_picture(state, rendered, index, value, colors, field_width)
    });
    let mut field_box = col()
        .w_full()
        .gap_by(Space::RELATED)
        .pad_x(FIELD_PAD_X)
        .pad_y(FIELD_PAD_Y)
        .rounded(theme::Rounding::Control)
        .fill(colors.mantle)
        .rim(colors.surface0);
    if let Some(drawn) = picture {
        field_box = field_box.child(drawn);
    } else {
        let style = TextStyle::new(size, weight).lh(line_height);
        field_box = field_box.child(card_view::field_view(
            state,
            value,
            key,
            style,
            ink,
            field_width,
        ));
        let refs = card_view::media_refs(value);
        if !refs.is_empty() {
            field_box = field_box.child(card_view::media_column(
                state,
                &refs,
                colors,
                180.0,
                field_width,
            ));
        }
    }
    col()
        .w_full()
        .child(detail_label(label, colors))
        .child(field_box)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the drawn picture needs the body, field, palette, and width"
)]
fn occlusion_picture(
    state: &AppState,
    rendered: &card_view::Rendered,
    index: usize,
    value: &str,
    colors: theme::Palette,
    field_width: f32,
) -> Option<El> {
    let image = rendered.occlusion.as_ref()?;
    let picture_field = card_view::media_refs(value)
        .iter()
        .any(|media| media.name == image.name);
    if !picture_field && !value.contains("image-occlusion:") {
        return None;
    }
    Some(
        card_view::occlusion_media(
            state,
            rendered,
            image,
            colors,
            180.0,
            field_width,
            picture_field,
        )
        .key(format!("browse-preview-occlusion-{index}")),
    )
}

fn detail_label(label: &str, colors: theme::Palette) -> El {
    text(label.to_owned())
        .font(TextStyle::new(12.0, 600.0).tracking(0.72))
        .text_case(rune::TextCase::Uppercase)
        .color(colors.subtext)
        .margin_b(Space::GROUP)
}

fn fact(label: &str, value: El, colors: theme::Palette) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .child(detail_label(label, colors))
        .child(value)
}

fn tag_row(tags: &[String], colors: theme::Palette) -> El {
    let mut row = row()
        .key("browse-preview-tags")
        .flex_wrap()
        .gap_by(Space::GROUP)
        .items_center();
    for tag in tags {
        row = row.child(tag_chip(tag, colors));
    }
    row
}

fn fields_to_draw<'a>(
    labels: &'a [String],
    values: &'a [String],
) -> impl Iterator<Item = (usize, &'a str, &'a str)> {
    labels
        .iter()
        .zip(values)
        .enumerate()
        .filter(|(_, (_, value))| !field_is_empty(value))
        .map(|(index, (label, value))| (index, label.as_str(), value.as_str()))
}

fn field_is_empty(value: &str) -> bool {
    plain_text(value).trim().is_empty()
        && card_view::media_refs(value).is_empty()
}

fn tag_chip(tag: &str, colors: theme::Palette) -> El {
    let hue = theme::tag_hue(tag, colors);
    row()
        .pad_x(Space::GROUP)
        .pad_y(Space::INLINE)
        .rounded(theme::Rounding::Chip)
        .fill(theme::alpha(hue, 0.16))
        .child(
            text(tag.to_owned())
                .font(TextStyle::new(12.0, 500.0))
                .color(theme::tag_ink(hue, colors)),
        )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a pair names both values, keys, and the palette"
)]
fn pair(
    left_label: &str,
    left_value: &str,
    left_key: &str,
    right_label: &str,
    right_value: &str,
    right_key: &str,
    colors: theme::Palette,
    left_tip: Option<&'static str>,
    right_tip: Option<&'static str>,
) -> El {
    let mut left = col()
        .grow(1.0)
        .min_w(0.0)
        .child(detail_label(left_label, colors))
        .child(
            text(left_value.to_owned())
                .key(left_key.to_owned())
                .font(VALUE_STYLE)
                .color(colors.text)
                .truncate()
                .w_full()
                .min_w(0.0)
                .help_when_truncated(left_value.to_owned()),
        );
    if let Some(tip) = left_tip {
        left = left.tip(tip);
    }
    let mut right = col()
        .grow(1.0)
        .min_w(0.0)
        .child(detail_label(right_label, colors))
        .child(
            text(right_value.to_owned())
                .key(right_key.to_owned())
                .font(VALUE_STYLE)
                .color(colors.text)
                .truncate()
                .w_full()
                .min_w(0.0)
                .help_when_truncated(right_value.to_owned()),
        );
    if let Some(tip) = right_tip {
        right = right.tip(tip);
    }
    row()
        .w_full()
        .gap_by(PREVIEW_KV_GAP)
        .child(left)
        .child(right)
}

fn ease_label(factor: u32) -> String {
    if factor == 0 {
        String::from("-")
    } else {
        format!("{}%", factor.div_euclid(10))
    }
}

fn interval_text(interval: i32) -> String {
    if interval != 0 {
        theme::interval_label(interval)
    } else {
        String::from("-")
    }
}

fn day_label(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0).map_or_else(
        || format!("{secs}"),
        |stamp| {
            stamp
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        },
    )
}
