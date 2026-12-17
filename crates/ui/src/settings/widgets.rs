use crate::theme::Pad;
use crate::theme::Space;
use rune::{El, col, row};
use rune_kit as kit;

use crate::{
    app::State as AppState,
    components,
    theme::{
        Bordered, Edge, Palette, Rounding, TEXT_CAPTION, TEXT_LABEL,
        TEXT_OVERLINE, control_border, muted_ink,
    },
};

pub const STEPPER_WIDTH: f32 = 170.0;

pub const ROW_PADDING_Y: Space = Space::BLOCK;

#[must_use]
pub fn card_kit(state: &AppState) -> kit::Kit {
    let colors = state.colors();
    let mut kit = state.kit();
    kit.c.border_base = control_border(colors);
    kit.c.border_strong = control_border(colors);
    kit.c.text_muted = muted_ink(colors);
    kit.c.text_faint = muted_ink(colors);
    let switch = kit::SwitchLook {
        track_border: 1.0,
        ..components::look::switch_look(&kit)
    };
    kit.metrics.switch_look = Some(switch);
    kit
}

#[derive(Clone, Copy)]
pub struct SettingsView {
    pub colors: Palette,
    pub compact: bool,
}

#[derive(Clone, Copy)]
pub enum SettingsCardKind {
    Appearance,
    Study,
    EasyDays,
    Backup,
    About,
    Sync,
}

impl SettingsCardKind {
    const fn key(self) -> &'static str {
        match self {
            Self::Appearance => "settings-appearance",
            Self::Study => "settings-study",
            Self::EasyDays => "settings-easy-days",
            Self::Backup => "settings-backup",
            Self::About => "settings-about",
            Self::Sync => "settings-sync",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Study => "Study",
            Self::EasyDays => "Easy days",
            Self::Backup => "Export data",
            Self::About => "About",
            Self::Sync => "AnkiWeb sync",
        }
    }
}

#[derive(Clone, Copy)]
pub enum SettingCopy {
    Theme,
    Amoled,
    Animations,
    MathSyntax,
    MarkLeeches,
    LeechThreshold,
    LeechAction,
    NextDayStartsAt,
    BackUpOnLaunch,
    IncludeMedia,
    KeepBackups,
    BackUpNow,
    ExportCollection,
    Version,
    Commit,
    ReportIssue,
    Source,
    AutoSync,
}

impl SettingCopy {
    const fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::Amoled => "AMOLED",
            Self::Animations => "Animations",
            Self::MathSyntax => "Math syntax",
            Self::MarkLeeches => "Mark leeches",
            Self::LeechThreshold => "Leech threshold",
            Self::LeechAction => "Leech action",
            Self::NextDayStartsAt => "Next day starts at",
            Self::BackUpOnLaunch => "Back up on launch",
            Self::IncludeMedia => "Include media",
            Self::KeepBackups => "Keep backups",
            Self::BackUpNow => "Back up now",
            Self::ExportCollection => "Export collection",
            Self::Version => "Version",
            Self::Commit => "Commit",
            Self::ReportIssue => "Report an issue",
            Self::Source => "Source",
            Self::AutoSync => "Auto sync",
        }
    }

    const fn description(self) -> Option<&'static str> {
        match self {
            Self::Theme => Some("Change the appearance of the app."),
            Self::Amoled => Some(
                "Use a pure black background in the dark theme, for OLED screens.",
            ),
            Self::Animations => Some("How the app animates."),
            Self::MathSyntax => Some("How math is written in note fields."),
            Self::MarkLeeches => Some("Flag cards you keep forgetting."),
            Self::LeechThreshold => Some(
                "Again presses on a review card before it counts as a leech.",
            ),
            Self::LeechAction => {
                Some("What happens when a card becomes a leech.")
            }
            Self::NextDayStartsAt => Some(
                "Hours past midnight. Reviews done before this hour count toward the previous day.",
            ),
            Self::BackUpOnLaunch => {
                Some("Automatically exports your collection.")
            }
            Self::IncludeMedia => Some(
                "Include media in automatic backups. May result in lots of storage used.",
            ),
            Self::KeepBackups => Some(
                "Older copies rotate out once this many are kept beside the newest one.",
            ),
            Self::BackUpNow => Some("Writes a copy of the collection."),
            Self::ExportCollection => Some(
                "Save every deck, note, and media file as one .colpkg backup.",
            ),
            Self::Version | Self::Commit | Self::ReportIssue | Self::Source => {
                None
            }
            Self::AutoSync => {
                Some("Keep this collection up to date automatically.")
            }
        }
    }
}

impl SettingsView {
    #[must_use]
    pub fn card(&self, kind: SettingsCardKind, children: Vec<El>) -> El {
        col()
            .key(kind.key())
            .role("region")
            .label(kind.label())
            .pad_x(Space::units(7))
            .pad_t(Space::GROUP)
            .pad_b(Space::GROUP)
            .gap_by(Space::NONE)
            .rounded(Rounding::Panel)
            .fill(self.colors.base)
            .rim(self.colors.surface0)
            .border_layout()
            .children(children)
    }

    #[must_use]
    pub fn row(&self, copy: SettingCopy, control: El) -> El {
        let colors = self.colors;
        let name = col()
            .shrink()
            .gap_by(Space::INLINE)
            .child(rune::text(copy.label()).font(TEXT_LABEL).color(colors.text))
            .children(copy.description().map(|description| {
                rune::text(description)
                    .font(TEXT_CAPTION)
                    .color(muted_ink(colors))
                    .wrap()
                    .max_w(440.0)
            }));
        self.row_shell(name, control)
    }

    pub fn row_shell(&self, label: El, control: El) -> El {
        let shell = row()
            .items_center()
            .justify_between()
            .gap_by(Space::SECTION)
            .pad_y(ROW_PADDING_Y)
            .min_h(76.0)
            .rim_on(Edge::Top, self.colors.surface0)
            .border_layout();
        let wrapped = if self.compact {
            shell.flex_wrap()
        } else {
            shell
        };
        wrapped.child(label).child(control)
    }
}

#[must_use]
pub fn subsection(colors: Palette, label: &'static str) -> El {
    col()
        .rim_on(Edge::Top, colors.surface0)
        .border_layout()
        .pad_t(Space::units(5))
        .pad_b(Space::INLINE)
        .child(
            rune::text(label)
                .font(TEXT_OVERLINE.lh(16.0))
                .color(colors.mauve)
                .text_case(rune::TextCase::Uppercase)
                .margin_b(Space::INLINE),
        )
}

#[must_use]
pub fn note(text: &'static str, colors: Palette, top: f32) -> El {
    rune::text(text)
        .font(TEXT_CAPTION)
        .color(muted_ink(colors))
        .wrap()
        .margin_t(Space::nearest(top))
        .margin_b(Space::RELATED)
}
