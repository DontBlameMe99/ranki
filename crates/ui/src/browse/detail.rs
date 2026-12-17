use crate::components::Tip;
use rune::{El, ScrollSpec, TextStyle, col, row, text};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    card_view, components,
    theme::{self, Bordered, Style},
};

use super::data::{BrowserRow, plain_text};
use super::metrics::{
    FIELD_PAD_X, FIELD_PAD_Y, MOBILE_PREVIEW_MIN_HEIGHT, PREVIEW_GAP,
    PREVIEW_KV_GAP, PREVIEW_STICKY_TOP, PREVIEW_WIDTH,
};
use crate::theme::Pad;
use crate::theme::Space;

const VALUE_STYLE: TextStyle = TextStyle::new(15.0, 400.0);

#[derive(Clone, Copy)]
pub(super) struct DetailLayout {
    pub(super) wide: bool,
    pub(super) max_height: f32,
    pub(super) field_width: f32,
}

struct PanelFrame {
    detail: El,
    content: El,
}

struct FieldRender<'a> {
    field: FieldPreview<'a>,
    colors: theme::Palette,
    style: TextStyle,
    key: String,
    ink: rune::Color,
}

#[derive(Clone, Copy)]
struct FieldPreview<'a> {
    index: usize,
    label: &'a str,
    value: &'a str,
}

#[derive(Clone, Copy)]
struct PairSide<'a> {
    label: &'a str,
    value: &'a str,
    key: &'a str,
    tip: Option<&'static str>,
}

struct DetailView<'a> {
    browse: &'a super::State,
    state: &'a AppState,
    layout: &'a DetailLayout,
    style: theme::Style,
    colors: theme::Palette,
    kit: kit::Kit,
}

impl super::State {
    pub(super) fn detail(&self, state: &AppState, layout: &DetailLayout) -> El {
        DetailView::new(self, state, layout).build()
    }
}

impl<'a> DetailView<'a> {
    fn new(
        browse: &'a super::State,
        state: &'a AppState,
        layout: &'a DetailLayout,
    ) -> Self {
        let style = theme::Style::new(state.colors(), state.theme());
        Self {
            browse,
            state,
            layout,
            style,
            colors: style.colors,
            kit: state.kit(),
        }
    }

    fn build(&self) -> El {
        let style = self.style;
        let detail_key = self
            .browse
            .selection
            .primary()
            .map_or_else(String::new, |id| format!("-{id}"));
        let mut detail = col()
            .key(format!("browse-detail{detail_key}"))
            .w(if self.layout.wide { PREVIEW_WIDTH } else { 0.0 })
            .min_w(0.0);
        if !self.layout.wide {
            detail = detail.w_full().min_h(MOBILE_PREVIEW_MIN_HEIGHT);
        }
        detail = detail
            .max_h(self.layout.max_height)
            .scroll(ScrollSpec::default());
        // Bottom padding sits on the content: a scroll viewport sizes to its last child and never shows its own bottom padding.
        let mut content = col()
            .key("browse-preview-content")
            .w_full()
            .min_w(0.0)
            .gap_by(PREVIEW_GAP)
            .pad(theme::PANEL_PADDING);
        let Some(id) = self.browse.selection.primary() else {
            return self.preview_shell(style, PanelFrame { detail, content });
        };
        let Some(card) = self.browse.rows.get(id) else {
            return self.preview_shell(style, PanelFrame { detail, content });
        };
        content.push_child(
            text("Card preview")
                .key("browse-preview-title")
                .font(theme::text_style(18.0, 600.0))
                .color(self.colors.text),
        );
        content = self.facts(content, card);
        let model = self
            .state
            .models
            .iter()
            .find(|entry| entry.id == card.note.model_id);
        let labels: &[String] =
            model.map_or(&[], |entry| entry.fields.as_slice());
        let occlusion = model
            .filter(|entry| entry.is_image_occlusion())
            .map(|entry| {
                card_view::CardView::new(entry, &card.note)
                    .page(card.ordinal, card_view::Side::Question)
                    .build()
            })
            .filter(|rendered| rendered.occlusion.is_some());
        for (index, label, value) in fields_to_draw(labels, &card.note.fields) {
            content = content.child(self.field_preview(
                FieldPreview {
                    index,
                    label,
                    value,
                },
                occlusion.as_ref(),
            ));
        }
        self.preview_shell(style, PanelFrame { detail, content })
    }

    fn preview_shell(&self, style: Style, frame: PanelFrame) -> El {
        let PanelFrame { detail, content } = frame;
        preview_panel(
            components::scrolling_panel(
                &self.kit,
                style,
                detail.child(content),
            ),
            self.layout.wide,
        )
    }

    fn facts(&self, mut content: El, card: &BrowserRow) -> El {
        let colors = self.colors;
        let Some(id) = self.browse.selection.primary() else {
            return content;
        };
        let path = self
            .browse
            .hits
            .iter()
            .find(|hit| hit.card_id == *id)
            .map_or(card.deck.as_str(), |hit| hit.deck_path.as_str());
        let deck_label = components::deck_label(path);
        content.push_child(self.pair(
            PairSide {
                label: "Deck",
                value: &deck_label,
                key: "browse-preview-deck",
                tip: Some("Deck this card belongs to."),
            },
            PairSide {
                label: "Note type",
                value: &card.model,
                key: "browse-preview-note-type",
                tip: Some("Note type this card was made from."),
            },
        ));
        let last_review = card
            .last_review_secs
            .map_or_else(|| String::from("-"), day_label);
        content.push_child(self.pair(
            PairSide {
                label: "Due",
                value: &card.due,
                key: "browse-preview-due",
                tip: Some("When this card is next due."),
            },
            PairSide {
                label: "Last review",
                value: &last_review,
                key: "browse-preview-last-review",
                tip: Some("When this card was last reviewed."),
            },
        ));
        let reps = card.reps.to_string();
        let lapses = card.lapses.to_string();
        content.push_child(self.pair(
            PairSide {
                label: "Reps",
                value: &reps,
                key: "browse-preview-reps",
                tip: Some("Times this card was reviewed."),
            },
            PairSide {
                label: "Lapses",
                value: &lapses,
                key: "browse-preview-lapses",
                tip: Some("Times this card was forgotten."),
            },
        ));
        let ease = ease_label(card.factor);
        let interval = interval_text(card.interval);
        content.push_child(self.pair(
            PairSide {
                label: "Ease factor",
                value: &ease,
                key: "browse-preview-ease",
                tip: Some("Higher ease means longer gaps after a good answer."),
            },
            PairSide {
                label: "Interval",
                value: &interval,
                key: "browse-preview-interval",
                tip: Some("Gap until the next review."),
            },
        ));
        if !card.tags.is_empty() {
            content.push_child(tags_fact(&card.tags, colors));
        }
        content
    }

    fn pair(&self, left: PairSide<'_>, right: PairSide<'_>) -> El {
        let colors = self.colors;
        let mut left_el = col()
            .grow(1.0)
            .min_w(0.0)
            .child(detail_label(left.label, colors))
            .child(
                text(left.value.to_owned())
                    .key(left.key.to_owned())
                    .font(VALUE_STYLE)
                    .color(colors.text)
                    .truncate()
                    .w_full()
                    .min_w(0.0)
                    .help_when_truncated(left.value.to_owned()),
            );
        if let Some(tip) = left.tip {
            left_el = left_el.tip(tip);
        }
        let mut right_el = col()
            .grow(1.0)
            .min_w(0.0)
            .child(detail_label(right.label, colors))
            .child(
                text(right.value.to_owned())
                    .key(right.key.to_owned())
                    .font(VALUE_STYLE)
                    .color(colors.text)
                    .truncate()
                    .w_full()
                    .min_w(0.0)
                    .help_when_truncated(right.value.to_owned()),
            );
        if let Some(tip) = right.tip {
            right_el = right_el.tip(tip);
        }
        row()
            .w_full()
            .gap_by(PREVIEW_KV_GAP)
            .child(left_el)
            .child(right_el)
    }

    fn field_preview(
        &self,
        field: FieldPreview<'_>,
        occlusion: Option<&card_view::Rendered>,
    ) -> El {
        let colors = self.colors;
        let key = if field.index == 0 {
            "browse-preview-front".to_owned()
        } else if field.index == 1 {
            "browse-preview-back".to_owned()
        } else {
            format!("browse-preview-field-{}", field.index)
        };
        let (size, weight, ink, line_height) = if field.index == 1 {
            (20.0, 600.0, colors.mauve, 30.0)
        } else {
            (15.0, 400.0, colors.text, 22.5)
        };
        let picture = occlusion
            .and_then(|rendered| self.occlusion_picture(&field, rendered));
        let mut field_box = col()
            .w_full()
            .gap_by(Space::RELATED)
            .pad_x(FIELD_PAD_X)
            .pad_y(FIELD_PAD_Y)
            .rounded(theme::Rounding::Control)
            .fill(colors.mantle)
            .rim(colors.surface0);
        let body = picture.unwrap_or_else(|| {
            let style = TextStyle::new(size, weight).lh(line_height);
            self.render_field(FieldRender {
                field,
                colors,
                style,
                key,
                ink,
            })
        });
        field_box = field_box.child(body);
        col()
            .w_full()
            .child(detail_label(field.label, colors))
            .child(field_box)
    }

    fn render_field(&self, render: FieldRender<'_>) -> El {
        let FieldRender {
            field,
            colors,
            style,
            key,
            ink,
        } = render;
        let mut out = col().w_full().child(
            card_view::FieldView::new(self.state, field.value, style)
                .key(key)
                .base(ink)
                .width(self.layout.field_width)
                .build(),
        );
        let refs = card_view::media_refs(field.value);
        if !refs.is_empty() {
            out = out.child(
                card_view::MediaView::new(self.state, colors)
                    .size(180.0, self.layout.field_width)
                    .column(&refs),
            );
        }
        out
    }

    fn occlusion_picture(
        &self,
        field: &FieldPreview<'_>,
        rendered: &card_view::Rendered,
    ) -> Option<El> {
        let image = rendered.occlusion.as_ref()?;
        let picture_field = card_view::media_refs(field.value)
            .iter()
            .any(|media| media.name == image.name);
        if !picture_field && !field.value.contains("image-occlusion:") {
            return None;
        }
        Some(
            card_view::OcclusionView::new(self.state, rendered, self.colors)
                .media(image)
                .size(180.0, self.layout.field_width)
                .reveal(picture_field)
                .build()
                .key(format!("browse-preview-occlusion-{}", field.index)),
        )
    }
}

fn tags_fact(tags: &[String], colors: theme::Palette) -> El {
    fact("Tags", tag_row(tags, colors), colors).tip("Tags on this note.")
}

fn preview_panel(scrolled: El, wide: bool) -> El {
    if wide {
        scrolled.sticky_top(PREVIEW_STICKY_TOP.px())
    } else {
        scrolled
    }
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
