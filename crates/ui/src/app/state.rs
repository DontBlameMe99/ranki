use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::{Arc, Mutex},
};

use ranki_core::FsrsScheduler;
use ranki_model::{Deck, Id, NoteModel, Store, UiState};
use ranki_sync::SyncOutcome;
use rune::Tx;
use rune::machine::Effects;
use rune_kit as kit;

#[cfg(feature = "frame-hud")]
use super::Hud;
use super::{
    Confirmation, MAX_TOASTS, StartupLoad, TOAST_LIFETIME, Toast, ToastKind,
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

pub struct Startup {
    store: Box<dyn Store>,
    options: Options,
    save_settings: SettingsSaver,
    sync_on_open: bool,
    sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    shared_update: Option<String>,
    scheduler_update: SchedulerUpdate,
}

impl Startup {
    #[must_use]
    pub fn new(
        store: Box<dyn Store>,
        options: Options,
        save_settings: SettingsSaver,
    ) -> Self {
        Self {
            store,
            options,
            save_settings,
            sync_on_open: false,
            sync_result: Arc::new(Mutex::new(None)),
            shared_update: None,
            scheduler_update: SchedulerUpdate::default(),
        }
    }

    #[must_use]
    pub fn with_startup_sync(
        mut self,
        sync_result: Arc<Mutex<Option<SyncOutcome>>>,
        sync_on_open: bool,
    ) -> Self {
        self.sync_result = sync_result;
        self.sync_on_open = sync_on_open;
        self
    }

    #[must_use]
    pub fn with_shared_update(mut self, update: Option<String>) -> Self {
        self.shared_update = update;
        self
    }

    #[must_use]
    pub fn with_scheduler_update(
        mut self,
        scheduler_update: SchedulerUpdate,
    ) -> Self {
        self.scheduler_update = scheduler_update;
        self
    }
}

pub struct State {
    pub store: Box<dyn Store>,
    pub options: Options,
    pub save_settings: SettingsSaver,
    pub scheduler: FsrsScheduler,
    pub sync_at_startup: bool,
    pub(super) launch_started: bool,
    pub(super) toast_pointer_inside: bool,
    pub(super) save_retry: Option<f64>,
    pub startup_sync_result: Arc<Mutex<Option<SyncOutcome>>>,
    pub shared_update: Option<String>,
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
    pub toasts: kit::ToastStack<Toast>,
    pub toast_seq: u64,
    pub toast_bar_at: f64,

    pub confirmation: Option<Confirmation>,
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

    pub fn launch(startup: Startup) -> Self {
        let mut state = Self::build(startup);
        state.reload_collection();
        decks::refresh(&mut state);
        state.greet_shared_update();
        state
    }

    pub fn launch_loading(startup: Startup) -> Self {
        let mut state = Self::build(startup);
        state.startup_load = StartupLoad::deferred();
        state.greet_shared_update();
        state
    }

    fn greet_shared_update(&mut self) {
        if let Some(text) = self.shared_update.take() {
            self.toast(ToastKind::Success, text);
        }
    }

    fn build(startup: Startup) -> Self {
        let Startup {
            store,
            options,
            save_settings,
            sync_on_open,
            sync_result,
            shared_update,
            scheduler_update,
        } = startup;
        let scheduler = ranki_core::from_settings(&options);
        let last_saved = options.clone();
        let browse =
            browse::State::with_background_writes(&options.paths.collection);
        let drawn_theme =
            theme::resolve_theme(true, options.theme).amoled(options.amoled);
        Self {
            store,
            options,
            save_settings,
            scheduler,
            sync_at_startup: sync_on_open,
            launch_started: false,
            toast_pointer_inside: false,
            save_retry: None,
            startup_sync_result: sync_result,
            shared_update,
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
            toasts: kit::ToastStack::default(),
            toast_seq: 0,
            toast_bar_at: 0.0,

            confirmation: None,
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
            kit_cache: RefCell::new(None),
            startup_load: StartupLoad::default(),
            scheduler_update,
            #[cfg(feature = "frame-hud")]
            hud: Hud::default(),
        }
    }

    #[must_use]
    pub const fn toast_pointer_inside(&self) -> bool {
        self.toast_pointer_inside
    }

    pub const fn set_toast_pointer_inside(&mut self, inside: bool) {
        self.toast_pointer_inside = inside;
    }

    #[must_use]
    pub const fn help_open(&self) -> bool {
        self.nav.help.is_open()
    }

    pub const fn set_help_open(&mut self, open: bool) {
        self.nav.help.set_open(open);
    }

    #[must_use]
    pub const fn import_running(&self) -> bool {
        self.decks_ui.import_running()
    }

    pub const fn set_import_running(&mut self, running: bool) {
        self.decks_ui.set_import_running(running);
    }

    #[must_use]
    pub const fn theme(&self) -> theme::Theme {
        theme::resolve_theme(self.system_dark.get(), self.options.theme)
            .amoled(self.options.amoled)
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

    #[must_use]
    pub const fn studying(&self) -> bool {
        matches!(self.view, View::Review) && self.review.current.is_some()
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
        let _ = self.toasts.step(kit::ToastEvent::Shown {
            key: format!("toast-card-{seq}"),
            options: Toast {
                kind,
                text: text.into(),
            },
            secs: Some(TOAST_LIFETIME),
            now: self.clock,
        });
        let excess = self.toasts.entries().len().saturating_sub(MAX_TOASTS);
        let oldest: Vec<u64> = self
            .toasts
            .entries()
            .iter()
            .take(excess)
            .map(|entry| entry.id)
            .collect();
        for id in oldest {
            let _ = self.toasts.step(kit::ToastEvent::Dismissed {
                id: Some(id),
                now: self.clock,
            });
        }
        self.toasts.entries().last().map_or(seq, |entry| entry.id)
    }

    pub fn toast_event(&mut self, event: kit::ToastEvent<Toast>, tx: &mut Tx) {
        let dismissed = matches!(event, kit::ToastEvent::Dismissed { .. });
        wake_toast_due(self.toasts.step(event), tx);
        // Dismissing down to one toast collapses the stack in the kit and
        // resumes the timer. If the pointer is still inside, re-enter so it stays paused.
        if dismissed
            && self.toast_pointer_inside()
            && !self.toasts.entries().is_empty()
        {
            let now = tx.clock();
            wake_toast_due(
                self.toasts.step(kit::ToastEvent::PointerOver { now }),
                tx,
            );
        }
    }
}

fn wake_toast_due(effects: Effects<kit::ToastEffect>, tx: &mut Tx) {
    for due in effects.into_iter().filter_map(|effect| match effect {
        kit::ToastEffect::WakeAt(due) => Some(due),
        kit::ToastEffect::Pulse(_) | kit::ToastEffect::Closed(_) => None,
    }) {
        tx.wake_at(due);
    }
}
