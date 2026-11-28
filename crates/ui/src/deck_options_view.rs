//! Deck options dialog.

use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::{CancelDialog, ConfirmDialog, Root},
    components::Interaction,
    theme::{SPACE_INLINE, SPACE_RELATED, alpha},
};

impl Root {
    pub(crate) fn render_deck_options(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let colors = self.colors();
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 32.).clamp(0., 480.);
        let height = (f32::from(viewport.height) - 32.).clamp(0., 752.);
        let Some(options) = self.deck_options.as_ref() else {
            return div().into_any_element();
        };
        let error = options.error.clone();
        let deck_name = options.deck_name.clone();
        let ignore = options.ignore_review_limit;
        let field =
            |label: &'static str,
             value: gpui::Entity<crate::text_field::TextField>| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SPACE_INLINE))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(40.))
                            .px(px(12.))
                            .rounded(px(10.))
                            .bg(colors.surface0)
                            .border_1()
                            .border_color(colors.surface1)
                            .child(div().flex_1().min_w(px(0.)).child(value)),
                    )
            };

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(alpha(colors.crust, 0.7))
            .occlude()
            .id("deck-options-backdrop")
            .debug_selector(|| "deck-options-backdrop".to_owned())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.cancel_deck_options(window, cx);
            }))
            .key_context("ranki_dialog")
            .track_focus(&self.dialog_focus)
            .on_action(cx.listener(|this, _: &ConfirmDialog, window, cx| {
                this.save_deck_options(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CancelDialog, window, cx| {
                this.cancel_deck_options(window, cx);
            }))
            .child(
                div()
                    .w(px(width))
                    .h(px(height))
                    .min_w(px(0.))
                    .id("deck-options-modal")
                    .debug_selector(|| "deck-options-modal".to_owned())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(16.))
                    .rounded(px(24.))
                    .bg(colors.mantle)
                    .border_1()
                    .border_color(colors.surface0)
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Options: {deck_name}")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .id("deck-options-scroll")
                            .overflow_scroll()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(colors.mauve)
                                    .child("Daily limits"),
                            )
                            .child(field(
                                "New cards/day (preset)",
                                options.new_per_day.clone(),
                            ))
                            .child(field(
                                "New cards/day (this deck only)",
                                options.new_limit.clone(),
                            ))
                            .child(field(
                                "Maximum reviews/day (preset)",
                                options.reviews_per_day.clone(),
                            ))
                            .child(field(
                                "Maximum reviews/day (this deck only)",
                                options.review_limit.clone(),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(SPACE_RELATED))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .child(
                                                "New cards ignore review limit (whole collection)",
                                            ),
                                    )
                                    .child(
                                        Interaction::surface(colors)
                                            .apply(
                                                div()
                                                    .id(SharedString::from(
                                                        "deck-options-ignore",
                                                    ))
                                                    .debug_selector(|| {
                                                        "deck-options-ignore".to_owned()
                                                    })
                                                    .w(px(44.))
                                                    .h(px(26.))
                                                    .rounded(px(13.))
                                                    .bg(if ignore {
                                                        colors.mauve
                                                    } else {
                                                        colors.surface1
                                                    })
                                                    .cursor_pointer(),
                                            )
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    if let Some(options) =
                                                        this.deck_options.as_mut()
                                                    {
                                                        options
                                                            .ignore_review_limit =
                                                            !options
                                                                .ignore_review_limit;
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(colors.mauve)
                                    .child("Learning steps"),
                            )
                            .child(field(
                                "Learning steps (1m 10m)",
                                options.learning_steps.clone(),
                            ))
                            .child(field(
                                "Relearning steps (10m)",
                                options.relearning_steps.clone(),
                            ))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(colors.mauve)
                                    .child("FSRS"),
                            )
                            .child(field(
                                "Desired retention (preset)",
                                options.desired_retention.clone(),
                            ))
                            .child(field(
                                "Desired retention (this deck only)",
                                options.desired_retention_override.clone(),
                            )),
                    )
                    .children(error.map(|message| {
                        div()
                            .text_size(px(13.))
                            .text_color(colors.red)
                            .child(message)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(SPACE_RELATED))
                            .child(
                                Interaction::surface(colors)
                                    .apply(
                                        div()
                                            .id("deck-options-copy")
                                            .debug_selector(|| {
                                                "deck-options-copy".to_owned()
                                            })
                                            .px(px(SPACE_RELATED))
                                            .py(px(SPACE_INLINE))
                                            .rounded(px(10.))
                                            .cursor_pointer()
                                            .child("Copy preset for this deck"),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.make_deck_options_exclusive(
                                            window, cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(SPACE_INLINE))
                                    .child(
                                        Interaction::surface(colors)
                                            .apply(
                                                div()
                                                    .id("deck-options-cancel")
                                                    .debug_selector(|| {
                                                        "deck-options-cancel"
                                                            .to_owned()
                                                    })
                                                    .px(px(SPACE_RELATED))
                                                    .py(px(SPACE_INLINE))
                                                    .rounded(px(10.))
                                                    .cursor_pointer()
                                                    .child("Cancel"),
                                            )
                                            .on_click(cx.listener(
                                                |this, _, window, cx| {
                                                    this.cancel_deck_options(
                                                        window, cx,
                                                    );
                                                },
                                            )),
                                    )
                                    .child(
                                        Interaction::accent(self.style())
                                            .apply(
                                                div()
                                                    .id("deck-options-save")
                                                    .debug_selector(|| {
                                                        "deck-options-save".to_owned()
                                                    })
                                                    .px(px(SPACE_RELATED))
                                                    .py(px(SPACE_INLINE))
                                                    .rounded(px(10.))
                                                    .bg(colors.mauve)
                                                    .text_color(colors.base)
                                                    .cursor_pointer()
                                                    .child("Save"),
                                            )
                                            .on_click(cx.listener(
                                                |this, _, window, cx| {
                                                    this.save_deck_options(
                                                        window, cx,
                                                    );
                                                },
                                            )),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}
