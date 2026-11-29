//! Settings widgets: cards, rows, and the controls shared by settings views.

use rune::tok::TextStyle;
use rune::{Anim, Color, Cursor, El, Icon, Tx, col, el, row};

use crate::{
    components::{self, ButtonTone},
    icons,
    theme::{Palette, Style},
};

/// A card surface and its one point rim.
#[expect(
    clippy::too_many_arguments,
    reason = "a card is its palette, key, accessible name, and children"
)]
#[must_use]
pub fn card(
    colors: Palette,
    key: &'static str,
    label: &'static str,
    children: Vec<El>,
) -> El {
    col()
        .key(key)
        .role("region")
        .label(label)
        .px(28.0)
        .pt(6.0)
        .pb(8.0)
        .gap(0.0)
        .radius(20.0)
        .fill(colors.base)
        .border(1.0, colors.surface0)
        .border_layout()
        .children(children)
}

/// A card title with an optional control pushed to the right edge.
#[expect(
    clippy::too_many_arguments,
    reason = "a header pairs an icon and title with an optional trailing control"
)]
#[must_use]
pub fn card_header(
    colors: Palette,
    icon: &'static Icon,
    title: &'static str,
    trailing: Option<El>,
) -> El {
    let header = row()
        .min_h(64.0)
        .gap(12.0)
        .items_center()
        .child(components::icon(icon, 22.0, colors.mauve))
        .child(
            rune::text(title)
                .role("heading")
                .level(2)
                .font(TextStyle::new(18.0, 700.0).lh(21.0))
                .color(colors.text),
        );
    header.children(
        trailing
            .into_iter()
            .flat_map(|control| [el().grow(1.0), control]),
    )
}

/// A labelled setting with an optional description and its control.
#[expect(
    clippy::too_many_arguments,
    reason = "a row is its label, description, control, wrapping mode, and palette"
)]
#[must_use]
pub fn setting_row(
    compact: bool,
    label: &'static str,
    description: Option<&'static str>,
    control: El,
    colors: Palette,
) -> El {
    let name = col()
        .shrink()
        .gap(3.0)
        .child(
            rune::text(label)
                .font(TextStyle::new(15.0, 600.0).lh(19.0))
                .color(colors.text),
        )
        .children(description.map(|copy| {
            rune::text(copy)
                .font(TextStyle::new(13.0, 400.0).lh(18.85))
                .color(colors.subtext)
                .wrap()
                .max_w(440.0)
        }));
    row_shell(compact, name, control, colors)
}

/// An uppercase divider that starts a subsection inside a card.
#[must_use]
pub fn subsection(colors: Palette, label: &'static str) -> El {
    col()
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .border_layout()
        .pt(20.0)
        .pb(4.0)
        .child(
            rune::text(label)
                .font(TextStyle::new(13.0, 600.0).tracking(0.78).lh(16.0))
                .color(colors.mauve)
                .text_case(rune::TextCase::Uppercase)
                .mb(2.0),
        )
}

/// A setting row whose label is already built by the caller.
#[expect(
    clippy::too_many_arguments,
    reason = "a row is its label, control, wrapping mode, and palette"
)]
#[must_use]
pub fn plain_row(compact: bool, label: El, control: El, colors: Palette) -> El {
    row_shell(compact, label, control, colors)
}

/// Explanatory copy below a control group.
#[must_use]
pub fn note(text: &'static str, colors: Palette, top: f32) -> El {
    rune::text(text)
        .font(TextStyle::new(13.0, 400.0).lh(18.85))
        .color(colors.subtext)
        .wrap()
        .mt(top)
        .mb(12.0)
}

/// A small status or rating dot.
#[must_use]
pub fn dot(color: Color, margin_right: f32) -> El {
    el().w(8.0).h(8.0).radius(4.0).fill(color).mr(margin_right)
}

/// A custom radio group with one focusable segment per choice.
#[expect(
    clippy::too_many_arguments,
    reason = "a group is its key, name, choices, state, handler, and palette"
)]
#[must_use]
pub fn segmented<S: 'static>(
    key: &'static str,
    label: &'static str,
    choices: &'static [&'static str],
    selected: Option<usize>,
    on_pick: impl Fn(&mut S, usize, &mut Tx) + Clone + 'static,
    colors: Palette,
) -> El {
    let mut shell = row()
        .h(51.245)
        .padding(3.0)
        .gap(2.0)
        .radius(12.0)
        .items_center()
        .fill(colors.mantle)
        .border(1.0, colors.surface0)
        .border_layout();
    for (index, choice) in choices.iter().copied().enumerate() {
        let picked = selected == Some(index);
        let pick = on_pick.clone();
        shell = shell.child(
            row()
                .key(format!("{key}-{choice}"))
                .role("button")
                .checked(picked)
                .focusable(true)
                .label(choice)
                .h(44.0)
                .px(18.0)
                .radius(9.0)
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover_group_pointer()
                .hover_motion(Anim::INSTANT, Anim::INSTANT)
                .fill(if picked {
                    colors.mauve
                } else {
                    Color::TRANSPARENT
                })
                .focus_ring(2.0, 2.0, colors.mauve)
                .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                    pick(s, index, tx);
                })
                .child(
                    rune::text(choice)
                        .font(TextStyle::new(
                            14.0,
                            if picked { 600.0 } else { 500.0 },
                        ))
                        .color(if picked {
                            colors.crust
                        } else {
                            colors.subtext
                        })
                        .group_color(if picked {
                            colors.crust
                        } else {
                            colors.text
                        }),
                ),
        );
    }
    el().key(key)
        .role("group")
        .label(label)
        .focus_group()
        .h(52.0)
        .child(shell)
}

/// A value between two icon buttons.
#[expect(
    clippy::too_many_arguments,
    reason = "a stepper is its key, value, unit, handlers, and palette"
)]
#[must_use]
pub fn stepper<S: 'static>(
    key: &'static str,
    value: String,
    unit: &'static str,
    minus_label: &'static str,
    plus_label: &'static str,
    minus: impl Fn(&mut S) + Clone + 'static,
    plus: impl Fn(&mut S) + Clone + 'static,
    colors: Palette,
) -> El {
    el().key(key).h(52.0).child(
        row()
            .h(51.245)
            .padding(3.0)
            .radius(12.0)
            .items_center()
            .fill(colors.mantle)
            .border(1.0, colors.surface0)
            .border_layout()
            .child(step_button(
                format!("{key}-minus"),
                minus_label,
                &icons::MINUS,
                colors,
                minus,
            ))
            .child(
                row()
                    .min_w(72.0)
                    .h(44.0)
                    .items_center()
                    .justify_center()
                    .child(
                        rune::text(value)
                            .font(TextStyle::new(15.0, 600.0))
                            .color(colors.text),
                    )
                    .child(
                        rune::text(unit)
                            .font(TextStyle::new(13.0, 400.0))
                            .color(colors.subtext)
                            .ml(3.0)
                            .mt(2.0),
                    ),
            )
            .child(step_button(
                format!("{key}-plus"),
                plus_label,
                &icons::PLUS,
                colors,
                plus,
            )),
    )
}

/// A custom switch with a knob that slides between the track ends.
#[expect(
    clippy::too_many_arguments,
    reason = "a switch is its key, accessible name, state, handler, and palette"
)]
#[must_use]
pub fn switch<S: 'static>(
    key: &'static str,
    label: &'static str,
    checked: bool,
    on_toggle: impl Fn(&mut S, &mut Tx) + Clone + 'static,
    colors: Palette,
) -> El {
    let track = row()
        .key(key)
        .w(52.0)
        .h(32.0)
        .padding(4.0)
        .radius(16.0)
        .items_center()
        .fill(if checked {
            colors.mauve
        } else {
            colors.surface1
        })
        .role("switch")
        .checked(checked)
        .focusable(true)
        .label(label)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(Cursor::Pointer)
        .on_press_tx(on_toggle);
    let knob = el().size(24.0, 24.0).radius(12.0).fill(colors.crust);
    if checked {
        track.justify_end().child(knob)
    } else {
        track.justify_start().child(knob)
    }
}

/// A compact action button with a tone, label, and optional trailing art.
#[expect(
    clippy::too_many_arguments,
    reason = "a button is its key, label, tone, style, content, and handler"
)]
#[must_use]
pub fn button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    tone: ButtonTone,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let colors = style.colors;
    let (fill, border, ink, weight) = match tone {
        ButtonTone::Primary => (colors.mauve, colors.mauve, style.ink(), 600.0),
        ButtonTone::Neutral => {
            (colors.surface0, colors.surface0, colors.text, 500.0)
        }
        ButtonTone::Danger => (colors.red, colors.red, style.ink(), 600.0),
    };
    action_button(
        key,
        label,
        fill,
        border,
        ink,
        weight,
        style,
        trailing,
        min_w,
        on_press_tx,
    )
}

/// A bordered button with a transparent fill.
#[expect(
    clippy::too_many_arguments,
    reason = "a ghost button is its key, label, style, content, and handler"
)]
#[must_use]
pub fn ghost_button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let colors = style.colors;
    action_button(
        key,
        label,
        Color::TRANSPARENT,
        colors.surface0,
        colors.text,
        500.0,
        style,
        trailing,
        min_w,
        on_press_tx,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a button is its paint, label, content, and handler"
)]
fn action_button<S: 'static>(
    key: &'static str,
    label: impl Into<String>,
    fill: Color,
    border: Color,
    ink: Color,
    weight: f32,
    style: Style,
    trailing: Option<El>,
    min_w: Option<f32>,
    on_press_tx: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> El {
    let name = label.into();
    let has_trailing = trailing.is_some();
    let mut button = row()
        .role("button")
        .key(key)
        .label(name.clone())
        .focusable(true)
        .h(44.0)
        .px(18.0)
        .radius(12.0)
        .fill(fill)
        .border(1.0, border)
        .border_layout()
        .items_center()
        .gap(8.0)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, style.colors.mauve)
        .on_press_tx(on_press_tx)
        .child(
            rune::text(name)
                .font(TextStyle::new(14.0, weight))
                .color(ink),
        )
        .children(trailing);
    if has_trailing {
        button.set_justify_between();
    }
    if let Some(width) = min_w {
        button.set_min_w(width);
    }
    button
}

#[expect(
    clippy::too_many_arguments,
    reason = "a row is its wrapping mode, label, control, and palette"
)]
fn row_shell(compact: bool, label: El, control: El, colors: Palette) -> El {
    let shell = row()
        .items_center()
        .justify_between()
        .gaps(24.0, 24.0)
        .py(14.0)
        .min_h(76.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], colors.surface0)
        .border_layout();
    let wrapped = if compact { shell.flex_wrap() } else { shell };
    wrapped.child(label).child(control)
}

#[expect(
    clippy::too_many_arguments,
    reason = "a step button is its key, glyph, palette, and handler"
)]
fn step_button<S: 'static>(
    key: String,
    label: &'static str,
    glyph: &'static Icon,
    colors: Palette,
    action: impl Fn(&mut S) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .w(44.0)
        .h(44.0)
        .radius(9.0)
        .fill(colors.surface0)
        .items_center()
        .justify_center()
        .focusable(true)
        .focus_ring(2.0, 2.0, colors.mauve)
        .cursor(Cursor::Pointer)
        .on_press_tx(move |s: &mut S, _tx: &mut Tx| action(s))
        .child(components::icon(glyph, 18.0, colors.text))
}
