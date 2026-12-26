use std::cell::{Cell, RefCell};

use ranki_model::TagUsage;
use rune::{El, KeyEvent, PointerPress, TextEdit, Tx, col, row, text};
use rune_kit as kit;

use crate::selection::Selection;
use crate::{
    components::{self, Tone},
    field, icons,
    theme::{self, Pad as _, Space, Style},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Add,
    Rename { from: String },
}

impl DialogKind {
    #[must_use]
    pub const fn prefix(&self) -> &'static str {
        match self {
            Self::Add => "tags-add",
            Self::Rename { .. } => "tags-rename",
        }
    }

    #[must_use]
    pub const fn title(&self) -> &'static str {
        match self {
            Self::Add => "Add tag",
            Self::Rename { .. } => "Rename tag",
        }
    }

    #[must_use]
    pub const fn glyph(&self) -> &'static rune::Icon {
        match self {
            Self::Add => &icons::PLUS,
            Self::Rename { .. } => &icons::PENCIL,
        }
    }

    #[must_use]
    pub const fn submit(&self) -> &'static str {
        match self {
            Self::Add => "Add",
            Self::Rename { .. } => "Save",
        }
    }
}

pub struct Dialog {
    pub kind: DialogKind,
    pub name: TextEdit,
    pub error: Option<String>,
}

#[derive(Default)]
struct Filtered {
    query: String,
    revision: u64,
    indices: Vec<usize>,
}

pub struct TagClick<'a> {
    pub tag: &'a str,
    pub shift: bool,
    pub cmd: bool,
}

#[derive(Default)]
pub struct State {
    pub search: TextEdit,
    pub tags: Vec<TagUsage>,
    pub error: Option<String>,
    pub dialog: Option<Dialog>,
    pub menu: Option<PointerPress>,
    pub selection: Selection<String>,
    pub fallback: TextEdit,
    revision: Cell<u64>,
    filtered: RefCell<Filtered>,
}

impl State {
    #[must_use]
    pub fn visible(&self) -> (usize, u64) {
        self.filter_if_stale();
        let filtered = self.filtered.borrow();
        (filtered.indices.len(), filtered.revision)
    }

    pub fn set_tags(&mut self, tags: Vec<TagUsage>) {
        self.tags = tags;
        self.changed();
    }

    pub fn apply_load(&mut self, result: Result<Vec<TagUsage>, String>) {
        self.error = None;
        match result {
            Ok(tags) => self.tags = tags,
            Err(message) => {
                self.tags.clear();
                self.error = Some(message);
            }
        }
        self.selection
            .retain(|name| self.tags.iter().any(|tag| &tag.name == name));
        self.changed();
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }

    #[must_use]
    pub const fn menu_at(&self) -> Option<PointerPress> {
        self.menu
    }

    pub const fn dismiss_menu(&mut self) {
        self.menu = None;
    }

    pub fn open_add_dialog(&mut self) {
        self.dialog = Some(Dialog {
            kind: DialogKind::Add,
            name: TextEdit::default(),
            error: None,
        });
    }

    pub fn open_rename_dialog(&mut self, from: &str) {
        self.dialog = Some(Dialog {
            kind: DialogKind::Rename {
                from: from.to_owned(),
            },
            name: TextEdit::new(from.to_owned()),
            error: None,
        });
    }

    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }

    #[must_use]
    pub const fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn edit_target(&mut self) -> &mut TextEdit {
        match self.dialog.as_mut().map(|dialog| &mut dialog.name) {
            Some(name) => name,
            None => &mut self.fallback,
        }
    }

    fn fail_empty_name(&mut self) -> Option<(DialogKind, String)> {
        if let Some(dialog) = self.dialog.as_mut() {
            dialog.error = Some(String::from("A tag needs a name"));
        }
        None
    }

    pub fn prepare_submit(&mut self) -> Option<(DialogKind, String)> {
        let dialog = self.dialog.as_ref()?;
        let kind = dialog.kind.clone();
        let name = dialog.name.text.trim().to_owned();
        if name.is_empty() {
            return self.fail_empty_name();
        }
        match &kind {
            DialogKind::Add => {
                self.tags.push(TagUsage {
                    name: name.clone(),
                    notes: 0,
                });
                self.tags.sort_by(|a, b| a.name.cmp(&b.name));
            }
            DialogKind::Rename { from } => {
                rename_in_list(&mut self.tags, from, &name);
            }
        }
        self.changed();
        self.dialog = None;
        Some((kind, name))
    }

    #[must_use]
    pub fn removal_counts(&self, names: &[String]) -> (usize, usize) {
        self.tags
            .iter()
            .filter(|tag| names.contains(&tag.name))
            .fold((0_usize, 0_usize), |(notes, children), tag| {
                let under = self
                    .tags
                    .iter()
                    .filter(|other| is_child_of(&other.name, &tag.name))
                    .count();
                (
                    notes.saturating_add(tag.notes),
                    children.saturating_add(under),
                )
            })
    }

    pub fn remove_tags(&mut self, names: &[String]) {
        self.tags.retain(|tag| {
            !names
                .iter()
                .any(|name| tag.name == *name || is_child_of(&tag.name, name))
        });
        self.selection
            .retain(|name| self.tags.iter().any(|tag| &tag.name == name));
        self.changed();
    }

    pub fn remove_unused(&mut self) {
        self.tags.retain(|tag| tag.notes > 0);
        self.changed();
    }

    pub fn select_all(&mut self) {
        let order = self.visible_names();
        self.selection.select_all(&order);
    }

    pub fn click_tag(&mut self, target: &TagClick<'_>) {
        let tag = target.tag;
        if target.shift {
            let order = self.visible_names();
            self.selection.extend(tag.to_owned(), &order);
        } else if target.cmd {
            self.selection.toggle(tag.to_owned());
        } else {
            self.selection.select(tag.to_owned());
        }
    }

    pub fn open_menu_for(&mut self, tag: &str, at: PointerPress) {
        if !self.selection.contains(&tag.to_owned()) {
            self.selection.select(tag.to_owned());
        }
        self.menu = Some(at);
    }

    pub fn toggle_tag(&mut self, tag: String) {
        self.selection.toggle(tag);
    }

    pub fn extend_tag(&mut self, tag: String) {
        let order = self.visible_names();
        self.selection.extend(tag, &order);
    }

    #[must_use]
    pub fn is_selected(&self, tag: &str) -> bool {
        self.selection.contains(&tag.to_owned())
    }

    #[must_use]
    pub fn tag(&self, index: usize) -> Option<&TagUsage> {
        self.filter_if_stale();
        let at = *self.filtered.borrow().indices.get(index)?;
        self.tags.get(at)
    }

    #[must_use]
    pub fn visible_selection(&self) -> Vec<String> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        let needle = self.search.text.trim().to_lowercase();
        self.selection
            .items()
            .iter()
            .filter(|name| matches(&needle, name))
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn visible_names(&self) -> Vec<String> {
        self.filter_if_stale();
        let filtered = self.filtered.borrow();
        filtered
            .indices
            .iter()
            .filter_map(|at| self.tags.get(*at))
            .map(|tag| tag.name.clone())
            .collect()
    }

    pub fn changed(&self) {
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
    }

    fn filter_if_stale(&self) {
        let query = self.search.text.trim();
        let stale = {
            let filtered = self.filtered.borrow();
            filtered.revision != self.revision.get() || filtered.query != query
        };
        if stale {
            self.refilter(query);
        }
    }

    fn refilter(&self, query: &str) {
        let needle = query.to_lowercase();
        let indices = self
            .tags
            .iter()
            .enumerate()
            .filter(|(_, tag)| matches(&needle, &tag.name))
            .map(|(index, _)| index)
            .collect();
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
        *self.filtered.borrow_mut() = Filtered {
            query: query.to_owned(),
            revision,
            indices,
        };
    }
}

#[must_use]
pub fn matches(needle: &str, tag: &str) -> bool {
    needle.is_empty() || tag.to_lowercase().contains(needle)
}

#[must_use]
pub fn is_child_of(tag: &str, root: &str) -> bool {
    tag.get(..root.len())
        .filter(|head| head.eq_ignore_ascii_case(root))
        .and_then(|_| tag.get(root.len()..))
        .is_some_and(|rest| rest.starts_with("::"))
}

fn rename_in_list(tags: &mut [TagUsage], from: &str, name: &str) {
    let prefix = format!("{from}::");
    for tag in tags {
        if tag.name == from {
            name.clone_into(&mut tag.name);
        } else if let Some(rest) = tag.name.strip_prefix(&prefix) {
            tag.name = format!("{name}::{rest}");
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SearchContext<'a, S: 'static> {
    pub(super) kit: &'a kit::Kit,
    pub(super) style: Style,
    pub(super) mobile: bool,
    pub(super) project: for<'b> fn(&'b mut S) -> &'b mut State,
}

pub(super) type OverlayProject<S> = for<'a> fn(&'a mut S) -> &'a mut State;
pub(super) type OverlayAction<S> = fn(&mut S);
pub(super) type OverlayKey<S> = fn(&mut S, &KeyEvent, &mut Tx) -> bool;
pub(super) type EditAccessor<S> =
    Box<dyn for<'a> Fn(&'a mut S) -> &'a mut TextEdit>;

pub(super) struct OverlayContext<'a, S: 'static> {
    pub(super) kit: &'a kit::Kit,
    pub(super) style: Style,
    pub(super) width: f32,
    pub(super) layer: &'a mut Vec<El>,
    pub(super) project: OverlayProject<S>,
    pub(super) close: OverlayAction<S>,
    pub(super) submit_action: OverlayAction<S>,
    pub(super) key: OverlayKey<S>,
}

impl State {
    pub(super) fn search_field<S: 'static>(
        &self,
        context: &SearchContext<'_, S>,
    ) -> El {
        let kit = context.kit;
        let style = context.style;
        let mobile = context.mobile;
        let project = context.project;
        field::SearchBar::<S>::new(kit, style, &self.search)
            .key("tags-search")
            .layout(if mobile {
                components::SearchLayout::Mobile
            } else {
                components::SearchLayout::Desktop
            })
            .on_edit(move |s: &mut S| &mut project(s).search)
            .build()
    }

    pub(super) fn dialog_overlay<S: 'static>(
        &self,
        context: &mut OverlayContext<'_, S>,
    ) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        let prefix = dialog.kind.prefix();
        let mut body = col()
            .w_full()
            .pad(Space::SECTION)
            .pad_t(Space::NONE)
            .gap_by(Space::BLOCK);
        for child in Self::dialog_fields(context, dialog) {
            body = body.child(child);
        }
        body = body.child(Self::dialog_buttons(context, dialog));
        let key = context.key;
        kit::Dialog::new(prefix, dialog.kind.title())
            .preserve_focus_on_body_press(false)
            .width((context.width - 32.0).clamp(0.0, 420.0))
            .fit()
            .open(true)
            .click_outside(false)
            .on_close({
                let close = context.close;
                move |state: &mut S| close(state)
            })
            .child(components::dialog_body::<S>(body).on_key_preview(
                move |state: &mut S, event: &KeyEvent, tx: &mut Tx| {
                    key(state, event, tx)
                },
            ))
            .build(context.kit, &mut *context.layer);
    }

    fn dialog_fields<S: 'static>(
        context: &OverlayContext<'_, S>,
        dialog: &super::state::Dialog,
    ) -> Vec<El> {
        let style = context.style;
        let colors = style.colors;
        let prefix = dialog.kind.prefix();
        let rim = dialog
            .error
            .as_ref()
            .map_or(colors.surface1, |_| colors.red);
        let edit: EditAccessor<S> = Box::new({
            let project = context.project;
            move |state: &mut S| project(state).edit_target()
        });
        let mut fields = vec![
            text("Name")
                .font(theme::text_style(12.0, 600.0))
                .color(colors.subtext),
            components::LineInput::new(context.kit, style, &dialog.name)
                .key(format!("{prefix}-name"))
                .label("Tag name")
                .placeholder("Tag name")
                .rim(rim)
                .build::<S, _>(edit),
        ];
        if let Some(error) = &dialog.error {
            fields.push(
                text(error.clone())
                    .font(theme::text_style(12.0, 400.0))
                    .color(colors.red)
                    .wrap()
                    .w_full(),
            );
        }
        fields
    }

    fn dialog_buttons<S: 'static>(
        context: &OverlayContext<'_, S>,
        dialog: &super::state::Dialog,
    ) -> El {
        let style = context.style;
        let prefix = dialog.kind.prefix();
        let close = context.close;
        let submit_action = context.submit_action;
        row()
            .w_full()
            .flex_wrap()
            .justify_end()
            .gap_by(Space::RELATED)
            .child(
                components::Button::new(style, Tone::Neutral, &icons::X)
                    .build::<S>("Cancel")
                    .key(format!("{prefix}-cancel"))
                    .on_press_tx(move |state: &mut S, _tx: &mut Tx| {
                        close(state);
                    }),
            )
            .child(
                components::Button::new(
                    style,
                    Tone::Primary,
                    dialog.kind.glyph(),
                )
                .build::<S>(dialog.kind.submit())
                .key(format!("{prefix}-submit"))
                .on_press_tx(
                    move |state: &mut S, _tx: &mut Tx| {
                        submit_action(state);
                    },
                ),
            )
    }
}
