use crate::components::Tip;
use crate::theme::Pad;
use crate::theme::Space;
use crate::{
    app::{Confirmation, State as AppState, UiAction, dispatch, now_secs},
    components::{self, Tone},
    deck_options, filtered_deck, icons, menu, pointer,
    theme::{self, Bordered, Style},
};
use ranki_model::Id;
use rune::{Cx, El, TextEdit, Tx, col, el, row, text};
use rune_kit as kit;

use super::{
    State,
    actions::{
        navigation_keys, on_search_change, open_create, start_rename,
        submit_create, submit_rename,
    },
    refresh, state_colors,
    transfer::{
        dialog, export_dialog, import_deck, import_dialog, open_export,
    },
    tree::{due_total, forecast_segments},
    view::ScreenLayout,
};

fn refresh_layout(s: &mut AppState, _: [f32; 4], tx: &mut Tx) {
    if s.decks_ui.stale {
        refresh(s);
    } else {
        tx.live_only();
    }
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

pub fn view(ui: &State, state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let page = ScreenLayout::new(state);
    let header_version = (
        &ui.search,
        page.compact(),
        page.mobile(),
        page.style.theme,
        state.width.to_bits(),
        state.animations(),
        pointer::primary(),
        pointer::hovers(),
    );
    let header_el =
        rune::memo("decks-header", header_version, || header(ui, &page));
    let summary_fields = (
        ui.totals.new_cards,
        ui.totals.learning_cards,
        ui.totals.review_cards,
        ui.totals.total_cards,
        ui.forecast.as_slice(),
        ui.forecast_done_today,
        ui.today,
        ui.collection_start,
        page.width.to_bits(),
        page.compact(),
        page.style.theme,
        state.width.to_bits(),
    );
    let summary_version = (
        summary_fields,
        state.animations(),
        pointer::primary(),
        pointer::hovers(),
    );
    let summary_el =
        rune::memo("decks-summary", summary_version, || summary(ui, &page));
    components::Page::new(page.style, "decks-scroll", page.compact())
        .on_layout(refresh_layout)
        .child(header_el)
        .child(summary_el)
        .child(super::view::table(ui, &page))
        .build(&page.kit)
        .on_key_preview(navigation_keys)
}

pub fn menu_overlay(state: &AppState, kit: &kit::Kit, layer: &mut Vec<El>) {
    let Some(menu) = state.decks_ui.menu else {
        return;
    };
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
    builder = if state.store.filtered_deck(menu.id).ok().flatten().is_some() {
        filtered_menu(builder, menu.id)
    } else {
        regular_menu(builder, state, menu.id)
    };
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

fn filtered_menu(mut builder: kit::Menu, id: ranki_model::Id) -> kit::Menu {
    builder = builder
        .item(menu::item("Edit filter", &icons::FILTER).on_select_tx(
            move |s: &mut AppState, _tx: &mut Tx| {
                s.decks_ui.menu = None;
                filtered_deck::open_edit(s, id);
            },
        ))
        .item(
            menu::item("Rebuild cards", &icons::REFRESH_CW)
                .help("Empty this deck and refill it from its search.")
                .on_select_tx(move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    filtered_deck::rebuild(s, id);
                }),
        )
        .item(
            menu::item("Return cards", &icons::ERASER)
                .help(
                    "Empty this deck and return its cards to their home decks.",
                )
                .on_select_tx(move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    filtered_deck::empty(s, id);
                }),
        );
    builder
}

fn regular_menu(
    mut builder: kit::Menu,
    state: &AppState,
    id: ranki_model::Id,
) -> kit::Menu {
    builder = builder
        .item(menu::item("Options", &icons::SETTINGS).on_select_tx(
            move |s: &mut AppState, _tx: &mut Tx| {
                s.decks_ui.menu = None;
                deck_options::open(s, id);
            },
        ))
        .item(menu::item("Exam date", &icons::CALENDAR_DAYS).on_select_tx(
            move |s: &mut AppState, _tx: &mut Tx| {
                s.decks_ui.menu = None;
                s.open_exam(id);
            },
        ));
    let today = crate::exam_local_day(now_secs());
    let planned = state.decks_ui.exam.iter().any(|status| {
        status.plan.deck == id && crate::exam_cram_allowed(&status.plan, today)
    });
    if planned {
        builder = builder.item(
            menu::item("Study by exam date", &icons::PLAY).on_select_tx(
                move |s: &mut AppState, _tx: &mut Tx| {
                    s.decks_ui.menu = None;
                    s.start_exam_cram(id);
                },
            ),
        );
    }
    builder
}

pub fn dialogs_overlay(state: &AppState, kit: &kit::Kit, layer: &mut Vec<El>) {
    if state.decks_ui.create_open {
        DeckDialog {
            state,
            kit,
            layer,
            kind: DeckDialogKind::Create,
        }
        .show();
    }
    dialog(state, kit, layer);
    export_dialog(state, kit, layer);
    import_dialog(state, kit, layer);
    if let Some(id) = state.decks_ui.rename {
        DeckDialog {
            state,
            kit,
            layer,
            kind: DeckDialogKind::Rename(id),
        }
        .show();
    }
}

fn header(ui: &State, page: &ScreenLayout<'_>) -> El {
    let style = page.style;
    let kit = &page.kit;
    let colors = style.colors;
    let compact = page.compact();
    let mobile = page.mobile();
    let title = components::page_title("Decks", colors.text);
    let search = components::SearchBar::new(kit, style, &ui.search)
        .key("decks-search")
        .layout(if mobile {
            components::SearchLayout::Mobile
        } else {
            components::SearchLayout::Desktop
        })
        .on_edit(|s: &mut AppState| &mut s.decks_ui.search)
        .on_change(|s: &mut AppState, _| on_search_change(s))
        .build();
    let import = components::ToolbarButton::new(
        style,
        &icons::DECK_UPLOAD,
        "Import deck",
    )
    .build::<AppState>("decks-import", import_deck);
    let create =
        components::Button::new(style, Tone::Primary, &icons::PLUS_THIN)
            .build::<AppState>("Create deck")
            .key("decks-create-button")
            .on_press_tx(|state: &mut AppState, _tx: &mut Tx| {
                open_create(state);
            });
    let filtered = components::ToolbarButton::new(
        style,
        &icons::DECK_SEARCH,
        "Filtered deck",
    )
    .build::<AppState>(
        "decks-filtered-button",
        |state: &mut AppState, _tx: &mut Tx| {
            filtered_deck::open_create(state);
        },
    );
    let filtered_button = filtered
        .tip("A deck built from a search. Its cards are the ones that match.");
    let base_actions = row()
        .flex_wrap()
        .items_center()
        .gap_by(Space::RELATED)
        .min_w(0.0);
    let action_bar = if compact {
        base_actions.w_full().justify_start()
    } else {
        base_actions.justify_end()
    };
    row()
        .w_full()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_by(Space::BLOCK)
        .child(title)
        .child(
            action_bar
                .child(search)
                .child(import)
                .child(filtered_button)
                .child(create),
        )
}

fn summary(ui: &State, page: &ScreenLayout<'_>) -> El {
    let compact = page.compact();
    let width = page.width;
    let due_panel = due_panel(ui, page);
    let forecast_panel = forecast_panel(ui, page);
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

fn due_panel(ui: &State, page: &ScreenLayout<'_>) -> El {
    let style = page.style;
    let compact = page.compact();
    let colors = style.colors;
    let due = due_total(ui.totals);
    let big_size = if compact { 56.0 } else { 72.0 };
    let big = col().child(
        text(due.to_string())
            .font(theme::text_style(big_size, 700.0).lh(big_size))
            .color(colors.mauve),
    );
    let due_caption = text("Due today")
        .font(theme::text_style(15.0, 400.0))
        .color(colors.subtext);
    let due_label = if compact {
        due_caption.wrap().max_w(110.0)
    } else {
        due_caption
    };
    let study_all = study_button(style, compact);
    let queues = row()
        .w_full()
        .gap_by(Space::BLOCK)
        .pad_t(Space::units(5))
        .rim_on(theme::Edge::Top, colors.surface1)
        .child(queue_stat(
            QueueStat {
                label: "New",
                value: ui.totals.new_cards,
                color: colors.blue,
            },
            colors,
        ))
        .child(queue_stat(
            QueueStat {
                label: "Learning",
                value: ui.totals.learning_cards,
                color: colors.red,
            },
            colors,
        ))
        .child(queue_stat(
            QueueStat {
                label: "Review",
                value: ui.totals.review_cards,
                color: colors.green,
            },
            colors,
        ));
    col()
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
        .child(queues)
}

fn forecast_panel(ui: &State, page: &ScreenLayout<'_>) -> El {
    let colors = page.style.colors;
    let total = ui
        .forecast
        .iter()
        .fold(0usize, |sum, count| sum.saturating_add(*count));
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
        .child(if ui.forecast.is_empty() {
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
            forecast_bars(ui, colors).margin_t(Space::units(5))
        })
}

fn forecast_bars(ui: &State, colors: theme::Palette) -> El {
    let mut bars = row().w_full().h(172.0).items_end().gap_by(Space::RELATED);
    let chart = ForecastBars { state: ui, colors };
    for (index, count) in ui.forecast.iter().enumerate() {
        bars = bars.child(chart.bar(index, *count));
    }
    bars
}

struct ForecastBars<'a> {
    state: &'a State,
    colors: theme::Palette,
}

impl ForecastBars<'_> {
    fn bar(&self, index: usize, count: usize) -> El {
        let state = self.state;
        let colors = self.colors;
        let day = state
            .today
            .saturating_add(i64::try_from(index).unwrap_or(i64::MAX));
        let absolute = state
            .collection_start
            .div_euclid(86_400)
            .saturating_add(day);
        let weekday = usize::try_from(absolute.saturating_add(4).rem_euclid(7))
            .ok()
            .and_then(|index| WEEKDAYS.get(index))
            .copied()
            .unwrap_or("Sun");
        let done = if index == 0 {
            state.forecast_done_today
        } else {
            0
        };
        let shown = count.saturating_add(done);
        let (remaining_height, done_height) = forecast_segments(count, done);
        let tip = if done > 0 {
            format!(
                "{}: {} due, {} done.",
                crate::exam_date_label(absolute),
                count,
                done
            )
        } else {
            format!("{}: {} due.", crate::exam_date_label(absolute), count)
        };
        col()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .justify_end()
            .gap_by(Space::GROUP)
            .tip(tip)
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
                        if count == 0 {
                            colors.surface0
                        } else {
                            colors.mauve
                        },
                    ))
                    .child(el().w_full().h(done_height).fill(colors.green)),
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
            )
    }
}

fn study_button(style: Style, compact: bool) -> El {
    let colors = style.colors;
    components::interaction(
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
        dispatch(state, &UiAction::StartStudy, tx);
    })
}

#[derive(Clone, Copy)]
struct QueueStat {
    label: &'static str,
    value: usize,
    color: rune::Color,
}

fn queue_stat(stat: QueueStat, colors: theme::Palette) -> El {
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
                        .fill(stat.color),
                )
                .child(
                    text(stat.label)
                        .font(theme::text_style(14.0, 400.0))
                        .color(colors.subtext),
                ),
        )
        .child(
            text(stat.value.to_string())
                .font(theme::text_style(24.0, 700.0))
                .color(colors.text),
        )
}

#[derive(Clone, Copy)]
enum DeckDialogKind {
    Create,
    Rename(Id),
}

impl DeckDialogKind {
    const fn key(self) -> &'static str {
        match self {
            Self::Create => "decks-create",
            Self::Rename(_) => "decks-rename",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Create => "Create deck",
            Self::Rename(_) => "Rename deck",
        }
    }

    const fn submit_label(self) -> &'static str {
        match self {
            Self::Create => "Create deck",
            Self::Rename(_) => "Save",
        }
    }

    const fn glyph(self) -> &'static rune::Icon {
        match self {
            Self::Create => &icons::PLUS,
            Self::Rename(_) => &icons::SAVE,
        }
    }

    const fn edit(self, state: &AppState) -> &TextEdit {
        match self {
            Self::Create => &state.decks_ui.create_edit,
            Self::Rename(_) => &state.decks_ui.rename_edit,
        }
    }

    const fn access(self) -> EditAccess {
        match self {
            Self::Create => create_edit,
            Self::Rename(_) => rename_edit,
        }
    }

    fn error(self, state: &AppState) -> Option<&str> {
        match self {
            Self::Create => state.decks_ui.create_error.as_deref(),
            Self::Rename(_) => None,
        }
    }

    fn submit(self, state: &mut AppState, tx: &mut Tx) {
        match self {
            Self::Create => submit_create(state, tx),
            Self::Rename(id) => submit_rename(state, id, tx),
        }
    }

    const fn close(self, state: &mut AppState) {
        match self {
            Self::Create => state.decks_ui.create_open = false,
            Self::Rename(_) => state.decks_ui.rename = None,
        }
    }
}

type EditAccess = for<'s> fn(&'s mut AppState) -> &'s mut TextEdit;

const fn create_edit(state: &mut AppState) -> &mut TextEdit {
    &mut state.decks_ui.create_edit
}

const fn rename_edit(state: &mut AppState) -> &mut TextEdit {
    &mut state.decks_ui.rename_edit
}

struct DeckDialog<'a> {
    state: &'a AppState,
    kit: &'a kit::Kit,
    layer: &'a mut Vec<El>,
    kind: DeckDialogKind,
}

impl DeckDialog<'_> {
    fn show(self) {
        let DeckDialog {
            state,
            kit,
            layer,
            kind,
        } = self;
        let mut body = col()
            .w_full()
            .pad(Space::SECTION)
            .pad_t(Space::NONE)
            .gap_by(Space::BLOCK)
            .child(
                components::LabelledField::new(kit, "Name", kind.edit(state))
                    .input_label("Deck name")
                    .placeholder("Deck name")
                    .on_edit(kind.access())
                    .build(),
            );
        if let Some(message) = kind.error(state) {
            body = body.child(
                text(message)
                    .font(theme::text_style(12.0, 400.0))
                    .color(state.colors().red),
            );
        }
        let commit_key = format!("{}-submit", kind.key());
        body = body.child(
            row().w_full().justify_end().gap_by(Space::RELATED).child(
                components::Button::new(
                    state_colors(state),
                    Tone::Primary,
                    kind.glyph(),
                )
                .build::<AppState>(kind.submit_label())
                .key(commit_key)
                .on_press_tx(
                    move |app: &mut AppState, tx: &mut Tx| {
                        kind.submit(app, tx);
                    },
                ),
            ),
        );
        kit::Dialog::new(kind.key(), kind.title())
            .width(420.0)
            .preserve_focus_on_body_press(false)
            .fit()
            .open(true)
            .on_close(move |state| kind.close(state))
            .child(components::dialog_body::<AppState>(body))
            .build(kit, layer);
    }
}
