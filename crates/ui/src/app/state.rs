use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::{Arc, Mutex},
};

use ranki_core::FsrsScheduler;
use ranki_model::{Deck, Id, NoteModel, Store, UiState};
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
    deck_options, decks, exam, filtered_deck, nav, note_types, review,
    settings, sound, statistics, study_ahead, sync, tags, theme,
};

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

pub type SchedulerUpdate = Arc<Mutex<Option<ranki_core::FsrsParams>>>;

type KitCache = Option<(theme::Theme, bool, kit::Kit)>;

pub struct Launch {
    pub store: Box<dyn Store>,
    pub options: Options,
    pub save_settings: SettingsSaver,
    pub sync_at_startup: bool,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    pub shared_update: Option<String>,
}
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
    pub shared_update: Option<String>,
    pub started: bool,
    pub system_dark: Cell<bool>,
    pub reported_dark: Cell<Option<bool>>,
    pub drawn_theme: theme::Theme,
    pub system_reduced_motion: Cell<bool>,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub clock: f64,
    pub view: View,
    pub previous_view: View,
    pub decks: Vec<Deck>,
    pub models: Vec<NoteModel>,
    pub collection_modified: i64,
    pub collection_checked_at: f64,
    pub toasts: Vec<Toast>,
    pub toast_seq: u64,
    pub toast_stack_expanded: bool,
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
    pub review_seq: u64,
    pub add: add_card::State,
    pub statistics: statistics::State,
    pub settings: settings::State,
    pub note_types: note_types::State,
    pub tags: tags::State,
    pub sync: sync::State,
    pub nav: nav::State,
    pub images: Option<rune::ImageCache>,
    pub wake: Option<rune::Waker>,
    pub sound: sound::Player,
    pub cards: card_view::Cache,
    pub expanded: HashSet<String>,
    pub selected: Option<Id>,
    pub pending_scene: Option<bool>,
    pub last_saved: ranki_model::Settings,
    pub pending_ui_write: Option<(f64, UiState)>,
    pub save_failed: bool,
    pub kit_cache: RefCell<KitCache>,
    pub startup_load: StartupLoad,
    pub scheduler_update: SchedulerUpdate,
    #[cfg(feature = "frame-hud")]
    pub hud: Hud,
}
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

impl State {
    pub fn init() -> Self {
        unreachable!("ranki-ui builds its state with App::init")
    }

    pub fn launch(launch: Launch) -> Self {
        let mut state = Self::build(launch);
        state.reload_collection();
        decks::refresh(&mut state);
        state.greet_shared_update();
        state
    }

    pub fn launch_loading(launch: Launch) -> Self {
        let mut state = Self::build(launch);
        state.startup_load = StartupLoad::deferred();
        state.greet_shared_update();
        state
    }

    fn greet_shared_update(&mut self) {
        if let Some(text) = self.shared_update.take() {
            self.toast(ToastKind::Success, text);
        }
    }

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
        let last_saved = options.clone();
        let browse =
            browse::State::with_background_writes(&options.paths.collection);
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
            scale: 1.0,
            clock: 0.0,
            view: View::Decks,
            previous_view: View::Decks,
            decks: Vec::new(),
            models: Vec::new(),
            collection_modified: 0,
            collection_checked_at: 1.0,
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
            review_seq: 0,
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
            expanded: HashSet::new(),
            selected: None,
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

    #[must_use]
    pub const fn theme(&self) -> theme::Theme {
        theme::resolve_theme(
            self.system_dark.get(),
            self.options.theme,
            self.options.amoled,
        )
    }

    pub fn request_frame(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    pub fn land_theme_change(&mut self, tx: &mut Tx) {
        let theme = self.theme();
        if theme == self.drawn_theme {
            return;
        }
        self.drawn_theme = theme;
        tx.color_motion(rune::Spring::NONE);
    }

    #[must_use]
    pub fn animations(&self) -> bool {
        !self
            .options
            .reduce_motion
            .unwrap_or_else(|| self.system_reduced_motion.get())
    }

    #[must_use]
    pub fn colors(&self) -> theme::Palette {
        theme::palette(self.theme())
    }

    #[must_use]
    pub fn kit(&self) -> kit::Kit {
        let theme = self.theme();
        let animations = self.animations();
        if let Some((cached, cached_animations, kit)) =
            self.kit_cache.borrow().as_ref()
            && *cached == theme
            && *cached_animations == animations
        {
            return kit.clone();
        }
        let kit = components::kit(self.colors(), theme, animations);
        *self.kit_cache.borrow_mut() = Some((theme, animations, kit.clone()));
        kit
    }

    pub fn goto(&mut self, view: View, tx: &mut Tx) {
        self.sound.stop();
        if view != self.view {
            self.browse.clear_transient();
            self.decks_ui.menu = None;
            self.add.clear_transient();
        }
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
        match view {
            View::Decks if decks::needs_refresh(self) => decks::refresh(self),
            View::Decks | View::Review => {}
            View::Browse => browse::refresh(self),
            View::Statistics => statistics::refresh(self, tx),
            View::AddCard => add_card::refresh(self),
            View::Settings => settings::refresh(self),
            View::NoteTypes => note_types::refresh(self),
            View::Tags => tags::refresh(self),
        }
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let _ = self.set_toast(kind, text);
    }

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

    pub fn clear_toast_if(&mut self, seq: Option<u64>) {
        match seq {
            Some(target) => self.toasts.retain(|toast| toast.seq != target),
            None => self.toasts.clear(),
        }
        if self.toasts.is_empty() {
            self.toast_stack_expanded = false;
        }
    }

    pub fn hold_toast(&mut self, seq: u64, now: f64) {
        self.hold_toasts_open(now);
        self.toast_hold = Some(ToastHold { seq, since: now });
    }

    pub fn release_toast(&mut self, seq: u64, now: f64) {
        if self.toast_hold.is_some_and(|hold| hold.seq == seq) {
            self.hold_toasts_open(now);
            self.toast_hold = None;
        }
    }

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
