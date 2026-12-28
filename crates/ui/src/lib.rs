#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
#[path = "screens/add_card/mod.rs"]
mod add_card;
#[path = "support/app/mod.rs"]
mod app;
#[path = "support/bench.rs"]
mod bench;
#[path = "support/brand.rs"]
mod brand;
#[path = "screens/browse/mod.rs"]
mod browse;
#[path = "support/build_info.rs"]
mod build_info;
#[path = "screens/card_view/mod.rs"]
mod card_view;
mod components;
#[path = "panels/deck_options/mod.rs"]
mod deck_options;
#[path = "screens/decks/mod.rs"]
mod decks;
#[path = "panels/exam/mod.rs"]
mod exam;
#[path = "panels/filtered_deck.rs"]
mod filtered_deck;
#[path = "support/keymap.rs"]
pub mod keymap;
#[path = "panels/nav/mod.rs"]
mod nav;
#[path = "screens/note_types/mod.rs"]
mod note_types;
#[path = "screens/review/mod.rs"]
mod review;
#[path = "support/save.rs"]
mod save;
#[path = "support/screen_awake.rs"]
mod screen_awake;
#[path = "support/selection.rs"]
mod selection;
#[path = "panels/settings/mod.rs"]
mod settings;
#[path = "support/sound/mod.rs"]
mod sound;
#[path = "panels/statistics/mod.rs"]
mod statistics;
#[path = "panels/study_ahead.rs"]
mod study_ahead;
#[path = "panels/sync/mod.rs"]
mod sync;
#[path = "screens/tags/mod.rs"]
mod tags;
#[cfg(test)]
mod ui_tests;

#[path = "kit/badge.rs"]
mod badge;
#[path = "kit/button.rs"]
mod button;
#[path = "kit/component_tags.rs"]
mod component_tags;
#[path = "kit/deck.rs"]
mod deck;
#[path = "kit/field.rs"]
mod field;
#[path = "kit/fold.rs"]
mod fold;
#[path = "kit/icons.rs"]
mod icons;
#[path = "kit/look.rs"]
mod look;
#[path = "kit/pointer.rs"]
mod pointer;
#[path = "kit/popup.rs"]
mod popup;
#[path = "kit/screen.rs"]
mod screen;
#[path = "kit/segmented.rs"]
mod segmented;
#[path = "kit/theme.rs"]
mod theme;
#[path = "kit/tip.rs"]
mod tip;
#[path = "kit/tone.rs"]
mod tone;

use crate::statistics::Range;
use add_card::SavedDraft;
use ranki_core::{FsrsScheduler, Store};
use ranki_model::{
    Card, Deck, ExamStatus, Id, NoteModel, Rating, RemovedCards, Settings,
    StoreError, UiState,
};
use ranki_storage::ReopeningCollection;
use ranki_sync::SyncOutcome;
use rune::machine::Effects;
use rune::{
    App, AppSpec, Cx, El, Icon, Key, KeyEvent, Picked, PointerButton,
    PointerEvent, PointerPress, TextEdit, Tx, Waker,
};
use rune_kit as kit;
use std::iter::successors;
use std::{
    cell::{Cell, RefCell},
    collections::{HashSet, VecDeque},
    env, mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

#[cfg(feature = "frame-hud")]
use app::Hud;

pub use bench::{BenchApp, BenchKey};
pub use ranki_model::ThemeChoice;
pub use screen_awake::keep_screen_awake;
pub use sync::foreground;

pub(crate) const WINDOW_SIZE: (f32, f32) = (1280.0, 800.0);

pub(crate) const STEPPER_WIDTH: f32 = 170.0;

pub type SettingsSaver =
    Arc<dyn Fn(&Settings) -> Result<(), String> + Send + Sync>;

pub type Options = Settings;

static ICON: &[u8] = include_bytes!("../../../assets/icons/ranki.png");

static FONTS: &[&[u8]] = &[
    include_bytes!("../assets/Inter-Regular.ttf"),
    include_bytes!("../assets/Inter-Medium.ttf"),
    include_bytes!("../assets/Inter-SemiBold.ttf"),
    include_bytes!("../assets/Inter-Bold.ttf"),
    include_bytes!("../assets/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/JetBrainsMono-Medium.ttf"),
];

pub fn run(startup: Startup) {
    rune::set_app_id("ranki");
    if let Err(error) = rune::set_app_icon(ICON) {
        eprintln!("ranki: cannot set the app icon: {error}");
    }
    let spec = AppSpec {
        title: "Ranki",
        size: WINDOW_SIZE,
        min_size: Some((320.0, 480.0)),
        init: app::State::init,
        view: app::view,
        scenes: app::SCENES,
        fonts: FONTS,
        families: (theme::FONT_FAMILY, theme::MONO_FAMILY),
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
    };
    let scene_seeded = env::args().any(|argument| {
        argument == "--scene" || argument.starts_with("--scene=")
    });
    #[cfg(feature = "frame-hud")]
    let (app, run_hud) = app::hud::hooks(App::new(spec));
    #[cfg(not(feature = "frame-hud"))]
    let app = App::new(spec);
    app.init(move || {
        let state = if scene_seeded {
            app::State::launch(startup)
        } else {
            app::State::launch_loading(startup)
        };
        #[cfg(feature = "frame-hud")]
        let mut state = state;
        #[cfg(feature = "frame-hud")]
        {
            state.hud = run_hud;
        }
        state
    })
    .settle_ready(Duration::from_secs(5), |state| {
        !state.startup_load.pending()
    })
    .on_quit(|state, _tx| {
        if let Err(error) = state.save_now() {
            eprintln!("ranki: cannot save settings on quit: {error}");
        }
    })
    .on_focus(sync::focus)
    .run();
}

#[must_use]
pub fn now_secs() -> i64 {
    match ranki_model::now_secs() {
        Ok(seconds) => seconds,
        Err(ranki_model::ClockError::BeforeEpoch(_)) => 0,
        Err(ranki_model::ClockError::OutOfRange) => i64::MAX,
    }
}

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
}
pub const TOAST_LIFETIME: f64 = 5.0;
pub const MAX_TOASTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetAside {
    Suspend,
    Bury,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    Reveal,
    Space,
    Grade(Rating),
    SetAside(SetAside),
    Retry,
    RetryStatistics,
    SetStatsRange(Range),
    Undo,
    StudyAgain,
    StartStudy,
    StudySelectedDeck,
    StudyAhead,
    EndSession,
    OpenDecks,
    OpenStatistics,
    OpenBrowse,
    OpenAdd,
    EditCard,
    OpenSettings,
    OpenNoteTypes,
    OpenTags,
    SetTheme(crate::ThemeChoice),
    SetAmoled(bool),
    SetReduceMotion(Option<bool>),
    SetMathSyntax(ranki_model::MathSyntax),
    CreateDeck,
    SaveNote,
    CancelAdd,
    ToggleHelp,
    Confirm,
    CancelDialog,
    NextDeck,
    FocusSearch,
    ClearBrowseSearch,
    BrowseUp,
    BrowseDown,
    SyncNow,
    ToggleAutoSync,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    RemoveDeck {
        id: Id,
        name: String,
    },
    RemoveNoteType {
        ids: Vec<Id>,
        names: Vec<String>,
    },
    RemoveUnusedNoteTypes {
        ids: Vec<Id>,
    },
    RemoveTag {
        names: Vec<String>,
        notes: usize,
        children: usize,
    },
    RemoveUnusedTags {
        tags: usize,
    },
    RemoveCards {
        ids: Vec<Id>,
        front: String,
    },
    RescheduleDeck {
        deck: Id,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RowHit(pub Id);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DeckRowHit(pub Id);
#[derive(Clone, Copy)]
pub struct TablePress<'a> {
    pub table: &'a str,
    pub button: PointerButton,
    pub press: PointerEvent,
}
struct TaggedPress<'a, T, F> {
    press: TablePress<'a>,
    id_of: fn(&T) -> Id,
    open: F,
}
pub fn on_row(
    tx: &mut Tx,
    press: TablePress<'_>,
    open: impl FnOnce(&mut State, Id, PointerPress) + 'static,
) {
    on_tagged(
        tx,
        TaggedPress {
            press,
            id_of: |hit: &RowHit| hit.0,
            open,
        },
    );
}
pub fn on_deck_row(
    tx: &mut Tx,
    press: TablePress<'_>,
    open: impl FnOnce(&mut State, Id, PointerPress) + 'static,
) {
    on_tagged(
        tx,
        TaggedPress {
            press,
            id_of: |hit: &DeckRowHit| hit.0,
            open,
        },
    );
}
fn on_tagged<T: Copy + 'static, F>(tx: &mut Tx, request: TaggedPress<'_, T, F>)
where
    F: FnOnce(&mut State, Id, PointerPress) + 'static,
{
    let table = request.press.table;
    let button = request.press.button;
    let press = request.press.press;
    let id_of = request.id_of;
    let open = request.open;
    if button != PointerButton::Secondary {
        return;
    }
    let at = press.window();
    tx.element_at_in(
        table,
        press.window_x,
        press.window_y,
        move |state: &mut State, picked: Option<Picked>, _tx| {
            let found =
                picked.as_ref().and_then(|hit| hit.data::<T>()).map(id_of);
            let Some(id) = found else {
                return;
            };
            open(state, id, at);
        },
    );
}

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
    pub(crate) launch_started: bool,
    pub(crate) toast_pointer_inside: bool,
    pub(crate) save_retry: Option<f64>,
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
    pub collection_wake_at: f64,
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
    #[must_use]
    pub fn init() -> Self {
        unreachable!("ranki-ui builds its state with App::init")
    }
    #[must_use]
    pub fn launch(startup: Startup) -> Self {
        let mut state = Self::build(startup);
        state.reload_collection();
        decks::refresh(&mut state);
        state.greet_shared_update();
        state
    }
    #[must_use]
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
            collection_wake_at: 0.0,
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
impl State {
    pub fn reload_collection(&mut self) {
        match self.store.decks() {
            Ok(decks) => self.decks = decks,
            Err(error) => self.toast(ToastKind::Error, error.to_string()),
        }
        match self.store.models() {
            Ok(models) => self.models = models,
            Err(error) => self.toast(ToastKind::Error, error.to_string()),
        }
        add_card::sync_model_index(self);
        note_collection_change(self);
        self.decks_ui.mark_stale();
        self.statistics.mark_stale();
        self.browse.mark_stale();
        if self.view == View::Tags {
            tags::refresh(self);
        }
        if self.view == View::NoteTypes
            && let Ok(counts) = self.store.model_note_counts()
        {
            self.note_types.notes = counts;
            self.note_types.revision = self.note_types.revision.wrapping_add(1);
        }
        if self.exam.deck.is_some() {
            exam::refresh_preview(self);
        }
        if self.browse.queue.pending() == 0 {
            self.settings.loaded = false;
        }
    }
}
pub fn note_collection_change(state: &mut State) {
    state.ui_note_collection_change();
}
pub(crate) fn current_stamp(state: &State) -> i64 {
    state.ui_current_stamp()
}
impl State {
    fn ui_note_collection_change(&mut self) {
        self.collection_modified = self.ui_current_stamp();
        self.collection_checked_at = self.clock + 1.0;
    }
    fn ui_current_stamp(&self) -> i64 {
        self.store
            .collection_modified()
            .unwrap_or(self.collection_modified)
    }
}
struct Load {
    decks: Vec<Deck>,
    models: Vec<NoteModel>,
    counts: decks::Counts,
    modified: i64,
}
type Slot = Arc<Mutex<Option<Result<Load, String>>>>;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Loaded,
    Owed,
    Reading,
}
#[derive(Default)]
pub struct StartupLoad {
    phase: Phase,
    slot: Slot,
}
impl StartupLoad {
    #[must_use]
    pub fn deferred() -> Self {
        Self {
            phase: Phase::Owed,
            ..Self::default()
        }
    }
    #[must_use]
    pub const fn pending(&self) -> bool {
        !matches!(self.phase, Phase::Loaded)
    }
}
pub fn start(state: &mut State, waker: Waker) {
    if state.startup_load.phase != Phase::Owed {
        return;
    }
    state.startup_load.phase = Phase::Reading;
    let collection = state.options.paths.collection.clone();
    let now = now_secs();
    let slot = Arc::clone(&state.startup_load.slot);
    let spawned = thread::Builder::new()
        .name(String::from("ranki-startup"))
        .spawn(move || {
            let store = launch_store(&collection);
            let result = read(&store, now);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            waker();
        });
    if spawned.is_err() {
        read_now(state);
    }
}
fn launch_store(collection: &Path) -> ReopeningCollection {
    ReopeningCollection::creating(collection)
}
fn read_now(state: &mut State) {
    let now = now_secs();
    let store = launch_store(&state.options.paths.collection);
    let result = read(&store, now);
    adopt(state, result);
}
pub fn poll(state: &mut State) -> bool {
    if !state.startup_load.pending() {
        return false;
    }
    let received = state
        .startup_load
        .slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(result) = received else {
        return false;
    };
    adopt(state, result);
    true
}
fn read(store: &dyn Store, now: i64) -> Result<Load, String> {
    let modified = store
        .collection_modified()
        .map_err(|error| error.to_string())?;
    let decks = store.decks().map_err(|error| error.to_string())?;
    let models = store.models().map_err(|error| error.to_string())?;
    let counts = decks::Counts::read(store, &decks, now);
    Ok(Load {
        decks,
        models,
        counts,
        modified,
    })
}
fn adopt(state: &mut State, result: Result<Load, String>) {
    state.startup_load.phase = Phase::Loaded;
    match result {
        Ok(load) if load.modified != current_stamp(state) => {
            state.reload_collection();
            decks::refresh(state);
        }
        Ok(load) => {
            state.decks = load.decks;
            state.models = load.models;
            state.collection_modified = load.modified;
            state.collection_checked_at = state.clock + 1.0;
            decks::apply(state, load.counts);
            state.statistics.mark_stale();
            state.browse.mark_stale();
            state.settings.loaded = false;
        }
        Err(error) => state.toast(ToastKind::Error, error),
    }
}

const UI_WRITE_DELAY: f64 = 0.5;
const CLOCK_SLACK: f64 = 1e-6;
impl State {
    pub fn persist_if_changed(&mut self) -> Option<f64> {
        self.remember_window_state();
        let due = self
            .pending_ui_write
            .as_ref()
            .is_some_and(|(due, _)| self.clock + CLOCK_SLACK >= *due);
        if self.options == self.last_saved {
            self.pending_ui_write = None;
            self.save_retry = None;
            return None;
        }
        if let Some(at) = self.save_retry
            && self.clock + CLOCK_SLACK < at
        {
            return Some(at);
        }
        if settings_changed(&mut self.options, &mut self.last_saved) || due {
            self.save_captured();
            return self.pending_ui_write.as_ref().map(|(due, _)| *due);
        }
        let seen = self
            .pending_ui_write
            .as_ref()
            .is_some_and(|(_, seen)| *seen == self.options.ui_state);
        if !seen {
            self.pending_ui_write = Some((
                self.clock + UI_WRITE_DELAY,
                self.options.ui_state.clone(),
            ));
        }
        self.pending_ui_write.as_ref().map(|(due, _)| *due)
    }
    pub fn save_now(&mut self) -> Result<(), String> {
        self.remember_window_state();
        self.write()
    }
    pub fn persist_ui(&mut self) {
        self.remember_window_state();
        if self.options != self.last_saved {
            self.save_captured();
        }
    }
    const fn remember_window_state(&mut self) {
        if let Some(deck) = self.add.deck_id {
            self.options.ui_state.add_card_deck = Some(deck);
        }
    }
    fn save_captured(&mut self) {
        if let Err(error) = self.write() {
            eprintln!("ranki: cannot save settings: {error}");
            self.save_retry = Some(self.clock + UI_WRITE_DELAY);
            self.pending_ui_write = Some((
                self.clock + UI_WRITE_DELAY,
                self.options.ui_state.clone(),
            ));
        }
    }
    pub fn save_toast(&mut self, prefix: &str) {
        let Err(error) = self.save_now() else {
            return;
        };
        let text = if prefix.is_empty() {
            error
        } else {
            format!("{prefix}: {error}")
        };
        self.toast(ToastKind::Error, text);
    }
    fn write(&mut self) -> Result<(), String> {
        (self.save_settings)(&self.options)?;
        self.last_saved.clone_from(&self.options);
        self.pending_ui_write = None;
        self.save_retry = None;
        Ok(())
    }
}
fn settings_changed(live: &mut Options, saved: &mut Options) -> bool {
    let live_ui = mem::take(&mut live.ui_state);
    let saved_ui = mem::take(&mut saved.ui_state);
    let changed = *live != *saved;
    live.ui_state = live_ui;
    saved.ui_state = saved_ui;
    changed
}

pub fn dispatch(state: &mut State, action: &UiAction, tx: &mut Tx) {
    if state.sync.conflict.is_some() {
        return;
    }
    match action {
        UiAction::SetAside(_) | UiAction::Undo
            if state.view == View::Browse =>
        {
            browse::handle(state, action, tx);
        }
        UiAction::Space | UiAction::StudySelectedDeck
            if state.view == View::Decks =>
        {
            decks::handle(state, action, tx);
        }
        UiAction::StudySelectedDeck => {}
        UiAction::Reveal
        | UiAction::Space
        | UiAction::Grade(_)
        | UiAction::SetAside(_)
        | UiAction::Retry
        | UiAction::Undo
        | UiAction::StudyAgain
        | UiAction::StudyAhead
        | UiAction::EndSession
        | UiAction::EditCard
        | UiAction::NextDeck => review::handle(state, action, tx),
        UiAction::CreateDeck | UiAction::StartStudy => {
            decks::handle(state, action, tx);
        }
        UiAction::FocusSearch => focus_search(state, tx),
        UiAction::ClearBrowseSearch
        | UiAction::BrowseUp
        | UiAction::BrowseDown => {
            browse::handle(state, action, tx);
        }
        UiAction::SaveNote | UiAction::CancelAdd => {
            add_card::handle(state, action, tx);
        }
        UiAction::RetryStatistics | UiAction::SetStatsRange(_) => {
            statistics::handle(state, action, tx);
        }
        UiAction::SyncNow | UiAction::ToggleAutoSync => {
            sync::handle(state, action, tx);
        }
        UiAction::OpenDecks => state.goto(View::Decks, tx),
        UiAction::OpenBrowse => state.goto(View::Browse, tx),
        UiAction::OpenAdd => state.goto(View::AddCard, tx),
        UiAction::OpenSettings => state.goto(View::Settings, tx),
        UiAction::OpenNoteTypes => state.goto(View::NoteTypes, tx),
        UiAction::OpenTags => state.goto(View::Tags, tx),
        UiAction::OpenStatistics => {
            state.statistics.heatmap_aligned_width = 0.0;
            state.goto(View::Statistics, tx);
        }
        UiAction::SetTheme(choice) => apply_theme(state, *choice, tx),
        UiAction::SetAmoled(amoled) => {
            apply_amoled(state, *amoled, tx);
        }
        UiAction::SetReduceMotion(motion) => {
            state.options.reduce_motion = *motion;
            state.save_toast("");
        }
        UiAction::SetMathSyntax(syntax) => {
            state.options.math_syntax = *syntax;
            save_math_syntax(state);
        }
        UiAction::ToggleHelp => toggle_help(state),
        UiAction::Confirm => nav::confirm(state, tx),
        UiAction::CancelDialog => {
            state.confirmation = None;
            nav::close_help(state);
        }
    }
}
fn apply_theme(state: &mut State, choice: crate::ThemeChoice, tx: &mut Tx) {
    state.options.theme = choice;
    state.land_theme_change(tx);
    state.save_toast("");
}
fn apply_amoled(state: &mut State, amoled: bool, tx: &mut Tx) {
    state.options.amoled = amoled;
    state.land_theme_change(tx);
    state.save_toast("");
}
fn save_math_syntax(state: &mut State) {
    if let Err(error) = (state.save_settings)(&state.options) {
        state.toast(ToastKind::Error, error);
    }
}
fn toggle_help(state: &mut State) {
    if state.help_open() {
        nav::close_help(state);
    } else {
        state.set_help_open(true);
    }
}
fn focus_search(state: &State, tx: &mut Tx) {
    let key = match state.view {
        View::Decks => "decks-search",
        View::Browse => "browse-search",
        View::Tags => "tags-search",
        View::Review
        | View::AddCard
        | View::Settings
        | View::Statistics
        | View::NoteTypes => return,
    };
    tx.focus(key, true);
}

#[must_use]
pub(crate) fn nav_width(nav: &nav::State, state: &State) -> f32 {
    let width = theme::nav_width(
        nav.width
            .or(state.options.ui_state.nav_width)
            .unwrap_or(theme::NAV_WIDTH),
    );
    theme::visible_nav_width(state.width, width)
}

pub fn item(label: impl Into<String>, icon: &'static Icon) -> kit::MenuItem {
    kit::MenuItem::new(label).icon(icon)
}
pub type MenuHandler = Box<dyn Fn(&mut State, &mut Tx)>;
pub struct ToggleItem {
    pub label: String,
    pub key: &'static str,
    pub icon: &'static Icon,
    pub handler: MenuHandler,
}
#[must_use]
pub fn toggle_item(spec: ToggleItem) -> kit::MenuItem {
    let label = spec.label;
    let key = spec.key;
    let icon = spec.icon;
    let handler = spec.handler;
    item(label, icon).key(key).on_select_tx(
        move |state: &mut State, tx: &mut Tx| {
            state.browse.close_menu();
            handler(state, tx);
        },
    )
}

pub mod menu {
    pub use crate::{ToggleItem, item, toggle_item};
}

pub fn help_capture(state: &mut State, event: &KeyEvent) -> bool {
    let Some(listening) = state.nav.help.capture.clone() else {
        return false;
    };
    if listening.typed {
        return false;
    }
    let action = listening.action;
    if matches!(event.key, Key::Escape) {
        state.nav.help.capture = None;
        return true;
    }
    if matches!(event.key, Key::Tab) {
        state.nav.help.capture = None;
        return false;
    }
    let plain = !event.mods.cmd
        && !event.mods.ctrl
        && !event.mods.alt
        && !event.mods.shift;
    if plain && matches!(event.key, Key::Backspace | Key::Delete) {
        keymap::set_key(state, action, "");
        state.nav.help.capture = None;
        return true;
    }
    let Some(sequence) = keymap::sequence(event) else {
        return true;
    };
    if let Some(refusal) = keymap::bind(state, action, &sequence) {
        state.nav.help.capture = Some(keymap::Capture {
            action,
            refusal: Some(refusal),
            typed: false,
        });
        return true;
    }
    state.nav.help.capture = None;
    true
}

pub fn help_submit_typed(state: &mut State, action: keymap::Action) {
    let typed = state.nav.help.draft.text.trim().to_owned();
    if typed.is_empty() {
        keymap::set_key(state, action, "");
        state.nav.help.capture = None;
        return;
    }
    if let Some(refusal) = keymap::bind(state, action, &typed) {
        state.nav.help.capture = Some(keymap::Capture {
            action,
            refusal: Some(refusal),
            typed: true,
        });
    } else {
        state.nav.help.capture = None;
        state.nav.help.draft = rune::TextEdit::new(String::new());
    }
}

pub fn help_listen(state: &mut State, action: keymap::Action, typed: bool) {
    state.nav.help.draft = rune::TextEdit::new(String::new());
    state.nav.help.capture = (state.nav.help.capture.is_none()
        || state
            .nav
            .help
            .capture
            .as_ref()
            .map(|listening| listening.action)
            != Some(action))
    .then_some(keymap::Capture {
        action,
        refusal: None,
        typed,
    });
}

impl State {
    pub(crate) const fn nav_more_open(&self) -> bool {
        self.nav.more_open
    }
}

pub type RetryCards = (Vec<Card>, Vec<Card>);
#[derive(Default)]
pub struct Outcome {
    pub cards: Vec<Id>,
    pub restored: Vec<Card>,
    pub notes: Vec<Id>,
    pub before: Vec<Card>,
    pub tags: Vec<(Id, Vec<String>)>,
    pub removed: Option<RemovedCards>,
    pub pruned: Vec<ranki_format::PrunedMedia>,
    pub undo_landed: bool,
    pub reshaped: bool,
    pub log: Option<(Id, Id)>,
    pub select_deck: Option<Id>,
    pub select_model: Option<Id>,
    pub model_from: Option<NoteModel>,
    pub study: Option<(Id, u64)>,
    pub saved: Option<Id>,
    pub saved_draft: Option<SavedDraft>,
    pub reschedule: Option<Id>,
    pub undo_back: Option<UndoBack>,
    pub grade_failed: Option<FailedGrade>,
    pub error: Option<StoreError>,
    pub failed: Option<&'static str>,
    pub after: AfterWrite,
    pub retry: Option<RetryCards>,
    pub toast: Option<(ToastKind, String)>,
}
impl Outcome {
    #[must_use]
    pub fn failed(error: StoreError, failed: &'static str) -> Self {
        Self {
            error: Some(error),
            failed: Some(failed),
            ..Self::default()
        }
    }
    #[must_use]
    pub fn toast(kind: ToastKind, message: String) -> Self {
        Self {
            toast: Some((kind, message)),
            ..Self::default()
        }
    }
}
pub enum UndoBack {
    Grade {
        card: Card,
        revlog_id: Id,
        rating: Rating,
        spent: f64,
        generation: u64,
    },
    SetAside {
        card: Card,
        spent: f64,
        generation: u64,
    },
}
pub struct FailedGrade {
    pub generation: u64,
    pub card: Card,
    pub rating: Rating,
    pub spent: f64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AfterWrite {
    #[default]
    Collection,
    Decks,
    Tags,
    NoteTypes,
    Session,
}
pub type Job = Box<dyn FnOnce(&mut dyn Store) -> Outcome + Send>;
pub struct Queue {
    mode: Mode,
}
enum Mode {
    Inline,
    Threaded(Threaded),
}
struct Threaded {
    path: PathBuf,
    shared: Arc<Shared>,
    jobs: Option<Sender<Job>>,
}
#[derive(Default)]
struct Shared {
    done: Mutex<VecDeque<Outcome>>,
    pending: AtomicUsize,
}
impl Default for Queue {
    fn default() -> Self {
        Self::inline()
    }
}
impl Queue {
    #[must_use]
    pub const fn inline() -> Self {
        Self { mode: Mode::Inline }
    }
    #[must_use]
    pub fn background(path: &Path) -> Self {
        Self {
            mode: Mode::Threaded(Threaded {
                path: path.to_path_buf(),
                shared: Arc::default(),
                jobs: None,
            }),
        }
    }
    pub fn submit(
        &mut self,
        store: &mut dyn Store,
        job: Job,
    ) -> Option<Outcome> {
        let Mode::Threaded(threaded) = &mut self.mode else {
            return Some(job(store));
        };
        match threaded.send(job) {
            Ok(()) => None,
            Err(error) => Some(Outcome {
                error: Some(error),
                ..Outcome::default()
            }),
        }
    }
    pub fn poll(&self) -> Option<Outcome> {
        let Mode::Threaded(threaded) = &self.mode else {
            return None;
        };
        let mut done = threaded
            .shared
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let outcome = done.pop_front()?;
        threaded.shared.pending.fetch_sub(1, Ordering::SeqCst);
        Some(outcome)
    }
    #[must_use]
    pub fn pending(&self) -> usize {
        match &self.mode {
            Mode::Inline => 0,
            Mode::Threaded(threaded) => {
                threaded.shared.pending.load(Ordering::SeqCst)
            }
        }
    }
}
impl Threaded {
    fn send(&mut self, job: Job) -> Result<(), StoreError> {
        if self.jobs.is_none() {
            let jobs = self
                .start()
                .ok_or_else(|| stopped("cannot start the write worker"))?;
            self.jobs = Some(jobs);
        }
        let jobs = self
            .jobs
            .as_ref()
            .ok_or_else(|| stopped("the write worker stopped"))?;
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        jobs.send(job).map_err(|_| {
            self.shared.pending.fetch_sub(1, Ordering::SeqCst);
            stopped("the write worker stopped")
        })
    }
    fn start(&self) -> Option<Sender<Job>> {
        let (jobs, work) = mpsc::channel::<Job>();
        let store = ReopeningCollection::new(&self.path);
        let shared = Arc::clone(&self.shared);
        thread::Builder::new()
            .name(String::from("ranki-write"))
            .spawn(move || run_write_worker(store, &work, &shared))
            .ok()
            .map(|_| jobs)
    }
}
fn stopped(reason: &str) -> StoreError {
    StoreError::Backend(String::from(reason))
}
fn run_write_worker(
    mut store: ReopeningCollection,
    jobs: &Receiver<Job>,
    shared: &Shared,
) {
    for job in jobs {
        let _ = store.begin_session();
        let outcome = catch_unwind(AssertUnwindSafe(|| job(&mut store)))
            .unwrap_or_else(|_| Outcome {
                error: Some(StoreError::Backend(String::from(
                    "the write stopped unexpectedly",
                ))),
                ..Outcome::default()
            });
        store.end_session();
        shared
            .done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(outcome);
    }
}

pub fn queue_write<F>(state: &mut State, job: F) -> Option<(Id, u64)>
where
    F: FnOnce(&mut dyn Store) -> Outcome + Send + 'static,
{
    let outcome = state
        .browse
        .queue
        .submit(&mut *state.store, Box::new(job))?;
    let study = outcome.study;
    let kind = outcome.after;
    browse::finish_write(state, outcome);
    browse::refresh_writes(state, kind);
    study
}

impl State {
    pub(crate) fn browse_refresh(&mut self) {
        browse::refresh(self);
    }

    pub(crate) fn browse_mark_stale(&mut self) {
        self.browse.mark_stale();
    }

    pub(crate) fn set_browse_search(&mut self, query: &str) {
        self.browse.search = TextEdit::new(query.to_owned());
    }

    pub(crate) fn browse_clear_undo(&mut self) {
        self.browse.clear_undo();
    }

    pub(crate) fn browse_writes_pending(&self) -> bool {
        self.browse.queue.pending() > 0
    }

    pub(crate) fn rename_browse_expanded(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let mut renamed = HashSet::with_capacity(self.browse.expanded.len());
        for path in self.browse.expanded.drain() {
            let _ = renamed.insert(rename_path(path, old, new));
        }
        self.browse.expanded = renamed;
    }
}

pub(crate) fn sync_now(state: &mut State, tx: &mut Tx) {
    sync::handle(state, &UiAction::SyncNow, tx);
}

pub(crate) fn review_refresh_offer(state: &mut State) {
    let offered = study_ahead::offer(state);
    state.review.study_ahead = offered;
}

pub(crate) fn sync_view(state: &State, cx: &mut Cx<State>) -> El {
    sync::view(state, cx)
}

pub(crate) fn exam_local_day(now_secs: i64) -> i64 {
    exam::local_day(now_secs)
}

pub(crate) fn exam_date_label(day: i64) -> String {
    exam::date_label(day)
}

pub(crate) fn exam_cram_allowed(
    plan: &ranki_model::ExamPlan,
    today: i64,
) -> bool {
    exam::cram_allowed(plan, today)
}

impl State {
    pub fn edit_note(&mut self, card_id: Id, note_id: Id) -> bool {
        add_card::load_note(self, card_id, note_id)
    }

    pub(crate) fn resume_review(&mut self, note: Id, tx: &mut Tx) {
        review::resume(self, note, tx);
    }

    pub(crate) fn end_add_session(&mut self) {
        add_card::end_session(self);
    }

    pub(crate) const fn add_editing_note(&self) -> Option<Id> {
        self.add.editing_note()
    }

    pub(crate) fn reset_add_draft(&mut self) {
        add_card::reset_draft(self);
    }

    pub(crate) const fn exam_open(&self) -> bool {
        self.exam.deck.is_some()
    }

    pub(crate) const fn study_ahead_open(&self) -> bool {
        self.study_ahead.is_open()
    }

    pub(crate) fn review_space_settled(&self) -> bool {
        review::space_settled(self)
    }

    pub(crate) fn review_start(&mut self, id: Option<Id>, tx: &mut Tx) {
        review::start(self, id, tx);
    }

    pub(crate) const fn review_generation(&self) -> u64 {
        self.review.generation
    }

    pub(crate) const fn review_scope_all(&self) -> bool {
        self.review.scope_all()
    }

    pub(crate) fn decks_mark_stale(&mut self) {
        self.decks_ui.mark_stale();
    }

    pub(crate) fn open_exam(&mut self, deck: Id) {
        exam::open(self, deck);
    }

    pub(crate) fn start_exam_cram(&mut self, deck: Id) {
        exam::start_cram(self, deck);
    }

    pub(crate) fn exam_chip_label(&self, path: &str) -> Option<String> {
        exam::chip_label(self, path)
    }

    pub(crate) fn exam_status_for(&self, path: &str) -> Option<ExamStatus> {
        successors(Some(path), |name| {
            name.rsplit_once("::").map(|(parent, _)| parent)
        })
        .find_map(|name| {
            self.decks_ui
                .exam
                .iter()
                .find(|status| self.deck_exam_matches(status, name))
                .cloned()
        })
    }

    fn deck_exam_matches(&self, status: &ExamStatus, name: &str) -> bool {
        self.decks
            .iter()
            .any(|deck| deck.id == status.plan.deck && deck.name == name)
    }

    pub(crate) const fn close_exam(&mut self) {
        exam::close(self);
    }

    pub(crate) fn close_study_ahead(&mut self) {
        study_ahead::close(self);
    }

    pub(crate) const fn sync_auto_ready(&self) -> bool {
        !self.sync.auto_disabled() && self.sync.signed_in()
    }
}

fn rename_path(path: String, old: &str, new: &str) -> String {
    if path == old {
        return new.to_owned();
    }
    let prefix = format!("{old}::");
    if let Some(rest) = path.strip_prefix(&prefix) {
        return format!("{new}::{rest}");
    }
    path
}
