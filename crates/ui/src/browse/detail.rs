//! Browse detail panel: the selected card's breadcrumb, fields, and media.

use rune::{El, ScrollSpec, TextStyle, col, row, text};
use rune_kit::{self as kit, ScrollBar};

use crate::{app::State as AppState, card_view, theme};

use super::metrics::{
    FIELD_BORDER, FIELD_PAD_X, FIELD_PAD_Y, MOBILE_PREVIEW_MIN_HEIGHT,
    PAGE_PAD_BOTTOM_MOBILE, PANEL_RADIUS, PREVIEW_GAP, PREVIEW_KV_GAP,
    PREVIEW_STICKY_TOP, PREVIEW_WIDTH,
};

impl super::State {
    #[expect(
        clippy::too_many_lines,
        reason = "one preview panel builds the breadcrumb, key values, and fields"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the preview needs state, width, the measured height, and the field width"
    )]
    pub(super) fn detail(
        &self,
        state: &AppState,
        wide: bool,
        available_height: f32,
        field_width: f32,
    ) -> El {
        let colors = state.colors();
        let min_height = if wide { 0.0 } else { MOBILE_PREVIEW_MIN_HEIGHT };
        let kit = state.kit();
        let detail_key = self
            .selected
            .primary()
            .map_or_else(String::new, |id| format!("-{id}"));
        let mut detail = col()
            .key(format!("browse-detail{detail_key}"))
            .w(if wide { PREVIEW_WIDTH } else { 0.0 })
            .min_w(0.0)
            .gap(PREVIEW_GAP)
            .padding(theme::PANEL_PADDING)
            .radius(PANEL_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0);
        let page_scroll = !wide
            && available_height + PAGE_PAD_BOTTOM_MOBILE
                < MOBILE_PREVIEW_MIN_HEIGHT;
        if !page_scroll {
            detail = detail
                .max_h(available_height.max(min_height))
                .scroll(ScrollSpec::default());
        }
        if wide {
            detail = detail.sticky_top(PREVIEW_STICKY_TOP);
        } else {
            detail = detail.w_full().min_h(MOBILE_PREVIEW_MIN_HEIGHT);
        }
        let Some(id) = self.selected.primary() else {
            detail.push_child(
                col().grow(1.0).center().child(
                    text("Select a card to preview it")
                        .font(theme::TEXT_CAPTION)
                        .color(colors.subtext),
                ),
            );
            return detail
                .scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit));
        };
        let Some(card) = self.rows.get(&id) else {
            return detail
                .scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit));
        };
        detail.push_child(
            text("Card preview")
                .key("browse-preview-title")
                .font(theme::text_style(18.0, 600.0))
                .color(colors.text),
        );
        let path = self
            .hits
            .iter()
            .find(|hit| hit.card_id == id)
            .map_or(card.deck.as_str(), |hit| hit.deck_path.as_str());
        let mut crumb = row()
            .key("browse-preview-crumb")
            .w_full()
            .gap(theme::SPACE_GROUP)
            .items_center();
        for (index, segment) in path.split("::").enumerate() {
            crumb = crumb.child(crumb_text(segment, index == 0, colors));
        }
        detail.push_child(crumb);
        detail.push_child(
            row()
                .w_full()
                .gap(PREVIEW_KV_GAP)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(detail_label("Note type", colors))
                        .child(
                            text(card.model.clone())
                                .key("browse-preview-note-type")
                                .font(TextStyle::new(15.0, 400.0))
                                .color(colors.text),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(detail_label("Due", colors))
                        .child(
                            text(card.due.clone())
                                .key("browse-preview-due")
                                .font(TextStyle::new(15.0, 400.0))
                                .color(colors.text),
                        ),
                ),
        );
        let model = state
            .models
            .iter()
            .find(|entry| entry.id == card.note.model_id);
        let labels: &[String] =
            model.map_or(&[], |entry| entry.fields.as_slice());
        // Image occlusion fields draw masks over a picture instead of text.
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
        for (index, (label, value)) in
            labels.iter().zip(card.note.fields.iter()).enumerate()
        {
            let source = card.source.as_deref().filter(|_| index == 0);
            detail = detail.child(field_preview(
                state,
                index,
                label,
                value,
                source,
                colors,
                field_width,
                occlusion.as_ref(),
            ));
        }
        detail.scroll_bar_styled(kit::ScrollBarStyle::from_kit(&kit))
    }
}

/// One note field with the images it references, so a card preview shows what
/// the card shows.
#[expect(
    clippy::too_many_arguments,
    reason = "a field preview needs its index, label, value, palette, and width"
)]
fn field_preview(
    state: &AppState,
    index: usize,
    label: &str,
    value: &str,
    source_tag: Option<&str>,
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
        .gap(theme::SPACE_RELATED)
        .px(FIELD_PAD_X)
        .py(FIELD_PAD_Y)
        .radius(12.0)
        .fill(colors.mantle)
        .border(FIELD_BORDER, colors.surface0);
    if let Some(drawn) = picture {
        field_box = field_box.child(drawn);
        if let Some(tag) = source_tag {
            field_box = field_box.child(
                text(format!("({tag})"))
                    .font(theme::TEXT_CAPTION)
                    .color(colors.subtext),
            );
        }
    } else {
        let mut content = value.to_owned();
        if let Some(tag) = source_tag {
            content.push_str(" (");
            content.push_str(tag);
            content.push(')');
        }
        let style = TextStyle::new(size, weight).lh(line_height);
        field_box = field_box.child(card_view::field_view(
            state,
            &content,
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

/// The image behind the masks, drawn for the field that owns it: the mask
/// field shows the card's occluded question, the picture field outlines every
/// mask instead.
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
        .mb(6.0)
}

fn crumb_text(segment: &str, first: bool, colors: theme::Palette) -> El {
    let mut crumb = row().gap(theme::SPACE_GROUP).items_center();
    if !first {
        crumb = crumb.child(
            text("›")
                .font(TextStyle::new(14.0, 400.0))
                .color(colors.subtext),
        );
    }
    crumb.child(
        text(segment.to_owned())
            .font(TextStyle::new(14.0, 600.0))
            .color(colors.mauve)
            .truncate()
            .min_w(0.0),
    )
}
