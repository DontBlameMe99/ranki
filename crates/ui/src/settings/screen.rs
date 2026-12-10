//! Settings page: the scroll column that stacks every settings card.

use rune::{Cx, El, col};
use rune_kit as kit;

use crate::{app::State as AppState, components, sync, theme::page_padding};

use super::State;
use super::about::about_card;
use super::backup::backup_card;
use super::sections::{appearance_card, easy_days_card, study_card};
use crate::theme::Pad;
use crate::theme::Space;

impl State {
    #[expect(
        clippy::unused_self,
        reason = "the screen contract keeps view on State and reads only state"
    )]
    pub fn view(&self, state: &AppState, cx: &mut Cx<AppState>) -> El {
        let colors = state.colors();
        let kit = state.kit();
        let compact = state.width <= 860.0;
        let (page_x, page_top, page_bottom) = page_padding(compact);

        let appearance = appearance_card(state, colors, compact);

        let study = study_card(state, colors, compact);
        let easy_days = easy_days_card(state, colors, compact);
        let backup = backup_card(state, colors, compact);

        kit::ScrollBar::scroll_bar_styled(
            col()
                .key("settings-scroll")
                .w_full()
                .h_full()
                .min_h(0.0)
                .fill(colors.mantle)
                .scroll(rune::ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        .pad_x(page_x)
                        .pad_t(page_top)
                        .pad_b(page_bottom)
                        .gap_by(Space::SECTION)
                        .child(
                            components::page_title("Settings", colors.text)
                                .role("heading")
                                .level(1)
                                .margin_b(Space::INLINE),
                        )
                        .child(appearance)
                        .child(study)
                        .child(easy_days)
                        .child(backup)
                        .child(sync::view(state, cx))
                        .child(about_card(colors, compact)),
                ),
            kit::ScrollBarStyle::from_kit(&kit),
        )
    }
}
