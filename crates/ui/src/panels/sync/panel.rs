use crate::components::Tip;
use rune::{Color, Cursor, Cx, El, TextEdit, Tx, col, row, text};
use rune_kit as kit;

use crate::{
    app::{self, State as AppState, UiAction},
    components::{self, Tone},
    icons,
    settings::widgets,
    sync::State as SyncState,
    theme::{self, Palette, Style, TEXT_CAPTION, TEXT_LABEL},
};

use super::SyncActivity;
use super::actions::{sign_in, sign_out, start_sync};
use crate::app::now_secs;
use crate::theme::Pad;
use crate::theme::Space;

const DISABLED_ALPHA: f32 = 0.45;

pub fn view(state: &AppState, _cx: &mut Cx<AppState>) -> El {
    let colors = state.colors();
    let style = Style::new(colors, state.theme());
    let kit = widgets::card_kit(state);
    let sync = &state.sync;
    let compact = state.width <= 860.0;

    let header = if sync.signed_in() && !sync.busy() {
        let sign_out_button =
            components::Button::new(style, Tone::Ghost, &icons::LOG_OUT)
                .build::<AppState>("Sign out")
                .key("sync-sign-out")
                .on_press_tx(|s: &mut AppState, _tx: &mut Tx| {
                    sign_out(s);
                });
        components::CardHeader::new(colors, &icons::REFRESH_CW, "AnkiWeb sync")
            .trailing(sign_out_button)
            .build()
    } else {
        components::CardHeader::new(colors, &icons::REFRESH_CW, "AnkiWeb sync")
            .build()
    };

    let mut children = vec![
        header,
        SyncPanel {
            state,
            style,
            kit: &kit,
            compact,
        }
        .body(),
    ];
    if let Some(error) = sync.error.as_deref()
        && !sync.busy()
    {
        children.push(
            col()
                .pad_x(Space::units(7))
                .pad_b(Space::GROUP)
                .child(status_line(error, colors.red)),
        );
    }
    widgets::SettingsView { colors, compact }
        .card(widgets::SettingsCardKind::Sync, children)
}

pub fn relative_time(now: i64, timestamp: i64) -> String {
    let elapsed = now.saturating_sub(timestamp).max(0);
    if elapsed < 60 {
        return String::from("just now");
    }
    if elapsed < 3_600 {
        let seconds = i32::try_from(elapsed).unwrap_or(i32::MAX);
        return format!(
            "{} ago",
            theme::interval_label(seconds.saturating_neg())
        );
    }
    if elapsed < 86_400 {
        return format!("{}h ago", elapsed.div_euclid(3_600));
    }
    let days = i32::try_from(elapsed.div_euclid(86_400)).unwrap_or(i32::MAX);
    format!("{} ago", theme::interval_label(days))
}

struct SyncPanel<'a> {
    state: &'a AppState,
    style: Style,
    kit: &'a kit::Kit,
    compact: bool,
}

impl SyncPanel<'_> {
    fn body(&self) -> El {
        let state = self.state;
        let style = self.style;
        let kit = self.kit;
        let compact = self.compact;
        let colors = style.colors;
        let sync = &state.sync;

        if let Some(activity) = sync.running
            && (!sync.signed_in() || sync.conflict.is_some())
        {
            return col()
                .pad_b(widgets::ROW_PADDING_Y)
                .child(activity_pill(activity, colors));
        }
        if !sync.signed_in() {
            return self.sign_in_body();
        }

        let status = sync_status(sync);
        let last_label = row()
            .items_center()
            .child(text(status).font(TEXT_LABEL).color(colors.text));
        let sync_now = if sync.busy() {
            components::Button::new(style, Tone::Neutral, &icons::REFRESH_CW)
                .build::<AppState>("Sync now")
                .key("sync-now")
                .disabled(true)
                .dim(DISABLED_ALPHA)
                .cursor(Cursor::Default)
        } else {
            components::Button::new(style, Tone::Primary, &icons::REFRESH_CW)
                .build::<AppState>("Sync now")
                .key("sync-now")
                .on_press_tx(start_sync)
        };
        let auto_sync =
            kit::Switch::new(state.options.sync.auto && !sync.auto_disabled())
                .label("Auto sync")
                .hide_label()
                .on_toggle_tx(|s: &mut AppState, tx: &mut Tx| {
                    app::dispatch(s, &UiAction::ToggleAutoSync, tx);
                })
                .build(kit)
                .cursor(Cursor::Pointer)
                .key("sync-auto");

        let view = widgets::SettingsView { colors, compact };
        col()
            .child(view.row_shell(last_label, sync_now))
            .child(view.row(widgets::SettingCopy::AutoSync, auto_sync))
    }

    fn sign_in_body(&self) -> El {
        let style = self.style;
        let colors = style.colors;
        col()
            .gap_by(Space::BLOCK)
            .pad_b(widgets::ROW_PADDING_Y)
            .child(widgets::note(
                "Sign in to keep this collection in step with AnkiWeb.",
                colors,
                0.0,
            ))
            .child(self.input_field(SignInField::Username))
            .child(self.input_field(SignInField::Password))
            .child(
                components::Button::new(style, Tone::Primary, &icons::LOG_IN)
                    .build::<AppState>("Sign in")
                    .key("sync-sign-in")
                    .on_press_tx(|s: &mut AppState, tx: &mut Tx| {
                        sign_in(s, tx);
                    }),
            )
    }

    fn input_field(&self, field: SignInField) -> El {
        let sync = &self.state.sync;
        let kit = self.kit;
        let edit = match field {
            SignInField::Username => &sync.username,
            SignInField::Password => &sync.password,
        };
        let mut input = kit::TextInput::new(edit)
            .label(field.label())
            .placeholder(field.placeholder())
            .width(None)
            .on_edit(move |s: &mut AppState| field.edit(&mut s.sync));
        if field.secure() {
            input = input.secure().autofill(rune::Autofill::CurrentPassword);
        } else {
            input = input
                .input_mode(rune::InputMode::Email)
                .autofill(rune::Autofill::Username);
        }
        components::text_field(
            kit::Field::new()
                .label(field.label())
                .control(input.build(kit))
                .build(kit),
        )
        .tip(field.help())
    }
}

#[derive(Clone, Copy)]
enum SignInField {
    Username,
    Password,
}

impl SignInField {
    const fn label(self) -> &'static str {
        match self {
            Self::Username => "Username",
            Self::Password => "Password",
        }
    }

    const fn help(self) -> &'static str {
        match self {
            Self::Username => "The email address for your AnkiWeb account.",
            Self::Password => {
                "Your AnkiWeb password. It signs you in and is not saved."
            }
        }
    }

    const fn placeholder(self) -> &'static str {
        match self {
            Self::Username => "AnkiWeb username",
            Self::Password => "AnkiWeb password",
        }
    }

    const fn secure(self) -> bool {
        matches!(self, Self::Password)
    }

    const fn edit(self, sync: &mut SyncState) -> &mut TextEdit {
        match self {
            Self::Username => &mut sync.username,
            Self::Password => &mut sync.password,
        }
    }
}
fn sync_status(sync: &SyncState) -> String {
    let syncing = sync
        .running
        .is_some_and(|activity| activity != SyncActivity::DownloadingMedia);
    if syncing {
        return String::from("Syncing...");
    }
    sync.last_success.map_or_else(
        || String::from("Not synced yet"),
        |stamp| format!("Last synced {}", relative_time(now_secs(), stamp)),
    )
}

fn status_line(message: impl Into<String>, color: Color) -> El {
    text(message).font(TEXT_CAPTION).color(color).wrap()
}

fn activity_pill(activity: SyncActivity, colors: Palette) -> El {
    row()
        .key("sync-panel-activity")
        .items_center()
        .gap_by(Space::GROUP)
        .child(components::status_dot(colors.mauve, 0.0))
        .child(
            text(format!("{}...", activity.label()))
                .font(TEXT_CAPTION)
                .color(colors.text),
        )
}
