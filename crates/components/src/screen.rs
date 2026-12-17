use rune::{Color, El, Icon, Tx, col, row, text};
use rune_kit::{self as kit, ScrollBar};

use crate::theme::Pad;
use crate::theme::Space;
use crate::theme::{
    Bordered, Palette, Rounding, Style, TEXT_CAPTION, TEXT_HEADING,
    TEXT_SECTION, alpha, page_padding, text_style,
};

use super::badge::icon;
use super::look::{page_scroll_bar, panel_scroll_bar};

type Layout<S> = Box<dyn Fn(&mut S, [f32; 4], &mut Tx)>;

pub struct Page<S: 'static> {
    style: Style,
    key: String,
    compact: bool,
    on_layout: Option<Layout<S>>,
    children: Vec<El>,
}

impl<S: 'static> Page<S> {
    #[must_use]
    pub fn new(style: Style, key: impl Into<String>, compact: bool) -> Self {
        Self {
            style,
            key: key.into(),
            compact,
            on_layout: None,
            children: Vec::new(),
        }
    }

    #[must_use]
    pub fn on_layout(
        mut self,
        run: impl Fn(&mut S, [f32; 4], &mut Tx) + 'static,
    ) -> Self {
        self.on_layout = Some(Box::new(run));
        self
    }

    #[must_use]
    pub fn child(mut self, element: El) -> Self {
        self.children.push(element);
        self
    }

    #[must_use]
    pub fn build(self, kit_theme: &kit::Kit) -> El {
        let colors = self.style.colors;
        let (px, pt, pb) = page_padding(self.compact);
        // Bottom padding sits on the content: a scroll viewport sizes to its last child and never shows its own bottom padding.
        let mut viewport = col()
            .key(self.key)
            .w_full()
            .h_full()
            .min_h(0.0)
            .fill(colors.mantle)
            .scroll(rune::ScrollSpec::default())
            .child(
                col()
                    .w_full()
                    .gap_by(Space::SECTION)
                    .pad_x(px)
                    .pad_t(pt)
                    .pad_b(pb)
                    .children(self.children),
            );
        if let Some(run) = self.on_layout {
            viewport = viewport.on_layout_tx(run);
        }
        ScrollBar::scroll_bar_styled(
            viewport,
            page_scroll_bar(kit_theme, self.style.colors),
        )
    }
}

#[must_use]
pub fn panel_frame(style: Style, body: El) -> El {
    body.rounded(Rounding::Panel)
        .fill(style.colors.base)
        .rim(style.colors.surface0)
        .clipped(Rounding::Panel)
}

#[must_use]
pub fn scrolling_panel(kit: &kit::Kit, style: Style, viewport: El) -> El {
    panel_frame(
        style,
        viewport.scroll_bar_styled(panel_scroll_bar(kit, style.colors)),
    )
}

pub struct PageHeader {
    style: Style,
    title: String,
    subtitle: Option<String>,
    actions: Vec<El>,
}

impl PageHeader {
    #[must_use]
    pub fn new(style: Style, title: impl Into<String>) -> Self {
        Self {
            style,
            title: title.into(),
            subtitle: None,
            actions: Vec::new(),
        }
    }

    #[must_use]
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = El>) -> Self {
        self.actions.extend(actions);
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let colors = self.style.colors;
        let mut heading =
            col().min_w(0.0).grow(1.0).gap_by(Space::INLINE).child(
                text(self.title)
                    .role("heading")
                    .level(1)
                    .font(TEXT_HEADING)
                    .color(colors.text)
                    .min_w(0.0)
                    .wrap(),
            );
        if let Some(line) = self.subtitle {
            heading = heading.child(
                text(line.clone())
                    .font(text_style(12.0, 400.0))
                    .color(colors.subtext)
                    .min_w(0.0)
                    .truncate()
                    .help_when_truncated(line),
            );
        }
        row()
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_by(Space::BLOCK)
            .child(heading)
            .children(self.actions)
    }
}

#[must_use]
pub fn page_title(label: impl Into<String>, ink: Color) -> El {
    text(label).font(TEXT_HEADING).color(ink)
}

pub struct CardHeader {
    colors: Palette,
    glyph: &'static Icon,
    title: String,
    trailing: Option<El>,
}

impl CardHeader {
    #[must_use]
    pub fn new(
        colors: Palette,
        glyph: &'static Icon,
        title: impl Into<String>,
    ) -> Self {
        Self {
            colors,
            glyph,
            title: title.into(),
            trailing: None,
        }
    }

    #[must_use]
    pub fn trailing(mut self, trailing: El) -> Self {
        self.trailing = Some(trailing);
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let colors = self.colors;
        let header = row().min_h(64.0).gap_by(Space::RELATED).items_center();
        let heading = text(self.title)
            .role("heading")
            .level(2)
            .font(TEXT_SECTION)
            .color(colors.text);
        match self.trailing {
            Some(trailing) => header
                .w_full()
                .min_w(0.0)
                .child(icon(self.glyph, 22.0, colors.mauve))
                .child(heading.w(0.0).grow(1.0).min_w(0.0).wrap())
                .child(trailing),
            None => header
                .child(icon(self.glyph, 22.0, colors.mauve))
                .child(heading),
        }
    }
}

pub struct EmptyState {
    style: Style,
    key: String,
    glyph: &'static Icon,
    title: String,
    detail: String,
    action: Option<El>,
}

impl EmptyState {
    #[must_use]
    pub fn new(
        style: Style,
        key: impl Into<String>,
        glyph: &'static Icon,
    ) -> Self {
        Self {
            style,
            key: key.into(),
            glyph,
            title: String::new(),
            detail: String::new(),
            action: None,
        }
    }

    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    #[must_use]
    pub fn action(mut self, action: El) -> Self {
        self.action = Some(action);
        self
    }

    #[must_use]
    pub fn build(self) -> El {
        let colors = self.style.colors;
        let caption = self.detail;
        col()
            .key(self.key)
            .w_full()
            .min_w(0.0)
            .items_center()
            .justify_center()
            .gap_by(Space::RELATED)
            .pad(Space::SECTION)
            .rounded(Rounding::Panel)
            .fill(colors.base)
            .rim(colors.surface0)
            .child(
                row()
                    .size(36.0, 36.0)
                    .items_center()
                    .justify_center()
                    .rounded(Rounding::Control)
                    .fill(alpha(colors.mauve, 0.16))
                    .child(icon(self.glyph, 18.0, colors.mauve)),
            )
            .child(
                text(self.title)
                    .font(text_style(20.0, 700.0))
                    .color(colors.text)
                    .w_full()
                    .min_w(0.0)
                    .wrap()
                    .align(rune::Align::Center),
            )
            .children((!caption.is_empty()).then(|| {
                text(caption)
                    .font(TEXT_CAPTION)
                    .color(colors.subtext)
                    .w_full()
                    .max_w(420.0)
                    .min_w(0.0)
                    .wrap()
                    .align(rune::Align::Center)
            }))
            .children(self.action)
    }
}
