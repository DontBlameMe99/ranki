//! Deck screen skeleton: page layout, summary, forecast, and deck dialogs.

use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use rune::{Cx, El, TextEdit, Tx, col, el, row, text};
use rune_kit as kit;
use std::rc::Rc;

use crate::{
    app::{Confirmation, State as AppState, UiAction, dispatch},
    components::{self, Tone, toolbar_button},
    icons, menu,
    theme::{self, Bordered, Style},
};

use super::{
    State,
    actions::{open_create, start_rename, submit_create, submit_rename},
    archive::{export_dialog, import_deck, import_dialog, open_export},
    csv_import, pull, refresh,
    style::state_colors,
    tree::{due_total, forecast_segments},
};

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

impl State {
    pub fn view(&self, state: &AppState, _cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let style = Style::new(colors, state.theme());
        let kit = state.kit();
        let nav_width = state.nav.width(state);
        let width = theme::page_width(state.width, nav_width);
        let compact = theme::compact_content(state.width);
        let (px, _, _) = theme::page_padding(compact);
        let content = state.width
            - theme::visible_nav_width(state.width, nav_width)
            - px.times(2).px();
        let pull_on = pull::enabled(state);
        let mut page = components::Page::new(style, "decks-scroll", compact);
        if pull_on {
            page = page.on_scroll_offset(pull::observe(
                self.pull_spin.clone(),
                self.pull_fade.clone(),
                self.pull_drop.clone(),
                Rc::clone(&self.pull_track),
            ));
        }
        let page = page
            .on_layout(|s: &mut AppState, _, tx| {
                if s.decks_ui.stale {
                    refresh(s);
                } else {
                    tx.live_only();
                }
            })
            .child(self.header(style, state.width))
            .child(self.summary(state, style, compact, width))
            .child(self.table(state, style, compact, content))
            .build(&kit);
        // The wrapper is always there, even when the pull is off: taking it
        // away would change the page's ancestor path and lose its scroll
        // position the frame a conflict turns the pull off.
        let mut wrapped = el().w_full().h_full().min_h(0.0).child(page);
        if pull_on {
            wrapped = wrapped
                .on_drag_any(pull::drag(
                    self.pull_spin.clone(),
                    self.pull_fade.clone(),
                    self.pull_drop.clone(),
                    Rc::clone(&self.pull_track),
                ))
                .child(self.pull_indicator(state, style));
        }
        wrapped
    }

    /// The pull-to-refresh spinner pinned over the top of the page. While a
    /// pull is in hand it turns with the finger and fades in with the depth.
    /// While a sync runs it turns on its own. Touches fall through it to the
    /// page, which is what the finger is dragging. It sits well below the
    /// top edge, clear of punch-hole cameras on some phone screens.
    fn pull_indicator(&self, state: &AppState, style: Style) -> El {
        let colors = style.colors;
        let busy = state.sync.busy();
        // Mauve while pulling but not armed. Green from the threshold on,
        // through the sync it starts, so the arc never changes color mid-gesture.
        let ink = if self.pull_armed || busy {
            colors.green
        } else {
            colors.mauve
        };
        let glyph = if busy {
            components::spinning_spinner(ink, 26.0)
        } else {
            components::spinner(ink, 26.0).live_rotation(&self.pull_spin)
        };
        let mut indicator = col()
            .key("decks-pull")
            .pin(Some(0.0), Some(34.0), Some(0.0), None)
            .w_full()
            .pad(Space::RELATED)
            .items_center()
            .inert()
            .child(glyph);
        if busy {
            // Rest where an armed pull leaves the arc, so releasing into a
            // sync does not snap it up to the pin.
            indicator = indicator.offset(0.0, pull::DROP_MAX + pull::DROP_REST);
        } else {
            indicator = indicator
                .live_opacity(&self.pull_fade)
                .live_offset(&self.pull_drop);
        }
        indicator
    }
}

/// The deck menu, drawn here and on the browse screen, whose deck rows open
/// the same menu. Its rows act on the app state, and the dialogs they open
/// draw through `dialogs_overlay`, so every row works from either screen.
pub fn menu_overlay(state: &AppState, kit: &kit::Kit, layer: &mut Vec<El>) {
    let Some(menu) = state.decks_ui.menu else {
        return;
    };
    let filtered = state.store.filtered_deck(menu.id).ok().flatten().is_some();
    let today = crate::exam::local_day(crate::exam::now_secs());
    let planned = state.decks_ui.exam.iter().any(|status| {
        status.plan.deck == menu.id
            && crate::exam::cram_allowed(&status.plan, today)
    });
    let mut builder = kit::Menu::new(format!("decks-menu-{}", menu.id))
        .label("Deck actions")
        .open(true)
        .on_close(|s: &mut AppState| s.decks_ui.menu = None)
        .item(menu::item("Rename", &icons::PENCIL).on_select_tx(
            move |s: &mut AppState, _tx: &mut Tx| {
                s.decks_ui.menu = None;
                start_rename(s, menu.id);
            },
        ));
    if filtered {
        builder = builder
            .item(menu::item("Edit filter", &icons::FILTER).on_select_tx(
                move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    crate::filtered_deck::open_edit(s, menu.id);
                },
            ))
            .item(
                menu::item("Rebuild cards", &icons::REFRESH_CW)
                    .help("Empty this deck and refill it from its search.")
                    .on_select_tx(
                        move |s: &mut AppState, _tx: &mut Tx| {
                            s.decks_ui.menu = None;
                            crate::filtered_deck::rebuild(s, menu.id);
                        },
                    ),
            )
            .item(
                menu::item("Return cards", &icons::ERASER)
                    .help("Empty this deck and return its cards to their home decks.")
                    .on_select_tx(
                        move |s: &mut AppState, _tx: &mut Tx| {
                            s.decks_ui.menu = None;
                            crate::filtered_deck::empty(s, menu.id);
                        },
                    ),
            );
    } else {
        builder = builder
            .item(menu::item("Options", &icons::SETTINGS).on_select_tx(
                move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    crate::deck_options::open(s, menu.id);
                },
            ))
            .item(menu::item("Exam date", &icons::CALENDAR_DAYS).on_select_tx(
                move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    crate::exam::open(s, menu.id);
                },
            ));
        if planned {
            builder = builder.item(
                menu::item("Study by exam date", &icons::PLAY).on_select_tx(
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
        .item(menu::item("Export .apkg", &icons::ARCHIVE).on_select_tx(
            move |s: &mut AppState, _tx: &mut Tx| {
                s.decks_ui.menu = None;
                open_export(s, menu.id);
            },
        ))
        .item(
            menu::item("Remove", &icons::TRASH)
                .danger(true)
                .on_select_tx(move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    if let Some(deck) =
                        s.decks.iter().find(|deck| deck.id == menu.id)
                    {
                        s.confirmation = Some(Confirmation::RemoveDeck {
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

/// The dialogs the deck menu and the deck header open: create, rename, the
/// CSV and package imports, and the export choices. Drawn on the browse
/// screen too, because its deck rows open the same menu and its Rename and
/// Export rows land here.
pub fn dialogs_overlay(state: &AppState, kit: &kit::Kit, layer: &mut Vec<El>) {
    if state.decks_ui.create_open {
        dialog(
            state,
            kit,
            layer,
            "decks-create",
            "Create deck",
            &state.decks_ui.create_edit,
            state.decks_ui.create_error.as_deref(),
            "Create deck",
            &icons::PLUS,
            |s: &mut AppState| &mut s.decks_ui.create_edit,
            |s: &mut AppState, tx: &mut Tx| submit_create(s, tx),
            |s: &mut AppState| s.decks_ui.create_open = false,
        );
    }
    csv_import::dialog(state, kit, layer);
    export_dialog(state, kit, layer);
    import_dialog(state, kit, layer);
    if let Some(id) = state.decks_ui.rename {
        dialog(
            state,
            kit,
            layer,
            "decks-rename",
            "Rename deck",
            &state.decks_ui.rename_edit,
            None,
            "Save",
            &icons::SAVE,
            |s: &mut AppState| &mut s.decks_ui.rename_edit,
            move |s: &mut AppState, tx: &mut Tx| submit_rename(s, id, tx),
            |s: &mut AppState| s.decks_ui.rename = None,
        );
    }
}

impl State {
    fn header(&self, style: Style, viewport: f32) -> El {
        let colors = style.colors;
        let compact = theme::compact_content(viewport);
        let mobile = theme::is_mobile_width(viewport);
        let title = components::page_title("Decks", colors.text);
        let search = components::SearchBar::new(
            style,
            "decks-search",
            &self.search,
            mobile,
        )
        .on_edit(|s: &mut AppState| &mut s.decks_ui.search)
        .on_change(|s: &mut AppState, _| s.decks_ui.replace())
        .build();
        let import = toolbar_button(
            style,
            &icons::DECK_UPLOAD,
            "Import deck",
            "decks-import",
            import_deck,
        );
        let create = components::button(
            style,
            Tone::Primary,
            &icons::DECK_PLUS,
            "Create deck",
        )
        .key("decks-create-button")
        .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
            open_create(state);
        });
        let filtered = toolbar_button(
            style,
            &icons::DECK_SEARCH,
            "Filtered deck",
            "decks-filtered-button",
            |state: &mut AppState, _tx: &mut Tx| {
                crate::filtered_deck::open_create(state);
            },
        );
        let filtered = filtered.tip(
            "A deck built from a search. Its cards are the ones that match.",
        );
        let actions = row()
            .flex_wrap()
            .items_center()
            .gap_by(Space::RELATED)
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
            .gap_by(Space::BLOCK)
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
            components::shades(Tone::Primary, style),
            row()
                .key("decks-study-all")
                .h(56.0)
                .items_center()
                .justify_center()
                .gap_by(Space::GROUP)
                .pad_x(Space::units(7))
                .rounded(theme::Rounding::Pill)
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
        .rim(colors.mauve)
        .focus_ring(2.0, 2.0, colors.mauve)
        .on_press_tx(|state: &mut AppState, tx: &mut Tx| {
            dispatch(state, UiAction::StartStudy, tx)
        });
        let queues = row()
            .w_full()
            .gap_by(Space::BLOCK)
            .pad_t(Space::units(5))
            .rim_on(theme::Edge::Top, colors.surface1)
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
            .gap_by(Space::SECTION)
            .pad(Space::SECTION)
            .rounded(theme::Rounding::Panel)
            .fill(colors.surface0)
            .rim(colors.surface0)
            .child(
                col().child(due_label).child(
                    row()
                        .w_full()
                        .margin_t(Space::GROUP)
                        .items_center()
                        .justify_between()
                        .gap_by(Space::BLOCK)
                        .child(big)
                        .child(study_all),
                ),
            )
            .child(queues);
        let forecast_panel = self.forecast_panel(state);
        if compact {
            col()
                .w_full()
                .gap_by(Space::SECTION)
                .child(due_panel)
                .child(forecast_panel.w_full())
        } else {
            row()
                .w_full()
                .gap_by(Space::SECTION)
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
        let mut bars =
            row().w_full().h(172.0).items_end().gap_by(Space::RELATED);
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
            let done = if index == 0 {
                self.forecast_done_today
            } else {
                0
            };
            let shown = count.saturating_add(done);
            let (remaining_height, done_height) =
                forecast_segments(*count, done);
            bars = bars.child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .justify_end()
                    .gap_by(Space::GROUP)
                    .tip(if done > 0 {
                        format!(
                            "{}: {} due, {} done.",
                            crate::exam::date_label(absolute),
                            count,
                            done
                        )
                    } else {
                        format!(
                            "{}: {} due.",
                            crate::exam::date_label(absolute),
                            count
                        )
                    })
                    .child(
                        text(shown.to_string())
                            .font(theme::text_style(12.0, 600.0))
                            .color(colors.text),
                    )
                    .child(
                        col()
                            .w_full()
                            .h(remaining_height + done_height)
                            .rounded(theme::Rounding::Chip)
                            .clipped(theme::Rounding::Chip)
                            .child(el().w_full().h(remaining_height).fill(
                                if *count == 0 {
                                    colors.surface0
                                } else {
                                    colors.mauve
                                },
                            ))
                            .child(
                                el().w_full().h(done_height).fill(colors.green),
                            ),
                    )
                    .child(
                        text(weekday)
                            .font(theme::text_style(11.0, 400.0))
                            .color(if index == 0 {
                                colors.mauve
                            } else {
                                colors.subtext
                            })
                            .min_w(0.0)
                            .truncate(),
                    ),
            );
        }
        col()
            .pad(Space::SECTION)
            .rounded(theme::Rounding::Panel)
            .fill(colors.base)
            .rim(colors.surface0)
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
                            .pad_x(Space::RELATED)
                            .pad_y(Space::INLINE)
                            .rounded(theme::Rounding::Control)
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
                    .h(172.0)
                    .margin_t(Space::units(5))
                    .items_center()
                    .justify_center()
                    .child(
                        text("7-day forecast unavailable")
                            .font(theme::text_style(12.0, 400.0))
                            .color(colors.overlay),
                    )
            } else {
                bars.margin_t(Space::units(5))
            })
    }
}

fn queue_stat(
    colors: theme::Palette,
    label: &'static str,
    value: usize,
    color: rune::Color,
) -> El {
    col()
        .grow(1.0)
        .gap_by(Space::INLINE)
        .child(
            row()
                .items_center()
                .gap_by(Space::GROUP)
                .child(
                    el().size(8.0, 8.0)
                        .rounded(theme::Rounding::Pill)
                        .fill(color),
                )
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
    glyph: &'static rune::Icon,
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
        .pad(Space::SECTION)
        .pad_t(Space::NONE)
        .gap_by(Space::BLOCK)
        .child(
            components::LabelledField::new(kit, "Name", edit)
                .input_label("Deck name")
                .placeholder("Deck name")
                .on_edit(access)
                .build(),
        );
    if let Some(error) = error {
        body = body.child(
            text(error)
                .font(theme::text_style(12.0, 400.0))
                .color(state.colors().red),
        );
    }
    let commit_key = format!("{key}-submit");
    let commit = submit;
    body = body.child(
        row().w_full().justify_end().gap_by(Space::RELATED).child(
            components::button(
                state_colors(state),
                Tone::Primary,
                glyph,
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
        .preserve_focus_on_body_press(false)
        .fit()
        .open(true)
        .on_close(on_close)
        .child(components::dialog_body(body))
        .build(kit, layer);
}
