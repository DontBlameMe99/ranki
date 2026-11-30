//! Root state, screen routing, keyboard handling, and the app shell.

use std::{
    cell::Cell,
    collections::HashSet,
    sync::{Arc, Mutex},
};

use ranki_core::FsrsScheduler;
use ranki_model::{Deck, DeckStats, Id, NoteModel, Rating, Store, UiView};
use ranki_sync::SyncOutcome;
use rune::{Cx, El, Key, KeyEvent, Mods, Tx, col, row};
use rune_kit as kit;

use crate::{
    Options, SettingsSaver, add_card, browse, card_view, components,
    deck_options, decks, nav, persist, review, settings, statistics, sync,
    theme,
};

/// Which full-view screen is visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Decks,
    Browse,
    Review,
    AddCard,
    Settings,
    Statistics,
}

impl From<UiView> for View {
    fn from(saved: UiView) -> Self {
        match saved {
            UiView::Decks => Self::Decks,
            UiView::Browse => Self::Browse,
            UiView::Review => Self::Review,
            UiView::AddCard => Self::AddCard,
            UiView::Settings => Self::Settings,
            UiView::Statistics => Self::Statistics,
        }
    }
}

impl From<View> for UiView {
    fn from(view: View) -> Self {
        match view {
            View::Decks => Self::Decks,
            View::Browse => Self::Browse,
            View::Review => Self::Review,
            View::AddCard => Self::AddCard,
            View::Settings => Self::Settings,
            View::Statistics => Self::Statistics,
        }
    }
}

/// One user action, routed through [`dispatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    Reveal,
    Space,
    Grade(Rating),
    Retry,
    RetryStatistics,
    Reload,
    Undo,
    StudyAgain,
    EndSession,
    OpenDecks,
    OpenStatistics,
    OpenBrowse,
    OpenAdd,
    OpenSettings,
    SetTheme(crate::ThemeChoice),
    SetReduceMotion(Option<bool>),
    SetMathSyntax(ranki_model::MathSyntax),
    CreateDeck,
    SaveNote,
    CancelAdd,
    ToggleHelp,
    Confirm,
    CancelDialog,
    NextDeck,
    FocusDeckSearch,
    ClearBrowseSearch,
    BrowseUp,
    BrowseDown,
    SyncNow,
    ToggleAutoSync,
}

/// Pending destructive action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    RemoveDeck { id: Id, name: String },
    RemoveCard { id: Id, front: String },
    Reload,
}

/// Tone of a toast. The icon carries the tone and the message carries the
/// reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    /// Monotonic id so the toast's fade replays for each new message and a
    /// dismissal targets exactly one card.
    pub seq: u64,
    /// Frame clock value at which this message retires.
    pub expires: f64,
}

/// How long a toast stays on screen, in seconds.
pub const TOAST_LIFETIME: f64 = 5.0;
/// How many messages the stack keeps. Older ones leave first.
pub const MAX_TOASTS: usize = 4;
/// Shown when an outside process changed the collection since the last check.
pub const EXTERNAL_CHANGE_MESSAGE: &str = "Collection changed outside Ranki. Reload before grading, undoing, or saving notes.";

/// Values the window needs before the Rune state exists.
pub struct Launch {
    pub store: Box<dyn Store>,
    pub options: Options,
    pub save_settings: SettingsSaver,
    pub sync_at_startup: bool,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
}

/// Root state. One store handle, one cached collection view, and one state
/// owner per screen.
#[expect(
    clippy::struct_excessive_bools,
    reason = "these independent flags mirror window and screen state"
)]
pub struct State {
    pub store: Box<dyn Store>,
    pub options: Options,
    pub save_settings: SettingsSaver,
    pub scheduler: FsrsScheduler,
    pub sync_at_startup: bool,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    /// Set once the first frame has run, so startup work begins after it.
    pub started: bool,
    /// Whether the desktop is in dark mode, refreshed by every frame.
    pub system_dark: Cell<bool>,
    /// The window's width in points, reported by the root's layout callback.
    pub width: f32,
    /// The window's height in points, reported by the root's layout callback.
    pub height: f32,
    /// Seconds since the process started, advanced by [`poll`].
    pub clock: f64,
    pub view: View,
    pub previous_view: View,
    pub decks: Vec<Deck>,
    pub models: Vec<NoteModel>,
    pub collection_modified: i64,
    /// Frame clock deadline for the next outside-change stamp check.
    pub collection_checked_at: f64,
    /// Set when the collection stamp changed outside Ranki until a reload.
    pub stale_external: bool,
    pub toasts: Vec<Toast>,
    pub toast_seq: u64,
    /// Whether the bottom-right stack is expanded by a hover.
    pub toast_stack_expanded: bool,
    pub help_open: bool,
    pub confirmation: Option<Confirmation>,
    pub import_running: bool,
    pub deck_options: deck_options::State,
    pub decks_ui: decks::State,
    pub browse: browse::State,
    pub review: review::State,
    pub add: add_card::State,
    pub statistics: statistics::State,
    pub settings: settings::State,
    pub sync: sync::State,
    pub nav: nav::State,
    /// Decoded images for cards, previews, and media.
    pub images: Option<rune::ImageCache>,
    /// Parsed and rasterized card bodies, keyed by note and side.
    pub cards: card_view::Cache,
    pub expanded: HashSet<String>,
    pub selected: Option<Id>,
    /// Work a headless scene needs on the first frame, which has a `Tx`.
    pub pending_scene: Option<PendingScene>,
    /// Last settings written by the saver, so automatic saves dedupe.
    pub last_saved: ranki_model::Settings,
}

/// Scene work that needs the frame's `Tx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingScene {
    Review { reveal: bool },
    Statistics,
}

impl State {
    /// The state `AppSpec` names. [`crate::run`] replaces it with
    /// [`State::launch`] before the window opens, so this never runs.
    pub fn init() -> Self {
        unreachable!("ranki-ui builds its state with App::init")
    }

    /// Builds the window state from the binary's arguments.
    pub fn launch(launch: Launch) -> Self {
        let Launch {
            store,
            options,
            save_settings,
            sync_at_startup,
            startup_sync_result,
        } = launch;
        let scheduler = ranki_core::from_settings(&options);
        let saved = options.ui_state.clone();
        let last_saved = options.clone();
        let mut state = Self {
            store,
            options,
            save_settings,
            scheduler,
            sync_at_startup,
            startup_sync_result,
            started: false,
            system_dark: Cell::new(true),
            width: 1280.0,
            height: 800.0,
            clock: 0.0,
            // The app always opens on Decks, whatever screen was last open.
            view: View::Decks,
            previous_view: View::Decks,
            decks: Vec::new(),
            models: Vec::new(),
            collection_modified: 0,
            collection_checked_at: 1.0,
            stale_external: false,
            toasts: Vec::new(),
            toast_seq: 0,
            toast_stack_expanded: false,
            help_open: false,
            confirmation: None,
            import_running: false,
            deck_options: deck_options::State::default(),
            decks_ui: decks::State::default(),
            browse: browse::State::default(),
            review: review::State::default(),
            add: add_card::State::new(),
            statistics: statistics::State::default(),
            settings: settings::State::default(),
            sync: sync::State::new(),
            nav: nav::State::default(),
            images: None,
            cards: card_view::Cache::new(),
            expanded: saved.expanded_decks.iter().cloned().collect(),
            selected: saved.selected_deck,
            pending_scene: None,
            last_saved,
        };
        state.reload_collection();
        persist::restore(&mut state, &saved);
        state.options.ui_state = persist::capture(&state);
        state.last_saved = state.options.clone();
        state
    }

    /// The resolved appearance.
    #[must_use]
    pub const fn theme(&self) -> theme::Theme {
        theme::resolve_theme(self.system_dark.get(), self.options.theme)
    }

    /// The Catppuccin roles for the resolved appearance.
    #[must_use]
    pub fn colors(&self) -> theme::Palette {
        theme::palette(self.theme())
    }

    /// The rune-kit theme built from the Catppuccin roles.
    #[must_use]
    pub fn kit(&self) -> kit::Kit {
        components::kit(self.colors(), self.theme())
    }

    /// Switches screens, persisting the choice.
    pub fn goto(&mut self, view: View, tx: &mut Tx) {
        if self.view == View::AddCard && view != View::AddCard {
            add_card::end_session(self);
        }
        tx.instant();
        if view != View::Review && self.view == View::Review {
            review::end_store_session(self);
        }
        if view == View::Review {
            review::tick(self, self.clock);
        }
        self.previous_view = self.view;
        self.view = view;
        self.options.ui_state.view = view.into();
        self.options.ui_state.previous_view = self.previous_view.into();
        self.persist_ui();
        match view {
            View::Decks if decks::needs_refresh(self) => decks::refresh(self),
            View::Decks | View::Review => {}
            View::Browse => {
                browse::refresh(self);
                tx.focus("browse-search-input", true);
            }
            View::Statistics => statistics::refresh(self, tx),
            View::AddCard => {
                add_card::refresh(self);
                tx.focus("add-field-0", true);
            }
            View::Settings => settings::refresh(self),
        }
    }

    /// Writes settings and UI state that changed since the last save.
    pub fn persist_if_changed(&mut self) {
        self.options.ui_state = persist::capture(self);
        if self.options == self.last_saved {
            return;
        }
        if let Err(error) = self.save_now() {
            eprintln!("ranki: cannot save settings: {error}");
        }
    }

    /// Writes the current snapshot and remembers it as the saved baseline.
    pub fn save_now(&mut self) -> Result<(), String> {
        self.options.ui_state = persist::capture(self);
        (self.save_settings)(&self.options)?;
        self.last_saved = self.options.clone();
        Ok(())
    }

    /// Writes the window's remembered choices immediately.
    pub fn persist_ui(&mut self) {
        self.persist_if_changed();
    }

    /// Caches the collection's decks and note models, and drops screen caches
    /// that depend on them.
    pub fn reload_collection(&mut self) {
        match self.store.decks() {
            Ok(decks) => self.decks = decks,
            Err(error) => self.toast(ToastKind::Error, error.to_string()),
        }
        match self.store.models() {
            Ok(models) => self.models = models,
            Err(error) => self.toast(ToastKind::Error, error.to_string()),
        }
        note_collection_change(self);
        self.stale_external = false;
        self.decks_ui.mark_stale();
        self.statistics.mark_stale();
        self.browse.mark_stale();
        self.settings.loaded = false;
    }

    /// Shows a toast for a completed action.
    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let _ = self.set_toast(kind, text);
    }

    /// Shows a toast and returns its identity, so a caller can retire exactly
    /// that message later.
    pub fn set_toast(
        &mut self,
        kind: ToastKind,
        text: impl Into<String>,
    ) -> u64 {
        self.toast_seq = self.toast_seq.saturating_add(1);
        let seq = self.toast_seq;
        self.toasts.push(Toast {
            kind,
            text: text.into(),
            seq,
            expires: self.clock + TOAST_LIFETIME,
        });
        let excess = self.toasts.len().saturating_sub(MAX_TOASTS);
        self.toasts.drain(..excess);
        seq
    }

    /// Removes one message by identity, or every message with `None`.
    pub fn clear_toast_if(&mut self, seq: Option<u64>) {
        match seq {
            Some(target) => self.toasts.retain(|toast| toast.seq != target),
            None => self.toasts.clear(),
        }
        if self.toasts.is_empty() {
            self.toast_stack_expanded = false;
        }
    }
}

/// Refreshes the cached stamp after a local write and delays the next check.
pub fn note_collection_change(state: &mut State) {
    let stamp = state
        .store
        .collection_modified()
        .unwrap_or(state.collection_modified);
    state.collection_modified = stamp;
    state.collection_checked_at = state.clock + 1.0;
}

/// Starts a collection reload, asking first when a session is in progress.
pub fn request_reload(state: &mut State, tx: &mut Tx) {
    if state.import_running {
        state.toast(
            ToastKind::Error,
            "Import in progress. Wait for it to finish before reloading.",
        );
        return;
    }
    if state.confirmation.is_some() {
        return;
    }
    if state.review.current.is_some() || state.review.answered > 0 {
        state.confirmation = Some(Confirmation::Reload);
    } else {
        confirmed_reload(state, tx);
    }
}

/// Clears the session and all open screens before loading the collection.
fn confirmed_reload(state: &mut State, tx: &mut Tx) {
    state.confirmation = None;
    if state.import_running {
        state.toast(
            ToastKind::Error,
            "Import in progress. Wait for it to finish before reloading.",
        );
        return;
    }
    review::end_store_session(state);
    add_card::handle(state, UiAction::CancelAdd, tx);
    state.deck_options = deck_options::State::default();
    state.review = review::State::default();
    state.view = View::Decks;
    state.previous_view = View::Decks;
    state.options.ui_state.view = View::Decks.into();
    state.options.ui_state.previous_view = View::Decks.into();
    state.reload_collection();
    state.persist_ui();
    tx.instant();
}

/// Sets up the state that needs the app's waker.
pub fn setup(state: &mut State, waker: rune::Waker) {
    state.images = Some(rune::ImageCache::new(waker));
}

/// The app's view: the shell around the visible screen.
pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    state.system_dark.set(cx.system_dark());
    let reduce_motion = state
        .options
        .reduce_motion
        .unwrap_or_else(|| cx.system_reduced_motion());
    cx.reduced_motion(reduce_motion);
    let colors = state.colors();
    cx.help_look(components::tooltip_look(colors, state.theme()));
    let screen = match state.view {
        View::Decks => state.decks_ui.view(state, cx),
        View::Browse => state.browse.view(state, cx),
        View::Review => state.review.view(state, cx),
        View::AddCard => state.add.view(state),
        View::Settings => state.settings.view(state, cx),
        View::Statistics => state.statistics.view(state, cx),
    };
    let screen_shell =
        if theme::is_mobile_width(state.width) && state.view != View::Review {
            wheel_scrolls_page(
                col().grow(1.0).min_h(0.0).min_w(0.0).child(screen),
                state.view,
            )
        } else {
            wheel_scrolls_page(el_grow(screen), state.view)
        };
    // Study draws full width: no rail and no tab bar.
    let body = if state.view == View::Review {
        col()
            .w_full()
            .h_full()
            .fill(colors.base)
            .child(screen_shell)
    } else if theme::is_mobile_width(state.width) {
        col()
            .w_full()
            .h_full()
            .fill(colors.base)
            .child(screen_shell)
            .child(state.nav.bottom_bar(state, cx))
    } else {
        row()
            .w_full()
            .h_full()
            .fill(colors.base)
            .child(state.nav.rail(state, cx))
            .child(screen_shell)
    };
    let layer = overlays(state, cx);
    kit::root(
        body.key("root").on_layout_tx(
            |s: &mut State, [_x, _y, width, height], _tx| {
                s.width = width;
                s.height = height;
            },
        ),
        layer,
    )
}

fn wheel_scrolls_page(shell: El, view: View) -> El {
    // The no-op handler makes the full-width shell a wheel hit; returning false
    // leaves the wheel to the viewport named below.
    let scroller = match view {
        View::Decks => "decks-scroll",
        View::Browse => "browse-table",
        View::Review => "review-stage-scroll",
        View::AddCard => "add-scroll",
        View::Settings => "settings-scroll",
        View::Statistics => "statistics-scroll",
    };
    shell.on_wheel_any(|_, _| false).wheel_scrolls(scroller)
}

fn el_grow(child: El) -> El {
    col().grow(1.0).min_w(0.0).h_full().child(child)
}

/// Dialogs, the help sheet, and the toast, drawn above the shell.
fn overlays(state: &State, cx: &mut Cx<State>) -> Vec<El> {
    let mut layer = Vec::new();
    let kit = state.kit();
    state.decks_ui.overlays(state, cx, &mut layer, &kit);
    state.browse.overlays(state, cx, &mut layer, &kit);
    state.add.overlays(state, cx, &mut layer, &kit);
    state.sync.overlays(state, cx, &mut layer);
    nav::overlays(state, cx, &mut layer);
    if let Some(dialog) = deck_options::dialog(state, cx) {
        layer.push(dialog);
    }
    if !state.toasts.is_empty() {
        layer.push(nav::toasts(state, cx));
    }
    layer
}

/// Routes one action to the screen that owns it.
pub fn dispatch(state: &mut State, action: UiAction, tx: &mut Tx) {
    if state.stale_external
        && matches!(
            &action,
            UiAction::Grade(_)
                | UiAction::Undo
                | UiAction::SaveNote
                | UiAction::Space
                | UiAction::Reveal
        )
    {
        state.toast(ToastKind::Error, EXTERNAL_CHANGE_MESSAGE);
        return;
    }
    match action {
        UiAction::Reveal
        | UiAction::Space
        | UiAction::Grade(_)
        | UiAction::Retry
        | UiAction::Undo
        | UiAction::StudyAgain
        | UiAction::EndSession
        | UiAction::NextDeck => review::handle(state, action, tx),
        UiAction::CreateDeck | UiAction::FocusDeckSearch => {
            decks::handle(state, action, tx);
        }
        UiAction::ClearBrowseSearch
        | UiAction::BrowseUp
        | UiAction::BrowseDown => {
            browse::handle(state, action, tx);
        }
        UiAction::SaveNote | UiAction::CancelAdd => {
            add_card::handle(state, action, tx);
        }
        UiAction::RetryStatistics => statistics::handle(state, action, tx),
        UiAction::SyncNow | UiAction::ToggleAutoSync => {
            sync::handle(state, action, tx);
        }
        UiAction::OpenDecks => state.goto(View::Decks, tx),
        UiAction::OpenBrowse => state.goto(View::Browse, tx),
        UiAction::OpenAdd => state.goto(View::AddCard, tx),
        UiAction::OpenSettings => state.goto(View::Settings, tx),
        UiAction::OpenStatistics => {
            state.statistics.heatmap_aligned_width = 0.0;
            state.goto(View::Statistics, tx);
        }
        UiAction::SetTheme(choice) => {
            state.options.theme = choice;
            if let Err(error) = state.save_now() {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::SetReduceMotion(motion) => {
            state.options.reduce_motion = motion;
            if let Err(error) = state.save_now() {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::SetMathSyntax(syntax) => {
            state.options.math_syntax = syntax;
            if let Err(error) = (state.save_settings)(&state.options) {
                state.toast(ToastKind::Error, error);
            }
        }
        UiAction::ToggleHelp => state.help_open = !state.help_open,
        UiAction::Confirm => {
            if state.confirmation == Some(Confirmation::Reload) {
                confirmed_reload(state, tx);
            } else {
                nav::confirm(state, tx);
            }
        }
        UiAction::CancelDialog => {
            state.confirmation = None;
            state.help_open = false;
        }
        UiAction::Reload => request_reload(state, tx),
    }
}

/// Keys the app handles once no focused control takes them.
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if let Some(handled) = modal_key(state, event, tx) {
        return handled;
    }
    let Some(action) = action_for_key(state, event) else {
        return false;
    };
    dispatch_key(state, action, tx)
}

/// Consumes the key when a dialog or a blocked screen owns it.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "keys without a shortcut are deliberately ignored"
)]
fn modal_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if state.confirmation.is_some() {
        match event.key {
            Key::Escape => dispatch(state, UiAction::CancelDialog, tx),
            Key::Enter => dispatch(state, UiAction::Confirm, tx),
            _ => {}
        }
        return Some(true);
    }
    if state.help_open {
        let closes = match &event.key {
            Key::Escape | Key::Enter => true,
            Key::Text(text) => text == "?",
            _ => false,
        };
        if closes {
            state.help_open = false;
        }
        return Some(true);
    }
    if state.deck_options.deck.is_some() {
        return Some(false);
    }
    None
}

/// Maps a key to the action it triggers, if any.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "keys without a shortcut are deliberately ignored"
)]
fn action_for_key(state: &State, event: &KeyEvent) -> Option<UiAction> {
    if state.view == View::AddCard && matches!(event.key, Key::Escape) {
        return Some(UiAction::CancelAdd);
    }
    if state.view == View::AddCard
        && matches!(event.key, Key::Enter)
        && (event.mods.cmd || event.mods.ctrl)
    {
        return Some(UiAction::SaveNote);
    }
    if state.view == View::Review
        && let Some(rating) = grade_for_key(state, event)
    {
        return Some(UiAction::Grade(rating));
    }
    Some(match &event.key {
        Key::Escape => {
            if state.confirmation.is_some() || state.help_open {
                UiAction::CancelDialog
            } else if state.view == View::Review {
                UiAction::EndSession
            } else {
                return None;
            }
        }
        Key::Enter if state.confirmation.is_some() => UiAction::Confirm,
        Key::Enter if state.view == View::Review => UiAction::Reveal,
        Key::Text(text) => {
            let ch = single_char(text)?;
            match (ch, event.mods) {
                ('z', mods) if mods.cmd => UiAction::Undo,
                (' ', _) => UiAction::Space,
                ('r', _) if state.view == View::Review => UiAction::Retry,
                ('s', _) if state.view == View::Review => UiAction::StudyAgain,
                ('n', _) if state.view == View::Review => UiAction::NextDeck,
                ('d', _) if state.view != View::AddCard => UiAction::OpenDecks,
                ('b', _) if state.view != View::AddCard => UiAction::OpenBrowse,
                ('a', _) if state.view != View::AddCard => UiAction::OpenAdd,
                (',', _) => UiAction::OpenSettings,
                ('t', _) if state.view != View::Review => {
                    UiAction::OpenStatistics
                }
                ('?', _) => UiAction::ToggleHelp,
                ('/', _) if state.view == View::Decks => {
                    UiAction::FocusDeckSearch
                }
                ('c', _) if state.view == View::Decks => UiAction::CreateDeck,
                (_, mods) if mods.ctrl && ch == 'z' => UiAction::Undo,
                _ => return None,
            }
        }
        Key::Command('z') => UiAction::Undo,
        Key::Up if state.view == View::Browse => UiAction::BrowseUp,
        Key::Down if state.view == View::Browse => UiAction::BrowseDown,
        Key::Function(1) => UiAction::ToggleHelp,
        Key::Function(5) => UiAction::Reload,
        _ => return None,
    })
}

/// Runs the mapped action and reports the key as handled.
fn dispatch_key(state: &mut State, action: UiAction, tx: &mut Tx) -> bool {
    dispatch(state, action, tx);
    true
}

/// The rating the configured answer key maps to, if this key is one.
fn grade_for_key(state: &State, event: &KeyEvent) -> Option<Rating> {
    [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
        .into_iter()
        .find(|rating| {
            answer_key_matches(state.options.study.answer_key(*rating), event)
        })
}

/// Parses the modifier names of one `QKeySequence`, in order.
fn parse_modifiers(parts: &[&str]) -> Option<Mods> {
    let mut mods = Mods::default();
    for modifier in parts {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" | "option" => mods.alt = true,
            "cmd" | "meta" | "command" => mods.cmd = true,
            _ => return None,
        }
    }
    Some(mods)
}

/// Splits one Anki `QKeySequence` into its modifiers and key name.
fn split_sequence(sequence: &str) -> Option<(Mods, &str)> {
    let trimmed = sequence.trim();
    if trimmed.is_empty() {
        return None;
    }
    // A trailing "+" is the plus key itself: "Ctrl++".
    if trimmed == "+" {
        return Some((Mods::default(), "+"));
    }
    if let Some(prefix) = trimmed.strip_suffix("++") {
        let parts = if prefix.is_empty() {
            Vec::new()
        } else {
            prefix.split('+').map(str::trim).collect::<Vec<_>>()
        };
        let mods = parse_modifiers(&parts)?;
        return Some((mods, "+"));
    }
    let mut parts: Vec<&str> = trimmed.split('+').map(str::trim).collect();
    let key = parts.pop()?;
    if key.is_empty() {
        return None;
    }
    let mods = parse_modifiers(&parts)?;
    Some((mods, key))
}

#[derive(Clone, Copy)]
enum NamedKey {
    Space,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

impl NamedKey {
    fn matches(self, event: &KeyEvent) -> bool {
        match self {
            Self::Space => matches!(&event.key, Key::Text(text) if text == " "),
            Self::Enter => matches!(event.key, Key::Enter),
            Self::Escape => matches!(event.key, Key::Escape),
            Self::Tab => matches!(event.key, Key::Tab),
            Self::Backspace => matches!(event.key, Key::Backspace),
            Self::Delete => matches!(event.key, Key::Delete),
            Self::Up => matches!(event.key, Key::Up),
            Self::Down => matches!(event.key, Key::Down),
            Self::Left => matches!(event.key, Key::Left),
            Self::Right => matches!(event.key, Key::Right),
            Self::Home => matches!(event.key, Key::Home),
            Self::End => matches!(event.key, Key::End),
            Self::PageUp => matches!(event.key, Key::PageUp),
            Self::PageDown => matches!(event.key, Key::PageDown),
        }
    }
}

/// Aliases, key variant, and display label for every named answer key.
struct AnswerKeyEntry {
    aliases: &'static [&'static str],
    key: NamedKey,
    label: &'static str,
}

const ANSWER_KEYS: &[AnswerKeyEntry] = &[
    AnswerKeyEntry {
        aliases: &["space"],
        key: NamedKey::Space,
        label: "Space",
    },
    AnswerKeyEntry {
        aliases: &["enter", "return"],
        key: NamedKey::Enter,
        label: "Enter",
    },
    AnswerKeyEntry {
        aliases: &["escape", "esc"],
        key: NamedKey::Escape,
        label: "Esc",
    },
    AnswerKeyEntry {
        aliases: &["tab"],
        key: NamedKey::Tab,
        label: "Tab",
    },
    AnswerKeyEntry {
        aliases: &["backspace"],
        key: NamedKey::Backspace,
        label: "Backspace",
    },
    AnswerKeyEntry {
        aliases: &["delete", "del"],
        key: NamedKey::Delete,
        label: "Delete",
    },
    AnswerKeyEntry {
        aliases: &["up"],
        key: NamedKey::Up,
        label: "Up",
    },
    AnswerKeyEntry {
        aliases: &["down"],
        key: NamedKey::Down,
        label: "Down",
    },
    AnswerKeyEntry {
        aliases: &["left"],
        key: NamedKey::Left,
        label: "Left",
    },
    AnswerKeyEntry {
        aliases: &["right"],
        key: NamedKey::Right,
        label: "Right",
    },
    AnswerKeyEntry {
        aliases: &["home"],
        key: NamedKey::Home,
        label: "Home",
    },
    AnswerKeyEntry {
        aliases: &["end"],
        key: NamedKey::End,
        label: "End",
    },
    AnswerKeyEntry {
        aliases: &["pageup"],
        key: NamedKey::PageUp,
        label: "Page Up",
    },
    AnswerKeyEntry {
        aliases: &["pagedown"],
        key: NamedKey::PageDown,
        label: "Page Down",
    },
];

fn named_answer_key(name: &str) -> Option<&AnswerKeyEntry> {
    ANSWER_KEYS
        .iter()
        .find(|entry| entry.aliases.contains(&name))
}

fn function_key_number(lower_name: &str) -> Option<u8> {
    lower_name.strip_prefix('f')?.parse().ok()
}

/// Whether a sequence names one key, with optional modifiers.
#[must_use]
pub fn is_single_key(sequence: &str) -> bool {
    let Some((_, key)) = split_sequence(sequence) else {
        return false;
    };
    if key.chars().count() == 1 {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    function_key_number(&lower).is_some() || named_answer_key(&lower).is_some()
}

/// Matches one Anki `QKeySequence` string against a key event. The modifiers
/// the sequence names must be held and the rest must not; the primary modifier
/// is `cmd` on macOS and Ctrl elsewhere.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only the named keys can match; every other key falls through"
)]
fn answer_key_matches(sequence: &str, event: &KeyEvent) -> bool {
    let Some((wanted, key)) = split_sequence(sequence) else {
        return false;
    };
    if event.mods.shift != wanted.shift || event.mods.alt != wanted.alt {
        return false;
    }
    // `cmd` is the platform's primary modifier: ⌘ on macOS, Ctrl elsewhere.
    if (wanted.cmd || wanted.ctrl) != event.mods.cmd {
        return false;
    }
    if key.chars().count() == 1 {
        let wanted_char = key.chars().next().map(|ch| ch.to_ascii_lowercase());
        return match &event.key {
            Key::Text(text) => single_char(text) == wanted_char,
            Key::Command(ch) => Some(*ch) == wanted_char,
            _ => false,
        };
    }
    let named = key.to_ascii_lowercase();
    if let Some(index) = function_key_number(&named) {
        return matches!(event.key, Key::Function(value) if value == index);
    }
    named_answer_key(&named).is_some_and(|entry| entry.key.matches(event))
}

/// The label a configured answer key shows on a rating cell and in the help
/// sheet: "ctrl+shift+k" reads as "Ctrl+Shift+K".
#[must_use]
pub fn display_answer_key(sequence: &str) -> String {
    let Some((mods, key)) = split_sequence(sequence) else {
        return String::new();
    };
    let mut parts = Vec::new();
    if mods.ctrl {
        parts.push(String::from("Ctrl"));
    }
    if mods.alt {
        parts.push(String::from("Alt"));
    }
    if mods.shift {
        parts.push(String::from("Shift"));
    }
    if mods.cmd {
        parts.push(String::from("Cmd"));
    }
    let named = key.to_ascii_lowercase();
    let label = named_answer_key(&named).map_or_else(
        || named.to_uppercase(),
        |entry| String::from(entry.label),
    );
    parts.push(label);
    parts.join("+")
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(ch.to_ascii_lowercase())
}

/// Timers: the toast deadline, the study clock, and background sync progress.
pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    changed |= poll_startup(state, now, tx);
    changed |= poll_pending_scene(state, tx);
    changed |= poll_settings(state);
    changed |= poll_collection_stamp(state);
    changed |= poll_toast_expiry(state, now, tx);
    changed |= poll_subsystems(state, now, tx);
    state.persist_if_changed();
    if changed {
        tx.request_poll();
    }
    changed
}

/// Advances the clock and starts the work owed on the first frame.
fn poll_startup(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    state.clock = now;
    if !state.started {
        state.started = true;
        if state.sync_at_startup {
            sync::start(state, tx);
        }
        sync::adopt_startup(state);
        return true;
    }
    false
}

/// Runs the scene work queued by the headless tooling.
fn poll_pending_scene(state: &mut State, tx: &mut Tx) -> bool {
    let Some(scene) = state.pending_scene.take() else {
        return false;
    };
    match scene {
        PendingScene::Review { reveal } => {
            review::start(state, None, tx);
            if reveal {
                review::reveal(state, tx);
            }
        }
        PendingScene::Statistics => statistics::refresh_now(state),
    }
    true
}

fn poll_settings(state: &mut State) -> bool {
    if state.view == View::Settings && !state.settings.loaded {
        settings::refresh(state);
        return true;
    }
    false
}

fn poll_collection_stamp(state: &mut State) -> bool {
    if state.clock < state.collection_checked_at {
        return false;
    }
    state.collection_checked_at = state.clock + 1.0;
    if state.stale_external {
        return false;
    }
    let stamp = state
        .store
        .collection_modified()
        .unwrap_or(state.collection_modified);
    if stamp == state.collection_modified {
        return false;
    }
    state.stale_external = true;
    state.toast(ToastKind::Error, EXTERNAL_CHANGE_MESSAGE);
    true
}

/// Retires expired toasts and schedules the next wake-up they need.
fn poll_toast_expiry(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let before = state.toasts.len();
    state.toasts.retain(|toast| toast.expires > now);
    let changed = state.toasts.len() != before;
    if state.toasts.is_empty() {
        state.toast_stack_expanded = false;
    }
    if let Some(next) = state
        .toasts
        .iter()
        .map(|toast| toast.expires)
        .min_by(f64::total_cmp)
    {
        tx.wake_at(next);
    }
    tx.wake_at(state.collection_checked_at);
    changed
}

fn poll_subsystems(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    changed |= state.view == View::Review && review::tick(state, now);
    changed |= browse::tick(state, now, tx);
    changed |= sync::poll(state, now, tx);
    changed |= decks::poll(state);
    changed |= statistics::poll_with_tx(state, tx);
    changed
}

type Scene = (&'static str, fn(&mut State));

/// Scenes the headless tooling renders: `--scene decks`, `--scene answer`, ... .
pub const SCENES: &[Scene] = &[
    ("decks", scene_decks),
    ("browse", scene_browse),
    ("question", scene_question),
    ("answer", scene_answer),
    ("add", scene_add),
    ("add-occlusion", scene_add_occlusion),
    ("add-typst", scene_add_typst),
    ("add-typst-error", scene_add_typst_error),
    ("statistics", scene_statistics),
    ("settings", scene_settings),
    ("help", scene_help),
    ("deck-options", scene_deck_options),
    ("toast", scene_toast),
    ("confirm", scene_confirm),
];

fn scene_decks(state: &mut State) {
    state.view = View::Decks;

    let stat = |counts: [usize; 4]| DeckStats {
        new_cards: counts[0],
        learning_cards: counts[1],
        review_cards: counts[2],
        total_cards: counts[3],
    };
    let fixture = [
        (1, "WorldFlags", stat([0, 0, 14, 204])),
        (2, "personal", stat([0, 0, 0, 2])),
        (3, "rbbk", stat([0, 0, 1, 166])),
        (4, "rbbk::databases", stat([0, 0, 0, 20])),
        (5, "rbbk::electrical_engineering", stat([0, 0, 1, 24])),
        (6, "rbbk::german", stat([0, 0, 0, 22])),
        (7, "rbbk::mathematics", stat([0, 0, 0, 25])),
        (
            8,
            "rbbk::operating_systems_and_networking",
            stat([0, 0, 0, 21]),
        ),
        (9, "rbbk::software_engineering", stat([0, 0, 0, 26])),
        (10, "rbbk::spanish", stat([0, 0, 0, 28])),
    ];
    state.decks = fixture
        .iter()
        .map(|(id, name, _)| Deck {
            id: *id,
            name: (*name).to_owned(),
            description: String::new(),
        })
        .collect();
    state.decks_ui.stats = fixture.iter().map(|(_, _, stats)| *stats).collect();
    state.decks_ui.totals = stat([0, 0, 15, 372]);
    state.decks_ui.forecast = vec![15, 12, 9, 9, 6, 7, 7];
    state.decks_ui.collection_start = 3 * 86_400;
    state.decks_ui.today = 0;
    state.decks_ui.stale = false;
    state.expanded.insert(String::from("rbbk"));
    state.selected = None;
}

fn scene_browse(state: &mut State) {
    state.view = View::Browse;
    browse::refresh(state);
}

const fn scene_question(state: &mut State) {
    state.view = View::Review;
    state.review.scope_all = true;
    state.pending_scene = Some(PendingScene::Review { reveal: false });
}

const fn scene_answer(state: &mut State) {
    state.view = View::Review;
    state.review.scope_all = true;
    state.pending_scene = Some(PendingScene::Review { reveal: true });
}

fn scene_add(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    add_card::seed_cloze_scene(state);
}

fn scene_add_typst(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    state.options.math_syntax = ranki_model::MathSyntax::Typst;
    add_card::seed_typst_scene(state);
}

fn scene_add_typst_error(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    state.options.math_syntax = ranki_model::MathSyntax::Typst;
    add_card::seed_typst_error_scene(state);
}

fn scene_add_occlusion(state: &mut State) {
    state.view = View::AddCard;
    select_first_deck(state);
    add_card::refresh(state);
    add_card::seed_occlusion_scene(state);
}
const fn scene_statistics(state: &mut State) {
    state.view = View::Statistics;
    state.pending_scene = Some(PendingScene::Statistics);
}

fn scene_settings(state: &mut State) {
    state.view = View::Settings;
    state.options.theme = crate::ThemeChoice::System;
    state.options.reduce_motion = None;
    state.options.math_syntax = ranki_model::MathSyntax::Latex;
    let _ = state.store.set_rollover(0);
    state.settings.rollover = 0;
    sync::seed_signed_in_for_scene(state);
}

const fn scene_help(state: &mut State) {
    state.help_open = true;
}

fn scene_deck_options(state: &mut State) {
    state.view = View::Decks;
    select_first_deck(state);
    decks::refresh(state);
    if let Some(deck) = state.selected {
        deck_options::open(state, deck);
    }
}

fn scene_toast(state: &mut State) {
    state.toast(ToastKind::Success, "Card added to Visual Deck");
    state.toast(ToastKind::Warning, "3 media files are missing");
    state.toast(
        ToastKind::Error,
        "AnkiWeb sync failed: check your connection",
    );
}

fn scene_confirm(state: &mut State) {
    state.confirmation = Some(Confirmation::Reload);
}

fn select_first_deck(state: &mut State) {
    if state.selected.is_none() {
        state.selected = state.decks.first().map(|deck| deck.id);
    }
}

#[cfg(test)]
mod tests {
    use super::{Launch, State, View, dispatch, is_single_key, view};
    use crate::{
        components::{TOOLTIP_DELAY, TOOLTIP_SWITCH_DELAY},
        decks,
        theme::NAV_WIDTH_MIN,
    };
    use ranki_model::{NewNote, StockModelKind, Store};
    use std::sync::{Arc, Mutex};

    fn launch(store: Box<dyn Store>) -> Launch {
        Launch {
            store,
            options: crate::Options::default(),
            save_settings: Arc::new(|_| Ok(())),
            sync_at_startup: false,
            startup_sync_result: Arc::new(Mutex::new(None)),
        }
    }

    fn seeded() -> (tempfile::TempDir, State) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("collection.anki2");
        let mut store =
            ranki_storage::Collection::create(&path).expect("create");
        let model = store.ensure_model(StockModelKind::Basic).expect("model");
        let deck = store.create_deck("Seeded").expect("deck");
        let note = NewNote {
            model_id: model.id,
            deck_id: deck.id,
            fields: vec!["Question?".to_owned(), "Answer!".to_owned()],
            tags: Vec::new(),
        };
        store.add_note(&note).expect("note");
        let mut state = State::launch(launch(Box::new(store)));
        decks::refresh(&mut state);
        (dir, state)
    }

    #[test]
    fn the_shell_draws_the_decks_screen_with_its_seeded_deck() {
        let (_dir, state) = seeded();
        assert_eq!(state.decks.len(), 1);
        let mut rt = rune::Runtime::new(
            state,
            view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        assert!(rt.find("root").is_some(), "the shell is mounted");
        assert_eq!(rt.state.view, View::Decks);
    }

    #[test]
    fn opening_browse_switches_the_screen_and_keeps_the_collection() {
        let (_dir, state) = seeded();
        let mut rt = rune::Runtime::new(
            state,
            view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.update(|state, tx| {
            dispatch(state, super::UiAction::OpenBrowse, tx);
        });
        rt.frame(0.0);
        assert_eq!(rt.state.view, View::Browse);
        assert_eq!(rt.state.decks.len(), 1);
    }

    #[test]
    fn a_tooltip_waits_for_the_rest_then_hides_at_once() {
        let (_dir, state) = seeded();
        let mut rt = shell(state);
        rt.frame(0.0);
        let divider = rt.find("nav-divider").expect("resize divider");
        rt.pointer_move(divider.0, divider.1);
        advance(&mut rt, 0.2);
        assert!(rt.help_tooltip().is_none(), "no tooltip during the wait");
        advance(&mut rt, 0.1);
        let (text, rect) = rt.help_tooltip().expect("tooltip after 250ms");
        let tip = text.to_owned();
        assert!(
            rect[1] > divider.1 && rect[1] - divider.1 < 20.0,
            "the tooltip sits just below the cursor: {rect:?} at {divider:?}"
        );
        assert!(
            (rect[0] + rect[2] * 0.5 - divider.0).abs() < 4.0,
            "the tooltip is centred on the cursor: {rect:?} at {divider:?}"
        );
        assert!(tip.contains("Drag to resize"), "{tip:?}");
        assert!(tip.contains("Click to collapse"), "{tip:?}");

        rt.pointer_move(800.0, 400.0);
        rt.frame(0.0);
        assert!(rt.help_tooltip().is_none(), "the tooltip hides at once");
    }

    #[test]
    fn a_second_tooltip_opens_at_once_but_the_delay_returns_after_a_break() {
        let (_dir, state) = seeded();
        let id = state.decks[0].id;
        let mut rt = shell(state);
        rt.frame(0.0);
        let divider = rt.find("nav-divider").expect("resize divider");
        rt.pointer_move(divider.0, divider.1);
        advance(&mut rt, 0.3);
        assert!(rt.help_tooltip().is_some());

        let menu = rt
            .find(&format!("decks-menu-{id}-trigger"))
            .expect("deck menu");
        rt.pointer_move(menu.0, menu.1);
        rt.frame(0.0);
        let tip = rt
            .help_tooltip()
            .map(|(text, _)| text.to_owned())
            .expect("the next tooltip opens without waiting");
        assert!(tip.contains("Click to manage deck"), "{tip:?}");

        rt.pointer_move(800.0, 400.0);
        advance(&mut rt, TOOLTIP_SWITCH_DELAY + 0.05);
        rt.pointer_move(divider.0, divider.1);
        rt.frame(0.0);
        assert!(
            rt.help_tooltip().is_none(),
            "the grace period is over, so the wait applies again"
        );
        advance(&mut rt, TOOLTIP_DELAY + 0.02);
        assert!(
            rt.help_tooltip().is_some(),
            "the tooltip returns after the wait"
        );
    }

    fn advance(rt: &mut rune::Runtime<State>, seconds: f64) {
        let step = 1.0 / 60.0;
        let mut left = seconds;
        while left > 0.0 {
            let dt = left.min(step);
            rt.frame(dt);
            left -= dt;
        }
    }
    #[test]
    fn the_divider_tooltip_follows_the_pointer_between_positions() {
        let (_dir, state) = seeded();
        let mut rt = shell(state);
        rt.frame(0.0);
        let divider = rt.find("nav-divider").expect("resize divider");
        rt.pointer_move(divider.0, 300.0);
        advance(&mut rt, 0.3);
        let (_, first) =
            rt.help_tooltip().expect("tooltip at the first position");

        rt.pointer_move(divider.0, 600.0);
        rt.frame(0.0);
        let (_, second) = rt
            .help_tooltip()
            .expect("the tooltip stays open and follows the pointer");
        assert!(
            second[1] > 600.0 && second[1] - 600.0 < 20.0,
            "the tooltip moved with the cursor: {first:?} then {second:?}"
        );
    }
    #[test]
    fn the_divider_tooltip_stays_hit_testable_between_physical_pixels() {
        for offset in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let (_dir, state) = seeded();
            let mut rt = rune::Runtime::new(
                state,
                view,
                (1280.0, 800.0),
                rune::Env::new(true, 2.0),
            );
            rt.frame(0.0);
            let divider = rt.find("nav-divider").expect("resize divider");
            rt.pointer_move(divider.0 + offset, 300.0 + offset);
            advance(&mut rt, TOOLTIP_DELAY + 0.05);
            assert!(
                rt.help_tooltip().is_some(),
                "the tooltip anchor still contains the pointer at offset {offset}"
            );
        }
    }

    #[test]
    fn formatting_buttons_explain_their_marks() {
        let (_dir, mut state) = seeded();
        state.view = View::AddCard;
        super::add_card::refresh(&mut state);
        let mut rt = shell(state);
        rt.frame(0.0);
        let help: Vec<_> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.help)
            .collect();
        assert!(help.iter().any(|text| text == "Bold"), "{help:?}");
        assert!(help.iter().any(|text| text == "Italic"), "{help:?}");
        assert!(!help.iter().any(|text| text == "B"), "{help:?}");
    }

    #[test]
    fn a_collapsed_rail_offers_to_expand() {
        let (_dir, mut state) = seeded();
        state.nav.width = Some(NAV_WIDTH_MIN);
        let mut rt = shell(state);
        rt.frame(0.0);
        let divider = rt.find("nav-divider").expect("resize divider");
        rt.pointer_move(divider.0, divider.1);
        advance(&mut rt, 0.3);
        let tip = rt
            .help_tooltip()
            .map(|(text, _)| text.to_owned())
            .expect("tooltip on the collapsed divider");
        assert!(tip.contains("Click to expand"), "{tip:?}");
    }

    #[test]
    fn rail_compaction_centers_icons_and_hides_faded_words() {
        let (_dir, mut state) = seeded();
        state.nav.width = Some(232.0);
        state.options.reduce_motion = Some(true);
        let mut rt = shell(state);
        rt.frame(0.0);

        let element = |rt: &rune::Runtime<State>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        let center_x = |rt: &rune::Runtime<State>, key: &str| {
            let info = element(rt, key);
            info.rect[0] + info.rect[2] * 0.5
        };
        let has_key = |rt: &rune::Runtime<State>, key: &str| {
            rt.accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| node.author_id() == Some(key))
        };

        assert!((center_x(&rt, "nav-icon-Decks") - 33.0).abs() < 0.01);
        let label = element(&rt, "nav-add-label");
        assert_eq!(label.opacity, 1.0);
        assert!(!label.inert);
        assert!(has_key(&rt, "nav-wordmark"));

        rt.update(|state, _tx| state.nav.width = Some(162.0));
        rt.frame(0.0);
        assert!((center_x(&rt, "nav-icon-Decks") - 81.0).abs() < 0.01);
        assert!((center_x(&rt, "nav-mark") - 81.0).abs() < 0.01);
        advance(&mut rt, 0.2);
        let label = element(&rt, "nav-add-label");
        assert_eq!(label.opacity, 0.0);
        assert!(label.inert);
        assert!(element(&rt, "nav-add-keycap").inert);
        assert!(!has_key(&rt, "nav-wordmark"));
        for key in ["nav-add", "nav-Decks", "nav-Browse"] {
            assert!(has_key(&rt, key), "compact rail keeps {key}");
        }
        let mark = rt
            .accessibility_tree()
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("nav-mark"))
            .and_then(|(_, node)| node.description())
            .map(str::to_owned);
        assert_eq!(mark.as_deref(), Some("Ranki"));

        rt.update(|state, _tx| state.nav.width = Some(232.0));
        rt.frame(0.0);
        assert!((center_x(&rt, "nav-icon-Decks") - 33.0).abs() < 0.01);
        advance(&mut rt, 0.2);
        let label = element(&rt, "nav-add-label");
        assert_eq!(label.opacity, 1.0);
        assert!(!label.inert);
        assert!(has_key(&rt, "nav-wordmark"));
    }

    fn shell(state: State) -> rune::Runtime<State> {
        rune::Runtime::new(
            state,
            view,
            (1280.0, 800.0),
            rune::Env::new(true, 1.0),
        )
    }

    #[test]
    fn function_keys_are_single_key_sequences() {
        assert!(is_single_key("f5"));
        assert!(is_single_key("F12"));
        assert!(!is_single_key("fabc"));
        assert!(!is_single_key("f256"));
        assert!(!is_single_key("function"));
    }
}
