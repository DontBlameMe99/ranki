//! Deck screen skeleton: page layout, summary, forecast, and deck dialogs.

use rune::{Cx, El, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit as kit;

use crate::{
    app::{Confirmation, State as AppState},
    components::{self, ButtonTone},
    icons,
    theme::{self, Style},
};

use super::{
    State,
    actions::{open_create, start_rename, study, submit_create, submit_rename},
    archive::{export_deck, import_deck},
    csv_import, refresh,
    style::state_colors,
    tree::{due_total, forecast_height},
};

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

impl State {
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let style = Style::new(colors, state.theme());
        let kit = state.kit();
        let nav_width =
            state.options.ui_state.nav_width.unwrap_or(theme::NAV_WIDTH);
        let width = theme::page_width(state.width, nav_width);
        let compact = theme::compact_content(state.width);
        let (px, pt, pb) = theme::page_padding(compact);
        let scroll = kit::ScrollBar::scroll_bar(
            col()
                .key("decks-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(colors.mantle)
                .scroll(ScrollSpec::default())
                .on_layout_tx(|s: &mut AppState, _, _| {
                    if s.decks_ui.stale {
                        refresh(s);
                    }
                })
                // The page inset sits on the content: a scroll viewport sizes
                // its scrollable height to its last child, so its own bottom
                // padding would never show at the end of the scroll.
                .child(
                    col()
                        .w_full()
                        .gap(theme::SPACE_SECTION)
                        .px(px)
                        .pt(pt)
                        .pb(pb)
                        .child(self.header(style, state.width))
                        .child(self.summary(state, style, compact, width))
                        .child(self.table(state, style, compact)),
                ),
            &kit,
        );
        scroll
    }

    pub fn overlays(
        &self,
        state: &AppState,
        _cx: &mut Cx<AppState>,
        layer: &mut Vec<El>,
        kit: &kit::Kit,
    ) {
        if let Some(menu) = self.menu {
            let filtered =
                state.store.filtered_deck(menu.id).ok().flatten().is_some();
            let today = crate::exam::local_day(crate::exam::now_secs());
            let planned = state.decks_ui.exam.iter().any(|status| {
                status.plan.deck == menu.id
                    && crate::exam::cram_allowed(&status.plan, today)
            });
            let mut builder = kit::Menu::new(format!("decks-menu-{}", menu.id))
                .label("Deck actions")
                .open(true)
                .on_close(|s: &mut AppState| s.decks_ui.menu = None)
                .item(
                    kit::MenuItem::new("Rename")
                        .icon(&icons::PENCIL)
                        .on_select_tx(move |s: &mut AppState, _tx: &mut Tx| {
                            s.decks_ui.menu = None;
                            start_rename(s, menu.id);
                        }),
                );
            if filtered {
                builder = builder
                    .item(
                        kit::MenuItem::new("Edit filter")
                            .icon(&icons::FILTER)
                            .on_select_tx(
                                move |s: &mut AppState, _tx: &mut Tx| {
                                    s.decks_ui.menu = None;
                                    crate::filtered_deck::open_edit(s, menu.id);
                                },
                            ),
                    )
                    .item(
                        kit::MenuItem::new("Rebuild cards")
                            .icon(&icons::REFRESH_CW)
                            .on_select_tx(
                                move |s: &mut AppState, _tx: &mut Tx| {
                                    s.decks_ui.menu = None;
                                    crate::filtered_deck::rebuild(s, menu.id);
                                },
                            ),
                    )
                    .item(
                        kit::MenuItem::new("Return cards")
                            .icon(&icons::ERASER)
                            .on_select_tx(
                                move |s: &mut AppState, _tx: &mut Tx| {
                                    s.decks_ui.menu = None;
                                    crate::filtered_deck::empty(s, menu.id);
                                },
                            ),
                    );
            } else {
                builder = builder
                    .item(
                        kit::MenuItem::new("Options")
                            .icon(&icons::SETTINGS)
                            .on_select_tx(
                                move |s: &mut AppState, _tx: &mut Tx| {
                                    s.decks_ui.menu = None;
                                    crate::deck_options::open(s, menu.id);
                                },
                            ),
                    )
                    .item(
                        kit::MenuItem::new("Exam date...")
                            .icon(&icons::CALENDAR_DAYS)
                            .on_select_tx(
                                move |s: &mut AppState, _tx: &mut Tx| {
                                    s.decks_ui.menu = None;
                                    crate::exam::open(s, menu.id);
                                },
                            ),
                    );
                if planned {
                    builder = builder.item(
                        kit::MenuItem::new("Study by exam date")
                            .icon(&icons::PLAY)
                            .on_select_tx(
                                move |s: &mut AppState, _tx: &mut Tx| {
                                    s.decks_ui.menu = None;
                                    crate::exam::start_cram(s, menu.id);
                                },
                            ),
                    );
                }
            }
            builder = builder
                .separator()
                .item(
                    kit::MenuItem::new("Export .apkg")
                        .icon(&icons::ARCHIVE)
                        .on_select_tx(move |s: &mut AppState, tx: &mut Tx| {
                            s.decks_ui.menu = None;
                            export_deck(s, menu.id, tx);
                        }),
                )
                .item(
                    kit::MenuItem::new("Remove")
                        .icon(&icons::TRASH)
                        .danger(true)
                        .on_select_tx(move |s: &mut AppState, _tx: &mut Tx| {
                            s.decks_ui.menu = None;
                            if let Some(deck) =
                                s.decks.iter().find(|deck| deck.id == menu.id)
                            {
                                s.confirmation =
                                    Some(Confirmation::RemoveDeck {
                                        id: menu.id,
                                        name: deck.name.clone(),
                                    });
                            }
                        }),
                );
            if let Some(point) = menu.at {
                builder = builder.at(point.x, point.y);
            }
            let _ = builder.build(kit, layer);
        }
        if self.create_open {
            dialog(
                state,
                kit,
                layer,
                "decks-create",
                "Create deck",
                &self.create_edit,
                self.create_error.as_deref(),
                "Create deck",
                |s: &mut AppState| &mut s.decks_ui.create_edit,
                |s: &mut AppState, tx: &mut Tx| submit_create(s, tx),
                |s: &mut AppState| s.decks_ui.create_open = false,
            );
        }
        csv_import::dialog(state, kit, layer);
        if let Some(id) = self.rename {
            dialog(
                state,
                kit,
                layer,
                "decks-rename",
                "Rename deck",
                &self.rename_edit,
                None,
                "Save",
                |s: &mut AppState| &mut s.decks_ui.rename_edit,
                move |s: &mut AppState, tx: &mut Tx| submit_rename(s, id, tx),
                |s: &mut AppState| s.decks_ui.rename = None,
            );
        }
    }

    fn header(&self, style: Style, viewport: f32) -> El {
        let colors = style.colors;
        let compact = theme::compact_content(viewport);
        let mobile = theme::is_mobile_width(viewport);
        let content = viewport - 2.0 * theme::page_padding(compact).0;
        let title = components::page_title("Decks", colors.text);
        let search = components::search_shell(colors, 0.0)
            .focus_within_ring(1.0, -1.0, colors.mauve)
            .child(components::icon(&icons::DECK_SEARCH, 18.0, colors.subtext))
            .child(
                rune::text_input(&self.search, theme::text_style(15.0, 400.0))
                    .key("decks-search")
                    .label("Search decks")
                    .single_line()
                    .grow(1.0)
                    .min_w(0.0)
                    .color(colors.text)
                    .placeholder(
                        "Search decks",
                        theme::placeholder_color(style.theme),
                    )
                    .caret(colors.text, theme::alpha(colors.mauve, 0.3))
                    .on_edit(|s: &mut AppState| &mut s.decks_ui.search)
                    .on_input_change(|s: &mut AppState, _| {
                        s.decks_ui.invalidate()
                    }),
            )
            .children(
                (!mobile).then(|| components::keycap(colors, false, "/")),
            );
        let search = if mobile {
            search.w_full().max_w(content)
        } else if compact {
            search.w_full().max_w(320.0)
        } else {
            search.w(320.0)
        };
        let import = toolbar_button(
            style,
            &icons::DECK_UPLOAD,
            "Import deck",
            "decks-import",
            import_deck,
        );
        let create = toolbar_button(
            style,
            &icons::DECK_PLUS,
            "Create deck",
            "decks-create-button",
            |state: &mut AppState, _tx: &mut Tx| {
                open_create(state);
            },
        );
        let filtered = toolbar_button(
            style,
            &icons::DECK_SEARCH,
            "Filtered deck",
            "decks-filtered-button",
            |state: &mut AppState, _tx: &mut Tx| {
                crate::filtered_deck::open_create(state);
            },
        );
        let actions = row()
            .flex_wrap()
            .items_center()
            .gap(theme::SPACE_RELATED)
            .min_w(0.0);
        let actions = if compact {
            actions.w_full().justify_start()
        } else {
            actions.justify_end()
        };
        row()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(theme::SPACE_BLOCK)
            .child(title)
            .child(
                actions
                    .child(search)
                    .child(import)
                    .child(filtered)
                    .child(create),
            )
    }

    fn summary(
        &self,
        state: &AppState,
        style: Style,
        compact: bool,
        width: f32,
    ) -> El {
        let colors = style.colors;
        let due = due_total(self.totals);
        let big_size = if compact { 56.0 } else { 72.0 };
        let big = col().child(
            text(due.to_string())
                .font(theme::text_style(big_size, 700.0).lh(big_size))
                .color(colors.mauve),
        );
        let due_label = text("Due today")
            .font(theme::text_style(15.0, 400.0))
            .color(colors.subtext);
        let due_label = if compact {
            due_label.wrap().max_w(110.0)
        } else {
            due_label
        };
        let study_all = components::interaction(
            components::tone_shades(ButtonTone::Primary, style),
            row()
                .key("decks-study-all")
                .h(56.0)
                .items_center()
                .justify_center()
                .gap(theme::SPACE_GROUP)
                .px(29.0)
                .radius(28.0)
                .fill(colors.mauve)
                .font(theme::text_style(16.0, 600.0))
                .color(colors.crust)
                .cursor(rune::Cursor::Pointer)
                .child(components::icon(&icons::DECK_PLAY, 18.0, colors.crust))
                .child({
                    let label = text("Study")
                        .font(theme::text_style(16.0, 600.0))
                        .color(colors.crust);
                    if compact {
                        label.wrap().max_w(40.0)
                    } else {
                        label
                    }
                }),
        )
        .border(1.0, colors.mauve)
        .focus_ring(2.0, 2.0, colors.mauve)
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            study(state, None, tx)
        });
        let queues = row()
            .w_full()
            .gap(theme::SPACE_BLOCK)
            .pt(21.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface1)
            .child(queue_stat(
                colors,
                "New",
                self.totals.new_cards,
                colors.blue,
            ))
            .child(queue_stat(
                colors,
                "Learning",
                self.totals.learning_cards,
                colors.red,
            ))
            .child(queue_stat(
                colors,
                "Review",
                self.totals.review_cards,
                colors.green,
            ));
        let due_panel = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(theme::SPACE_SECTION)
            .padding(25.0)
            .radius(theme::PANEL_RADIUS)
            .fill(colors.surface0)
            .border(1.0, colors.surface0)
            .child(
                col().child(due_label).child(
                    row()
                        .w_full()
                        .mt(8.0)
                        .items_center()
                        .justify_between()
                        .gap(theme::SPACE_BLOCK)
                        .child(big)
                        .child(study_all),
                ),
            )
            .child(queues);
        let forecast_panel = self.forecast_panel(state);
        if compact {
            col()
                .w_full()
                .gap(theme::SPACE_SECTION)
                .child(due_panel)
                .child(forecast_panel.w_full())
        } else {
            row()
                .w_full()
                .gap(theme::SPACE_SECTION)
                .items_stretch()
                .child(due_panel)
                .child(forecast_panel.w(width.min(380.0)))
        }
    }

    fn forecast_panel(&self, state: &AppState) -> El {
        let colors = state.colors();
        let total = self
            .forecast
            .iter()
            .fold(0usize, |sum, count| sum.saturating_add(*count));
        let mut bars = row().w_full().h(168.0).items_end().gap(10.0);
        for (index, count) in self.forecast.iter().enumerate() {
            let day = self
                .today
                .saturating_add(i64::try_from(index).unwrap_or(i64::MAX));
            let absolute =
                self.collection_start.div_euclid(86_400).saturating_add(day);
            let weekday =
                usize::try_from(absolute.saturating_add(4).rem_euclid(7))
                    .ok()
                    .and_then(|index| WEEKDAYS.get(index))
                    .copied()
                    .unwrap_or("Sun");
            bars = bars.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .justify_end()
                    .gap(6.0)
                    .child(
                        text(count.to_string())
                            .font(theme::text_style(12.0, 600.0))
                            .color(colors.text),
                    )
                    .child(
                        el().w_full()
                            .h(forecast_height(*count))
                            .radius(6.0)
                            .fill(if *count == 0 {
                                colors.surface0
                            } else {
                                colors.mauve
                            }),
                    )
                    .child(
                        text(weekday)
                            .font(theme::text_style(12.0, 400.0))
                            .color(if index == 0 {
                                colors.mauve
                            } else {
                                colors.subtext
                            }),
                    ),
            );
        }
        col()
            .padding(25.0)
            .radius(theme::PANEL_RADIUS)
            .fill(colors.base)
            .border(1.0, colors.surface0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        text("Next 7 days")
                            .font(theme::text_style(18.0, 600.0))
                            .color(colors.text),
                    )
                    .child(
                        row()
                            .px(12.0)
                            .py(4.0)
                            .radius(12.0)
                            .fill(colors.surface0)
                            .child(
                                text(format!("{total} due"))
                                    .font(theme::text_style(13.0, 600.0))
                                    .color(colors.mauve),
                            ),
                    ),
            )
            .child(if self.forecast.is_empty() {
                row()
                    .h(168.0)
                    .mt(20.0)
                    .items_center()
                    .justify_center()
                    .child(
                        text("7-day forecast unavailable")
                            .font(theme::text_style(12.0, 400.0))
                            .color(colors.overlay),
                    )
            } else {
                bars.mt(20.0)
            })
    }
}

pub(super) fn toolbar_button(
    style: Style,
    glyph: &'static rune::Icon,
    label: &'static str,
    key: &'static str,
    handler: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let colors = style.colors;
    let shades = components::tone_shades(ButtonTone::Neutral, style);
    components::pressable(
        shades,
        row()
            .key(key)
            .h(44.0)
            .items_center()
            .justify_center()
            .gap(theme::SPACE_GROUP)
            .px(19.0)
            .radius(12.0)
            .fill(shades.fill)
            .font(theme::text_style(14.0, 500.0))
            .color(colors.text)
            .child(components::icon(glyph, 18.0, colors.text))
            .child(
                text(label)
                    .font(theme::text_style(14.0, 500.0))
                    .color(colors.text),
            )
            .on_press_tx(handler),
    )
    .border(1.0, colors.surface0)
}

fn queue_stat(
    colors: theme::Palette,
    label: &'static str,
    value: usize,
    color: rune::Color,
) -> El {
    col()
        .grow(1.0)
        .gap(theme::SPACE_INLINE)
        .child(
            row()
                .items_center()
                .gap(theme::SPACE_GROUP)
                .child(el().size(8.0, 8.0).radius(4.0).fill(color))
                .child(
                    text(label)
                        .font(theme::text_style(14.0, 400.0))
                        .color(colors.subtext),
                ),
        )
        .child(
            text(value.to_string())
                .font(theme::text_style(24.0, 700.0))
                .color(colors.text),
        )
}

fn dialog<F, C, S>(
    state: &AppState,
    kit: &kit::Kit,
    layer: &mut Vec<El>,
    key: &'static str,
    title: &'static str,
    edit: &TextEdit,
    error: Option<&str>,
    submit_label: &'static str,
    access: F,
    submit: C,
    close: S,
) where
    F: for<'a> Fn(&'a mut AppState) -> &'a mut TextEdit + 'static,
    C: Fn(&mut AppState, &mut Tx) + 'static,
    S: Fn(&mut AppState) + Clone + 'static,
{
    let on_close = close.clone();
    let mut body = col()
        .w_full()
        .padding(crate::theme::SPACE_SECTION)
        .pt(0.0)
        .gap(crate::theme::SPACE_BLOCK)
        .child(
            kit::Field::new()
                .label("Name")
                .control(
                    kit::TextInput::new(edit)
                        .label("Deck name")
                        .placeholder("Deck name")
                        .width(None)
                        .on_edit(access)
                        .build(kit),
                )
                .build(kit),
        );
    if let Some(error) = error {
        body = body.child(
            text(error)
                .font(theme::text_style(12.0, 400.0))
                .color(state.colors().red),
        );
    }
    let commit_key = format!("{key}-submit");
    let cancel_key = format!("{key}-cancel");
    let commit = submit;
    let cancel = close.clone();
    body = body.child(
        row()
            .w_full()
            .justify_end()
            .gap(crate::theme::SPACE_RELATED)
            .child(
                components::button(
                    state_colors(state),
                    ButtonTone::Neutral,
                    "Cancel",
                )
                .key(cancel_key)
                .on_press_tx(
                    move |state: &mut AppState, _tx: &mut Tx| cancel(state),
                ),
            )
            .child(
                components::button(
                    state_colors(state),
                    ButtonTone::Primary,
                    submit_label,
                )
                .key(commit_key)
                .on_press_tx(
                    move |state: &mut AppState, tx: &mut Tx| commit(state, tx),
                ),
            ),
    );
    kit::Dialog::new(key, title)
        .width(420.0)
        .fit()
        .open(true)
        .on_close(on_close)
        .child(body)
        .build(kit, layer);
}
