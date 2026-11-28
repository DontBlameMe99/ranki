//! Settings screen: appearance, motion, and `AnkiWeb` sync.

use rune::tok::TextStyle;
use rune::{Cx, El, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    ThemeChoice,
    app::{self, State as AppState, UiAction},
    components, icons, sync,
    theme::{
        self, PAGE_X, PAGE_Y, Palette, SPACE_GROUP, SPACE_RELATED,
        SPACE_SECTION,
    },
};

#[derive(Default)]
pub struct State {}

impl State {
    #[expect(
        clippy::unused_self,
        clippy::too_many_lines,
        reason = "the screen contract keeps view on State and builds the page in one sequence"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let mut kit = state.kit();
        kit.metrics.segmented = Some(kit::SegmentedMetrics {
            height: 44.0,
            padding_x: 12.0,
            radius: 12.0,
            inset: 4.0,
            gap: 4.0,
        });
        let mobile = theme::is_mobile_width(state.width);
        let theme_index = match state.options.theme {
            ThemeChoice::Light => 0,
            ThemeChoice::Dark => 1,
            ThemeChoice::System => 2,
        };
        let theme_control = kit::SegmentedControl::new(
            &["Light", "Dark", "System"],
            Some(theme_index),
        )
        .label("Theme")
        .width(None)
        .on_pick(|s: &mut AppState, index, tx| {
            let choice = match index {
                0 => ThemeChoice::Light,
                1 => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            };
            app::dispatch(s, UiAction::SetTheme(choice), tx);
        })
        .build(&kit);
        let motion_index = match state.options.reduce_motion {
            Some(true) => 0,
            Some(false) => 1,
            None => 2,
        };
        let motion_control = kit::SegmentedControl::new(
            &["Reduce", "Full", "System"],
            Some(motion_index),
        )
        .label("Reduce motion")
        .width(None)
        .on_pick(|s: &mut AppState, index, tx| {
            let choice = match index {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            };
            app::dispatch(s, UiAction::SetReduceMotion(choice), tx);
        })
        .build(&kit);
        let appearance = components::panel(colors)
            .child(
                row()
                    .items_center()
                    .gap(SPACE_RELATED)
                    .child(components::icon(
                        &icons::SETTINGS,
                        18.0,
                        colors.mauve,
                    ))
                    .child(
                        text("Appearance")
                            .font(TextStyle::new(18.0, 700.0))
                            .color(colors.text),
                    ),
            )
            .child(setting_row(mobile, "Theme", theme_control, colors))
            .child(setting_row(
                mobile,
                "Reduce motion",
                motion_control,
                colors,
            ));

        kit::ScrollBar::scroll_bar(
            col()
                .key("settings-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(colors.base)
                .gap(SPACE_SECTION)
                .px(PAGE_X)
                .py(PAGE_Y)
                .scroll(rune::ScrollSpec::default())
                .child(
                    text("Settings")
                        .font(TextStyle::new(32.0, 700.0))
                        .color(colors.text),
                )
                .child(appearance)
                .child(sync::view(state, cx)),
            &kit,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is defined by its mobile flag, label, control, and palette"
)]
fn setting_row(
    mobile: bool,
    label: &'static str,
    control: El,
    colors: Palette,
) -> El {
    let name = text(label)
        .font(TextStyle::new(13.0, 600.0))
        .color(if mobile { colors.subtext } else { colors.text });
    if mobile {
        col().gap(SPACE_GROUP).child(name).child(control)
    } else {
        row()
            .items_center()
            .justify_between()
            .gap(SPACE_SECTION)
            .child(name)
            .child(control.w(280.0))
    }
}

pub const fn handle(_state: &mut AppState, _action: UiAction, _tx: &mut Tx) {}
