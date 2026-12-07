//! Window state, the visible screen, and the toasts it shows.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::{Arc, Mutex},
};

use ranki_core::FsrsScheduler;
use ranki_model::{Deck, Id, NoteModel, Store, UiState, UiView};
use ranki_sync::SyncOutcome;
use rune::Tx;
use rune_kit as kit;

#[cfg(feature = "frame-hud")]
use super::Hud;
use super::{
    Confirmation, MAX_TOASTS, StartupLoad, TOAST_LIFETIME, Toast, ToastHold,
    ToastKind,
};
use crate::{
    Options, SettingsSaver, add_card, browse, card_view, components,
    deck_options, decks, exam, filtered_deck, nav, note_types, persist, review,
    settings, sound, statistics, study_ahead, sync, tags, theme,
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
    NoteTypes,
    Tags,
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
            UiView::NoteTypes => Self::NoteTypes,
            UiView::Tags => Self::Tags,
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
            View::NoteTypes => Self::NoteTypes,
            View::Tags => Self::Tags,
        }
    }
}

/// Scheduler weights the auto-optimizer fitted while the window was open.
pub type SchedulerUpdate = Arc<Mutex<Option<ranki_core::FsrsParams>>>;

/// Values the window needs before the Rune state exists.
pub struct Launch {
    pub store: Box<dyn Store>,
    pub options: Options,
    pub save_settings: SettingsSaver,
    pub sync_at_startup: bool,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    /// What linked packages did before the window opened, or `None`.
    pub shared_update: Option<String>,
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
    /// What linked packages did before the window opened, held until the toast
    /// stack exists.
    pub shared_update: Option<String>,
    /// Set once the first frame has run, so startup work begins after it.
    pub started: bool,
    /// Whether the desktop is in dark mode, as the window shows it.
    pub system_dark: Cell<bool>,
    /// Whether the window last reported the desktop in dark mode, or `None`
    /// before the first frame. [`poll`] takes a report that differs, so a
    /// switch in the desktop's own appearance lands every colour on one frame.
    pub reported_dark: Cell<Option<bool>>,
    /// The appearance the last commit drew, so a theme change lands its
    /// colours on one frame instead of fading element by element.
    pub drawn_theme: theme::Theme,
    /// Whether the desktop asks apps to reduce motion, refreshed by every
    /// frame.
    pub system_reduced_motion: Cell<bool>,
    /// The window's width in points, reported by the root's layout callback,
    /// or [`FIRST_WIDTH`] on Android until the first frame runs.
    pub width: f32,
    /// The height in points left below the system status bar, reported by the
    /// root's layout callback, or [`FIRST_HEIGHT`] on Android until the first
    /// frame runs.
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
    /// The card a hover holds open, so it and the older cards above it stay.
    pub toast_hold: Option<ToastHold>,
    pub help_open: bool,
    pub confirmation: Option<Confirmation>,
    pub import_running: bool,
    pub deck_options: deck_options::State,
    pub filtered_deck: filtered_deck::State,
    pub study_ahead: study_ahead::State,
    pub exam: exam::State,
    pub decks_ui: decks::State,
    pub browse: browse::State,
    pub review: review::State,
    pub add: add_card::State,
    pub statistics: statistics::State,
    pub settings: settings::State,
    pub note_types: note_types::State,
    pub tags: tags::State,
    pub sync: sync::State,
    pub nav: nav::State,
    /// Decoded images for cards, previews, and media.
    pub images: Option<rune::ImageCache>,
    /// The app's wake handle, for a change that has to wait a frame.
    pub wake: Option<rune::Waker>,
    /// Sound playback for card media.
    pub sound: sound::Player,
    /// Parsed and rasterized card bodies, keyed by note and side.
    pub cards: card_view::Cache,
    pub expanded: HashSet<String>,
    pub selected: Option<Id>,
    /// Work a headless scene needs on the first frame, which has a `Tx`.
    pub pending_scene: Option<PendingScene>,
    /// Last settings written by the saver, so automatic saves dedupe.
    pub last_saved: ranki_model::Settings,
    /// A write of window state alone: its frame clock deadline, and the
    /// snapshot it was armed from so a later change pushes the deadline out.
    pub pending_ui_write: Option<(f64, UiState)>,
    /// Whether the last settings write failed, so the next attempt waits out
    /// [`super::UI_WRITE_DELAY`] instead of running once per frame.
    pub save_failed: bool,
    /// The last component theme built, with the appearance it belongs to.
    pub kit_cache: RefCell<Option<(theme::Theme, kit::Kit)>>,
    /// The deck and model read the first frame waits for.
    pub startup_load: StartupLoad,
    /// Weights the optimizer fitted while the window was open.
    pub scheduler_update: SchedulerUpdate,
    /// The frame-time readout, in builds that compile it in.
    #[cfg(feature = "frame-hud")]
    pub hud: Hud,
}
/// The size the first commit assumes while the root's layout callback has yet
/// to report the window's own. A phone held upright opens fullscreen on a
/// window narrower than the desktop shell's threshold, so it draws the shell it
/// keeps in its first frame. A wide Android window (a landscape phone, a
/// tablet) draws the bottom-bar shell first and swaps to the rail on its second
/// frame, and the desktop keeps the size its window opens at.
const FIRST_WIDTH: f32 = if cfg!(target_os = "android") {
    390.0
} else {
    crate::WINDOW_SIZE.0
};
const FIRST_HEIGHT: f32 = if cfg!(target_os = "android") {
    844.0
} else {
    crate::WINDOW_SIZE.1
};

/// Scene work that needs the frame's `Tx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingScene {
    Review { reveal: bool },
}
impl State {
    /// The state `AppSpec` names. [`crate::run`] replaces it with
    /// [`State::launch`] before the window opens, so this never runs.
    pub fn init() -> Self {
        unreachable!("ranki-ui builds its state with App::init")
    }

    /// Builds the window state from the binary's arguments, reading the
    /// collection before the first frame.
    pub fn launch(launch: Launch) -> Self {
        let mut state = Self::build(launch);
        let saved = state.options.ui_state.clone();
        state.reload_collection();
        persist::restore(&mut state, &saved);
        state.options.ui_state = persist::capture(&state);
        state.last_saved = state.options.clone();
        // The deck screen draws its counts on the first frame, so they are
        // filled here instead of by the scroll container's layout callback.
        decks::refresh(&mut state);
        state.greet_shared_update();
        state
    }

    /// Builds the window state the same way, and leaves the deck list, the
    /// note models, and their counts to [`super::startup`], so the first frame
    /// draws without opening the collection.
    pub fn launch_loading(launch: Launch) -> Self {
        let mut state = Self::build(launch);
        let saved = state.options.ui_state.clone();
        persist::restore(&mut state, &saved);
        state.options.ui_state = persist::capture(&state);
        state.last_saved = state.options.clone();
        state.startup_load = StartupLoad::deferred();
        state.greet_shared_update();
        state
    }

    /// Shows what linked packages did before the window opened.
    fn greet_shared_update(&mut self) {
        if let Some(text) = self.shared_update.take() {
            self.toast(ToastKind::Success, text);
        }
    }

    /// The field values both launches share.
    fn build(launch: Launch) -> Self {
        let Launch {
            store,
            options,
            save_settings,
            sync_at_startup,
            startup_sync_result,
            shared_update,
        } = launch;
        let scheduler = ranki_core::from_settings(&options);
        let saved = options.ui_state.clone();
        let last_saved = options.clone();
        // Bulk writes run beside the window, on the collection it opens.
        let browse =
            browse::State::with_background_writes(&options.paths.collection);
        // What the first frame draws: the default appearance until the window
        // reports its own.
        let drawn_theme =
            theme::resolve_theme(true, options.theme, options.amoled);
        Self {
            store,
            options,
            save_settings,
            scheduler,
            sync_at_startup,
            startup_sync_result,
            shared_update,
            started: false,
            system_dark: Cell::new(true),
            reported_dark: Cell::new(None),
            drawn_theme,
            system_reduced_motion: Cell::new(false),
            width: FIRST_WIDTH,
            height: FIRST_HEIGHT,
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
            toast_hold: None,
            help_open: false,
            confirmation: None,
            import_running: false,
            deck_options: deck_options::State::default(),
            filtered_deck: filtered_deck::State::default(),
            study_ahead: study_ahead::State::default(),
            exam: exam::State::default(),
            decks_ui: decks::State::default(),
            browse,
            review: review::State::default(),
            add: add_card::State::new(),
            statistics: statistics::State::default(),
            settings: settings::State::default(),
            note_types: note_types::State::default(),
            tags: tags::State::default(),
            sync: sync::State::new(),
            nav: nav::State::default(),
            images: None,
            wake: None,
            sound: sound::Player::silent(),
            cards: card_view::Cache::new(),
            expanded: saved.expanded_decks.iter().cloned().collect(),
            selected: saved.selected_deck,
            pending_scene: None,
            last_saved,
            pending_ui_write: None,
            save_failed: false,
            kit_cache: RefCell::new(None),
            startup_load: StartupLoad::default(),
            scheduler_update: SchedulerUpdate::default(),
            #[cfg(feature = "frame-hud")]
            hud: Hud::default(),
        }
    }

    /// The resolved appearance.
    #[must_use]
    pub const fn theme(&self) -> theme::Theme {
        theme::resolve_theme(
            self.system_dark.get(),
            self.options.theme,
            self.options.amoled,
        )
    }

    /// Asks for another frame, for a change this one cannot finish: a switch in
    /// the desktop's appearance waits for [`poll`].
    pub fn request_frame(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    /// Lands every colour of a theme change in this commit. The widgets that
    /// carry their own spring would otherwise fade their fill while the rest of
    /// the window switches, so a theme change paints in one frame from top to
    /// bottom.
    pub fn land_theme_change(&mut self, tx: &mut Tx) {
        let theme = self.theme();
        if theme == self.drawn_theme {
            return;
        }
        self.drawn_theme = theme;
        tx.color_motion(rune::Spring::NONE);
    }

    /// Whether animations play: the window's choice, else the desktop's.
    #[must_use]
    pub fn animations(&self) -> bool {
        !self
            .options
            .reduce_motion
            .unwrap_or_else(|| self.system_reduced_motion.get())
    }

    /// The Catppuccin roles for the resolved appearance.
    #[must_use]
    pub fn colors(&self) -> theme::Palette {
        theme::palette(self.theme())
    }

    /// The rune-kit theme built from the Catppuccin roles.
    ///
    /// Building it solves contrast with an iterative bisection, and every screen
    /// asks for it while it draws, so the result is kept until the appearance
    /// changes.
    #[must_use]
    pub fn kit(&self) -> kit::Kit {
        let theme = self.theme();
        if let Some((cached, kit)) = self.kit_cache.borrow().as_ref()
            && *cached == theme
        {
            return kit.clone();
        }
        let kit = components::kit(self.colors(), theme);
        *self.kit_cache.borrow_mut() = Some((theme, kit.clone()));
        kit
    }

    /// Switches screens, persisting the choice.
    pub fn goto(&mut self, view: View, tx: &mut Tx) {
        // A sound belongs to the screen whose row started it.
        self.sound.stop();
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
            View::NoteTypes => {
                note_types::refresh(self);
                tx.focus("note-type-name", true);
            }
            View::Tags => {
                tags::refresh(self);
                tx.focus("tags-search-input", true);
            }
        }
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

    /// Holds the countdown of the card `seq` and the older cards stacked above
    /// it while the pointer rests on it.
    pub fn hold_toast(&mut self, seq: u64, now: f64) {
        self.hold_toasts_open(now);
        self.toast_hold = Some(ToastHold { seq, since: now });
    }

    /// Releases what a hover held, when the pointer leaves the card `seq`,
    /// after crediting the time it rested since the last poll.
    pub fn release_toast(&mut self, seq: u64, now: f64) {
        if self.toast_hold.is_some_and(|hold| hold.seq == seq) {
            self.hold_toasts_open(now);
            self.toast_hold = None;
        }
    }

    /// Slides the held cards' deadline forward by the time the pointer rested
    /// on them, so a hovered message waits instead of expiring.
    pub fn hold_toasts_open(&mut self, now: f64) {
        let Some(hold) = self.toast_hold else {
            return;
        };
        let Some(index) =
            self.toasts.iter().position(|toast| toast.seq == hold.seq)
        else {
            self.toast_hold = None;
            return;
        };
        let held_for = (now - hold.since).max(0.0);
        self.toast_hold = Some(ToastHold { since: now, ..hold });
        for toast in self.toasts.iter_mut().take(index.saturating_add(1)) {
            toast.expires += held_for;
        }
    }

    /// How many of the stack's leading cards a hover holds open: the hovered
    /// card and the older ones it sits in front of.
    pub fn held_toasts(&self) -> usize {
        let Some(hold) = self.toast_hold else {
            return 0;
        };
        self.toasts
            .iter()
            .position(|toast| toast.seq == hold.seq)
            .map_or(0, |index| index.saturating_add(1))
    }
}
