//! Keyboard shortcuts: the actions the sheet lists, the key each one uses,
//! and how a key event binds to an action.

use ranki_model::{Rating, Shortcuts};
use rune::{Key, KeyEvent, Mods};

use super::{SetAside, State, UiAction, View};

/// One shortcut the sheet lists and can rebind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ShowAnswer,
    Again,
    Hard,
    Good,
    Easy,
    Suspend,
    Bury,
    FlipCard,
    StudyAgain,
    NextDeck,
    EditCard,
    EndSession,
    Browse,
    AddCard,
    Decks,
    NoteTypes,
    Tags,
    Statistics,
    Settings,
    Reload,
    Undo,
    Shortcuts,
    SaveNote,
}

/// The section a shortcut belongs to, for the sheet's headings. A key is
/// unique across every section, so the section is presentation only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Review,
    Navigation,
    AddCard,
}

impl Group {
    /// Every group, in the order the sheet lists them.
    pub const ALL: [Self; 3] = [Self::Review, Self::Navigation, Self::AddCard];

    /// Its stable name, for the sheet's element keys.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Navigation => "navigation",
            Self::AddCard => "add_card",
        }
    }

    /// The heading above the group.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Review => "Review",
            Self::Navigation => "Navigation",
            Self::AddCard => "Add card",
        }
    }
}

impl Action {
    /// Every rebindable action, in matching and display order.
    pub const ALL: [Self; 23] = [
        Self::ShowAnswer,
        Self::Again,
        Self::Hard,
        Self::Good,
        Self::Easy,
        Self::Suspend,
        Self::Bury,
        Self::FlipCard,
        Self::StudyAgain,
        Self::NextDeck,
        Self::EditCard,
        Self::EndSession,
        Self::Browse,
        Self::AddCard,
        Self::Decks,
        Self::NoteTypes,
        Self::Tags,
        Self::Statistics,
        Self::Settings,
        Self::Reload,
        Self::Undo,
        Self::Shortcuts,
        Self::SaveNote,
    ];

    /// Its stable name in `[shortcuts]`.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ShowAnswer => "show_answer",
            Self::Again => "again",
            Self::Hard => "hard",
            Self::Good => "good",
            Self::Easy => "easy",
            Self::Suspend => "suspend",
            Self::Bury => "bury",
            Self::FlipCard => "flip_card",
            Self::StudyAgain => "study_again",
            Self::NextDeck => "next_deck",
            Self::EditCard => "edit_card",
            Self::EndSession => "end_session",
            Self::Browse => "browse",
            Self::AddCard => "add_card",
            Self::Decks => "decks",
            Self::NoteTypes => "note_types",
            Self::Tags => "tags",
            Self::Statistics => "statistics",
            Self::Settings => "settings",
            Self::Reload => "reload",
            Self::Undo => "undo",
            Self::Shortcuts => "shortcuts",
            Self::SaveNote => "save_note",
        }
    }

    /// The row's name in the sheet.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ShowAnswer => "Show answer / Good",
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
            Self::Easy => "Easy",
            Self::Suspend => "Suspend card",
            Self::Bury => "Bury card",
            Self::FlipCard => "Flip card",
            Self::StudyAgain => "Study again",
            Self::NextDeck => "Next deck",
            Self::EditCard => "Edit card",
            Self::EndSession => "End session",
            Self::Browse => "Browse",
            Self::AddCard => "Add card",
            Self::Decks => "Decks",
            Self::NoteTypes => "Note types",
            Self::Tags => "Tags",
            Self::Statistics => "Statistics",
            Self::Settings => "Settings",
            Self::Reload => "Reload collection",
            Self::Undo => "Undo last action",
            Self::Shortcuts => "Shortcuts",
            Self::SaveNote => "Save note",
        }
    }

    /// The key it uses until the collection owner changes it.
    #[must_use]
    pub const fn default_key(self) -> &'static str {
        match self {
            Self::ShowAnswer => "space",
            Self::Again => "1",
            Self::Hard => "2",
            Self::Good => "3",
            Self::Easy => "4",
            Self::Suspend => "@",
            Self::Bury => "-",
            Self::FlipCard => "r",
            Self::StudyAgain => "s",
            Self::NextDeck => "n",
            Self::EditCard => "e",
            Self::EndSession => "escape",
            Self::Browse => "b",
            Self::AddCard => "a",
            Self::Decks => "d",
            Self::NoteTypes => "shift+n",
            Self::Tags => "g",
            Self::Statistics => "t",
            Self::Settings => ",",
            Self::Reload => "f5",
            Self::Undo => "ctrl+z",
            Self::Shortcuts => "?",
            Self::SaveNote => "ctrl+enter",
        }
    }

    /// The section it sits in.
    #[must_use]
    pub const fn group(self) -> Group {
        match self {
            Self::ShowAnswer
            | Self::Again
            | Self::Hard
            | Self::Good
            | Self::Easy
            | Self::Suspend
            | Self::Bury
            | Self::FlipCard
            | Self::StudyAgain
            | Self::NextDeck
            | Self::EditCard
            | Self::EndSession => Group::Review,
            Self::SaveNote => Group::AddCard,
            Self::Browse
            | Self::AddCard
            | Self::Decks
            | Self::NoteTypes
            | Self::Tags
            | Self::Statistics
            | Self::Settings
            | Self::Reload
            | Self::Undo
            | Self::Shortcuts => Group::Navigation,
        }
    }

    /// The action that grades a rating.
    #[must_use]
    pub const fn for_rating(rating: Rating) -> Self {
        match rating {
            Rating::Again => Self::Again,
            Rating::Hard => Self::Hard,
            Rating::Good => Self::Good,
            Rating::Easy => Self::Easy,
        }
    }

    /// Whether the shortcut does anything on `view`.
    #[must_use]
    pub const fn applies(self, view: View) -> bool {
        let review = matches!(view, View::Review);
        let adding = matches!(view, View::AddCard);
        match self {
            // Space starts the focused deck on the decks screen too.
            Self::ShowAnswer => review || matches!(view, View::Decks),
            Self::Suspend | Self::Bury => {
                review || matches!(view, View::Browse)
            }
            Self::Again
            | Self::Hard
            | Self::Good
            | Self::Easy
            | Self::FlipCard
            | Self::StudyAgain
            | Self::NextDeck
            | Self::EditCard
            | Self::EndSession => review,
            Self::SaveNote => adding,
            Self::Browse | Self::AddCard | Self::Decks => !adding,
            Self::NoteTypes | Self::Tags => !adding && !review,
            Self::Statistics
            | Self::Settings
            | Self::Reload
            | Self::Undo
            | Self::Shortcuts => true,
        }
    }

    /// The action this shortcut raises.
    #[must_use]
    pub const fn ui_action(self) -> UiAction {
        match self {
            Self::ShowAnswer => UiAction::Space,
            Self::Suspend => UiAction::SetAside(SetAside::Suspend),
            Self::Bury => UiAction::SetAside(SetAside::Bury),
            Self::FlipCard => UiAction::Retry,
            Self::StudyAgain => UiAction::StudyAgain,
            Self::NextDeck => UiAction::NextDeck,
            Self::EditCard => UiAction::EditCard,
            Self::EndSession => UiAction::EndSession,
            Self::Browse => UiAction::OpenBrowse,
            Self::AddCard => UiAction::OpenAdd,
            Self::Decks => UiAction::OpenDecks,
            Self::NoteTypes => UiAction::OpenNoteTypes,
            Self::Tags => UiAction::OpenTags,
            Self::Statistics => UiAction::OpenStatistics,
            Self::Settings => UiAction::OpenSettings,
            Self::Reload => UiAction::Reload,
            Self::Undo => UiAction::Undo,
            Self::Shortcuts => UiAction::ToggleHelp,
            Self::SaveNote => UiAction::SaveNote,
            Self::Again => UiAction::Grade(Rating::Again),
            Self::Hard => UiAction::Grade(Rating::Hard),
            Self::Good => UiAction::Grade(Rating::Good),
            Self::Easy => UiAction::Grade(Rating::Easy),
        }
    }
}

/// The key one action uses, its override or its default.
#[must_use]
pub fn key(shortcuts: &Shortcuts, action: Action) -> &str {
    shortcuts
        .get(action.id())
        .unwrap_or_else(|| action.default_key())
}

/// The key label a control shows for an action, empty when it is off.
#[must_use]
pub fn hint(state: &State, action: Action) -> String {
    display(key(&state.options.shortcuts, action))
}

/// The action a key event raises, if the view offers one.
#[must_use]
pub fn action_for(state: &State, event: &KeyEvent) -> Option<Action> {
    Action::ALL.into_iter().find(|action| {
        action.applies(state.view)
            && matches(key(&state.options.shortcuts, *action), event)
    })
}

/// Whether another action already uses `sequence`.
#[must_use]
pub fn holder(state: &State, action: Action, sequence: &str) -> Option<Action> {
    Action::ALL.into_iter().find(|other| {
        *other != action
            && overlaps(key(&state.options.shortcuts, *other), sequence)
    })
}

/// Whether one key event could raise both bindings. A bare symbol matches
/// whatever produced it, Shift+2 or AltGr+Q, so it overlaps the same symbol
/// with any modifiers.
#[must_use]
pub fn overlaps(left: &str, right: &str) -> bool {
    let Some((left_mods, left_key)) = split_sequence(left) else {
        return false;
    };
    let Some((right_mods, right_key)) = split_sequence(right) else {
        return false;
    };
    if (left_mods.cmd || left_mods.ctrl) != (right_mods.cmd || right_mods.ctrl)
    {
        return false;
    }
    if canonical_key(left_key) != canonical_key(right_key) {
        return false;
    }
    let symbol = |key: &str| {
        key.chars().count() == 1
            && key
                .chars()
                .next()
                .is_some_and(|ch| !ch.is_ascii_alphanumeric())
    };
    if symbol(left_key) && symbol(right_key) {
        let left_bare = !left_mods.shift && !left_mods.alt;
        let right_bare = !right_mods.shift && !right_mods.alt;
        return left_bare
            || right_bare
            || (left_mods.shift == right_mods.shift
                && left_mods.alt == right_mods.alt);
    }
    left_mods.shift == right_mods.shift && left_mods.alt == right_mods.alt
}

/// Saves a shortcut, unless it is already its default. Returns whether the
/// sequence fit the stored limit.
pub fn set_key(state: &mut State, action: Action, sequence: &str) -> bool {
    if sequence == action.default_key() {
        state.options.shortcuts.remove(action.id());
    } else if !state.options.shortcuts.insert(action.id(), sequence) {
        return false;
    }
    save(state);
    true
}

/// Returns one shortcut to its default key, unless another action has taken
/// that default since this one was bound elsewhere.
pub fn reset(state: &mut State, action: Action) {
    let default = action.default_key();
    if let Some(taken) = holder(state, action, default) {
        state.toast(
            super::ToastKind::Error,
            format!("{} is used by {}", display(default), taken.label()),
        );
        return;
    }
    state.options.shortcuts.remove(action.id());
    save(state);
}

/// Returns every shortcut to its default key.
pub fn restore_defaults(state: &mut State) {
    state.options.shortcuts.clear();
    save(state);
}

fn save(state: &mut State) {
    if let Err(error) = state.save_now() {
        state.toast(
            super::ToastKind::Error,
            format!("Could not save shortcuts: {error}"),
        );
    }
}

/// How long a refused row holds its nudge before it returns.
pub const REJECTED_NUDGE_SECS: f64 = 0.25;

/// A row listening for its new key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub action: Action,
    /// Why the last key did not bind, if it did not.
    pub refusal: Option<Refusal>,
    /// A touch device types the sequence into a field instead of pressing it.
    pub typed: bool,
}

/// Why a listening row kept listening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another action already uses the key.
    Held { sequence: String, holder: Action },
    /// The action needs a modifier so typing stays in a text field.
    NeedsModifier(String),
    /// The sequence is longer than a stored binding may be.
    TooLong(String),
    /// The typed text is not one key with optional modifiers.
    NotAKey(String),
    /// A shifted symbol names the character it types, not the key it is on.
    ShiftedSymbol(String),
    /// The app takes this key before any shortcut can see it.
    Reserved {
        sequence: String,
        reason: &'static str,
    },
}

impl Refusal {
    /// What the row says beside the refused key.
    #[must_use]
    pub fn reason(&self) -> String {
        match self {
            Self::Held { holder, .. } => format!("Used by {}", holder.label()),
            Self::NeedsModifier(_) => String::from("Needs Ctrl or Alt"),
            Self::TooLong(_) => String::from("Too long"),
            Self::NotAKey(_) => String::from("Use one key"),
            Self::ShiftedSymbol(_) => String::from("Type the symbol itself"),
            Self::Reserved { reason, .. } => String::from(*reason),
        }
    }

    /// The refused key itself.
    #[must_use]
    pub fn sequence(&self) -> &str {
        match self {
            Self::Held { sequence, .. }
            | Self::NeedsModifier(sequence)
            | Self::TooLong(sequence)
            | Self::NotAKey(sequence)
            | Self::ShiftedSymbol(sequence)
            | Self::Reserved { sequence, .. } => sequence,
        }
    }
}

/// Handles a key while a row listens. Returns whether the key was consumed.
pub fn capture(state: &mut State, event: &KeyEvent) -> bool {
    let Some(listening) = state.nav.help_capture.clone() else {
        return false;
    };
    // A typed sequence arrives through the row's field, not as a key event.
    if listening.typed {
        return false;
    }
    let action = listening.action;
    if matches!(event.key, Key::Escape) {
        state.nav.help_capture = None;
        return true;
    }
    // Tab gives the keyboard back, so it still moves focus.
    if matches!(event.key, Key::Tab) {
        state.nav.help_capture = None;
        return false;
    }
    let plain = !event.mods.cmd
        && !event.mods.ctrl
        && !event.mods.alt
        && !event.mods.shift;
    if plain && matches!(event.key, Key::Backspace | Key::Delete) {
        set_key(state, action, "");
        state.nav.help_capture = None;
        return true;
    }
    let Some(sequence) = sequence(event) else {
        return true;
    };
    if let Some(refusal) = bind(state, action, &sequence) {
        return refuse(state, action, false, refusal);
    }
    state.nav.help_capture = None;
    true
}

/// Binds one written sequence, reporting why it was refused.
pub fn bind(state: &mut State, action: Action, text: &str) -> Option<Refusal> {
    let typed = text.trim();
    let Some((mods, key)) = split_sequence(typed) else {
        return Some(Refusal::NotAKey(typed.to_owned()));
    };
    if !is_key(typed) {
        return Some(Refusal::NotAKey(typed.to_owned()));
    }
    // A shifted digit already names the symbol it types: "@", not "shift+2".
    if mods.shift && key.chars().count() == 1 {
        let shifted = key
            .chars()
            .next()
            .is_some_and(|ch| !ch.is_ascii_alphabetic());
        if shifted {
            return Some(Refusal::ShiftedSymbol(typed.to_owned()));
        }
    }
    let sequence = canonical(typed)?;
    if key.eq_ignore_ascii_case("tab") {
        return Some(Refusal::Reserved {
            sequence,
            reason: "Tab moves focus",
        });
    }
    if sequence == "enter" {
        return Some(Refusal::Reserved {
            sequence,
            reason: "Enter shows the answer",
        });
    }
    // Save note runs before a focused field edits keys, so a bare letter
    // would make that letter impossible to type, and Escape cancels the edit.
    if action == Action::SaveNote {
        if !(mods.cmd || mods.ctrl || mods.alt) {
            return Some(Refusal::NeedsModifier(sequence));
        }
        if key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc")
        {
            return Some(Refusal::Reserved {
                sequence,
                reason: "Esc cancels the edit",
            });
        }
    }
    if let Some(holder) = holder(state, action, &sequence) {
        return Some(Refusal::Held { sequence, holder });
    }
    if !set_key(state, action, &sequence) {
        return Some(Refusal::TooLong(sequence));
    }
    None
}

/// Binds the sequence a touch device typed into the row's field.
pub fn submit_typed(state: &mut State, action: Action) {
    let typed = state.nav.help_draft.text.trim().to_owned();
    if typed.is_empty() {
        set_key(state, action, "");
        state.nav.help_capture = None;
        return;
    }
    if let Some(refusal) = bind(state, action, &typed) {
        state.nav.help_capture = Some(Capture {
            action,
            refusal: Some(refusal),
            typed: true,
        });
    } else {
        state.nav.help_capture = None;
        state.nav.help_draft = rune::TextEdit::new(String::new());
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "a refusal knows its action, its mode, and why it was refused"
)]
fn refuse(
    state: &mut State,
    action: Action,
    typed: bool,
    refusal: Refusal,
) -> bool {
    state.nav.help_refused_at = Some(state.clock);
    state.nav.help_capture = Some(Capture {
        action,
        refusal: Some(refusal),
        typed,
    });
    true
}

/// Starts or stops listening for a row's new key. A touch device types the
/// sequence instead, because it has no key to press.
pub fn listen(state: &mut State, action: Action, typed: bool) {
    state.nav.help_draft = rune::TextEdit::new(String::new());
    state.nav.help_refused_at = None;
    state.nav.help_capture = (state.nav.help_capture.is_none()
        || state
            .nav
            .help_capture
            .as_ref()
            .map(|listening| listening.action)
            != Some(action))
    .then_some(Capture {
        action,
        refusal: None,
        typed,
    });
}

/// The `QKeySequence` one key event binds, e.g. `ctrl+shift+k` or `escape`.
#[must_use]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "a key the sheet cannot name cannot be bound either"
)]
fn sequence(event: &KeyEvent) -> Option<String> {
    let mut parts = Vec::new();
    // `cmd` is the platform's primary modifier: ⌘ on macOS, Ctrl elsewhere.
    if event.mods.cmd || matches!(event.key, Key::Command(_)) {
        parts.push(String::from("ctrl"));
    }
    if event.mods.alt {
        parts.push(String::from("alt"));
    }
    let symbol = match &event.key {
        Key::Text(text) => single_char(text)
            .filter(|ch| !ch.is_ascii_alphanumeric() && *ch != ' '),
        Key::Command(ch) => (!ch.is_ascii_alphanumeric()).then_some(*ch),
        _ => None,
    };
    // A symbol carries the modifiers that typed it, so Shift stays out of it.
    if event.mods.shift && symbol.is_none() {
        parts.push(String::from("shift"));
    }
    parts.push(match &event.key {
        Key::Text(text) => {
            let ch = single_char(text)?;
            if ch == ' ' {
                String::from("space")
            } else {
                ch.to_string()
            }
        }
        Key::Command(ch) => ch.to_string(),
        Key::Function(number) => format!("f{number}"),
        Key::Enter => String::from("enter"),
        Key::Escape => String::from("escape"),
        Key::Tab => String::from("tab"),
        Key::Backspace => String::from("backspace"),
        Key::Delete => String::from("delete"),
        Key::Up => String::from("up"),
        Key::Down => String::from("down"),
        Key::Left => String::from("left"),
        Key::Right => String::from("right"),
        Key::Home => String::from("home"),
        Key::End => String::from("end"),
        Key::PageUp => String::from("pageup"),
        Key::PageDown => String::from("pagedown"),
        _ => return None,
    });
    Some(parts.join("+"))
}

/// One spelling of a binding, so `esc` and `escape`, or `cmd+k` and
/// `ctrl+k`, compare and store as the same key.
#[must_use]
pub fn canonical(sequence: &str) -> Option<String> {
    let (mods, key) = split_sequence(sequence)?;
    let mut parts = Vec::new();
    if mods.cmd || mods.ctrl {
        parts.push(String::from("ctrl"));
    }
    if mods.alt {
        parts.push(String::from("alt"));
    }
    if mods.shift {
        parts.push(String::from("shift"));
    }
    parts.push(canonical_key(key)?);
    Some(parts.join("+"))
}

fn canonical_key(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    if key.chars().count() == 1 {
        return Some(lower);
    }
    if let Some(number) = function_key_number(&lower) {
        return Some(format!("f{number}"));
    }
    Some(String::from(*named_key(&lower)?.aliases.first()?))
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

/// Aliases, key variant, and display label for every named key.
struct NamedEntry {
    aliases: &'static [&'static str],
    key: NamedKey,
    label: &'static str,
}

const NAMED_KEYS: &[NamedEntry] = &[
    NamedEntry {
        aliases: &["space"],
        key: NamedKey::Space,
        label: "Space",
    },
    NamedEntry {
        aliases: &["enter", "return"],
        key: NamedKey::Enter,
        label: "Enter",
    },
    NamedEntry {
        aliases: &["escape", "esc"],
        key: NamedKey::Escape,
        label: "Esc",
    },
    NamedEntry {
        aliases: &["tab"],
        key: NamedKey::Tab,
        label: "Tab",
    },
    NamedEntry {
        aliases: &["backspace"],
        key: NamedKey::Backspace,
        label: "Backspace",
    },
    NamedEntry {
        aliases: &["delete", "del"],
        key: NamedKey::Delete,
        label: "Delete",
    },
    NamedEntry {
        aliases: &["up"],
        key: NamedKey::Up,
        label: "Up",
    },
    NamedEntry {
        aliases: &["down"],
        key: NamedKey::Down,
        label: "Down",
    },
    NamedEntry {
        aliases: &["left"],
        key: NamedKey::Left,
        label: "Left",
    },
    NamedEntry {
        aliases: &["right"],
        key: NamedKey::Right,
        label: "Right",
    },
    NamedEntry {
        aliases: &["home"],
        key: NamedKey::Home,
        label: "Home",
    },
    NamedEntry {
        aliases: &["end"],
        key: NamedKey::End,
        label: "End",
    },
    NamedEntry {
        aliases: &["pageup", "page up"],
        key: NamedKey::PageUp,
        label: "Page Up",
    },
    NamedEntry {
        aliases: &["pagedown", "page down"],
        key: NamedKey::PageDown,
        label: "Page Down",
    },
];

fn named_key(name: &str) -> Option<&'static NamedEntry> {
    NAMED_KEYS
        .iter()
        .find(|entry| entry.aliases.contains(&name))
}

fn function_key_number(lower_name: &str) -> Option<u8> {
    lower_name.strip_prefix('f')?.parse().ok()
}

/// Whether a sequence names one key, with optional modifiers.
#[must_use]
pub fn is_key(sequence: &str) -> bool {
    let Some((_, key)) = split_sequence(sequence) else {
        return false;
    };
    if key.chars().count() == 1 {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    function_key_number(&lower).is_some() || named_key(&lower).is_some()
}

/// Matches one `QKeySequence` against a key event. The modifiers the sequence
/// names must be held and the rest must not; the primary modifier is `cmd` on
/// macOS and Ctrl elsewhere.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "only the named keys can match; every other key falls through"
)]
pub fn matches(sequence: &str, event: &KeyEvent) -> bool {
    let Some((wanted, key)) = split_sequence(sequence) else {
        return false;
    };
    let primary = event.mods.cmd || matches!(event.key, Key::Command(_));
    if (wanted.cmd || wanted.ctrl) != primary {
        return false;
    }
    if key.chars().count() == 1 {
        let wanted_char = key.chars().next().map(|ch| ch.to_ascii_lowercase());
        // A symbol carries the modifiers that typed it: Shift+2 types "@" on a
        // US layout, AltGr+Q on a German one. So a symbol the sequence names
        // without Shift or Alt matches whatever produced that character, while
        // letters, digits and the primary modifier stay exact.
        let symbol = wanted_char.is_some_and(|ch| !ch.is_ascii_alphanumeric());
        let bare = !wanted.shift && !wanted.alt;
        if !(symbol && bare)
            && (event.mods.shift != wanted.shift
                || event.mods.alt != wanted.alt)
        {
            return false;
        }
        return match &event.key {
            Key::Text(text) => single_char(text) == wanted_char,
            Key::Command(ch) => Some(*ch) == wanted_char,
            _ => false,
        };
    }
    if event.mods.shift != wanted.shift || event.mods.alt != wanted.alt {
        return false;
    }
    let named = key.to_ascii_lowercase();
    if let Some(index) = function_key_number(&named) {
        return matches!(event.key, Key::Function(value) if value == index);
    }
    named_key(&named).is_some_and(|entry| entry.key.matches(event))
}

/// The label a shortcut shows on a button and in the sheet: "ctrl+shift+k"
/// reads as "Ctrl+Shift+K".
#[must_use]
pub fn display(sequence: &str) -> String {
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
    let label = named_key(&named).map_or_else(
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

#[cfg(test)]
mod tests {
    use ranki_model::Shortcuts;
    use rune::{Key, KeyEvent, Mods};

    use super::{Action, display, matches, sequence};

    fn key(text: &str, mods: Mods) -> KeyEvent {
        KeyEvent {
            key: Key::Text(text.to_owned()),
            mods,
        }
    }

    #[test]
    fn a_symbol_matches_however_it_was_typed() {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        // Shift+2 types "@" on a US layout, and AltGr+Q types it on a German one.
        assert!(matches("@", &key("@", shift)));
        assert!(matches("@", &key("@", Mods::default())));
        assert!(matches(
            "@",
            &key(
                "@",
                Mods {
                    alt: true,
                    ..Mods::default()
                }
            )
        ));
        assert!(!matches("@", &key("2", shift)));
    }

    #[test]
    fn letters_and_modified_sequences_keep_their_modifiers() {
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        // `cmd` is the primary modifier a real Ctrl press reports off macOS.
        let ctrl = Mods {
            cmd: true,
            ..Mods::default()
        };
        assert!(matches("a", &key("a", Mods::default())));
        assert!(!matches("a", &key("a", shift)));
        assert!(matches("shift+y", &key("y", shift)));
        assert!(!matches("shift+y", &key("y", Mods::default())));
        assert!(matches("3", &key("3", Mods::default())));
        assert!(!matches("3", &key("3", ctrl)));
        // A digit is not a symbol: Alt+3 still types "3" on X11.
        assert!(!matches(
            "3",
            &key(
                "3",
                Mods {
                    alt: true,
                    ..Mods::default()
                }
            )
        ));
    }

    #[test]
    fn a_pressed_key_reads_back_as_its_binding() {
        let press = |event: KeyEvent| sequence(&event).expect("a binding");
        assert_eq!(press(key("k", Mods::default())), "k");
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        assert_eq!(press(key("K", shift)), "shift+k");
        // A shifted symbol stores bare, so it matches however it was typed.
        assert_eq!(press(key("!", shift)), "!");
        assert_eq!(press(key(" ", Mods::default())), "space");
        let primary = Mods {
            cmd: true,
            ..Mods::default()
        };
        assert_eq!(press(key("z", primary)), "ctrl+z");
        assert_eq!(
            press(KeyEvent {
                key: Key::Function(5),
                mods: Mods::default()
            }),
            "f5"
        );
        assert_eq!(
            press(KeyEvent {
                key: Key::Escape,
                mods: Mods::default()
            }),
            "escape"
        );
    }

    #[test]
    fn every_default_key_matches_its_own_event() {
        let cases = [
            ("space", key(" ", Mods::default())),
            (
                "escape",
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            ),
            (
                "f5",
                KeyEvent {
                    key: Key::Function(5),
                    mods: Mods::default(),
                },
            ),
            (
                "ctrl+z",
                key(
                    "z",
                    Mods {
                        cmd: true,
                        ..Mods::default()
                    },
                ),
            ),
        ];
        for (binding, event) in cases {
            assert!(matches(binding, &event), "{binding}");
            assert!(!display(binding).is_empty(), "{binding} has a label");
        }
    }

    #[test]
    fn aliases_share_one_canonical_binding() {
        for (left, right) in [
            ("esc", "escape"),
            ("return", "enter"),
            ("del", "delete"),
            ("cmd+k", "ctrl+k"),
            ("control+k", "ctrl+k"),
            ("option+x", "alt+x"),
        ] {
            assert_eq!(super::canonical(left), super::canonical(right));
        }
        assert_eq!(super::canonical("esc"), Some(String::from("escape")));
        assert_eq!(super::canonical("page up"), super::canonical("pageup"));
        assert!(super::overlaps("@", "alt+@"));
        assert!(super::overlaps("@", "shift+@"));
        assert!(!super::overlaps("alt+@", "shift+@"));
        assert!(!super::overlaps("k", "shift+k"));
        assert!(super::overlaps("escape", "esc"));
        assert!(!super::overlaps("f5", "ctrl+f5"));
        assert_eq!(super::canonical("Page Down"), super::canonical("pagedown"));
    }

    #[test]
    fn a_stored_shortcut_overrides_the_default() {
        let mut shortcuts = Shortcuts::default();
        assert_eq!(super::key(&shortcuts, Action::Again), "1");
        shortcuts.insert(Action::Again.id(), "q");
        assert_eq!(super::key(&shortcuts, Action::Again), "q");
        shortcuts.remove(Action::Again.id());
        assert_eq!(super::key(&shortcuts, Action::Again), "1");
    }

    #[test]
    #[expect(
        clippy::excessive_nesting,
        reason = "one pair of loops compares every pair of defaults"
    )]
    fn no_two_actions_share_a_default() {
        for (index, action) in Action::ALL.into_iter().enumerate() {
            for other in Action::ALL.into_iter().skip(index + 1) {
                assert_ne!(
                    super::key(&Shortcuts::default(), action),
                    super::key(&Shortcuts::default(), other),
                    "{action:?} and {other:?} share a key"
                );
            }
        }
    }
}
