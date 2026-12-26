use super::{by_key, no_save, press, seed, start_review};
use crate::app::ToastKind;
use rune::{Key, Mods};

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2]
        && a[0] + a[2] > b[0]
        && a[1] < b[1] + b[3]
        && a[1] + a[3] > b[1]
}

fn phone_toast(seed_count: usize) -> super::Fixture {
    let mut f = seed(seed_count, no_save()).unwrap();
    f.rt.set_viewport((390.0, 844.0), 1.0);
    f
}

#[test]
fn phone_toast_stays_above_the_bottom_nav() {
    let mut f = phone_toast(1);
    f.rt.update(|state, _| {
        state.toast(ToastKind::Success, "Saved");
    });
    for at in [0.1, 0.5] {
        f.rt.frame(at);
    }
    let nav = by_key(&f.rt, "mobile-nav");
    let toast = by_key(&f.rt, "toast-card-1");
    assert!(
        toast.rect[1] + toast.rect[3] <= nav.rect[1],
        "toast {toast:?} must stay above bottom nav {nav:?}"
    );
}

#[test]
fn toast_does_not_resize_the_screen() {
    for size in [(390.0, 844.0), (1280.0, 800.0)] {
        let mut f = seed(1, no_save()).unwrap();
        f.rt.set_viewport(size, 1.0);
        f.rt.frame(0.1);
        f.rt.frame(0.1);
        let before = by_key(&f.rt, "decks-scroll-scroll-area").visible;
        f.rt.update(|state, _| {
            state.toast(ToastKind::Success, "Saved");
        });
        f.rt.frame(0.1);
        f.rt.frame(0.1);
        let after = by_key(&f.rt, "decks-scroll-scroll-area").visible;
        assert_eq!(
            before, after,
            "toast must not resize the screen at {size:?}"
        );
    }
}

#[test]
fn review_controls_keep_layout_and_clear_the_toast() {
    const SIZES: [(&str, f32, f32); 4] = [
        ("phone", 390.0, 844.0),
        ("narrow", 320.0, 568.0),
        ("small-desktop", 700.0, 800.0),
        ("desktop", 1280.0, 800.0),
    ];
    for (label, width, height) in SIZES {
        let size = (width, height);
        let mut plain = seed(1, no_save()).unwrap();
        plain.rt.set_viewport(size, 1.0);
        start_review(&mut plain);
        plain.rt.frame(0.1);
        let reveal_rect = by_key(&plain.rt, "review-reveal").rect;
        let question_stage = by_key(&plain.rt, "review-stage-scroll-area").rect;
        press(&mut plain.rt, Key::Text(" ".into()), Mods::default());
        plain.rt.frame(0.1);
        let controls = [
            "review-rating-1",
            "review-rating-2",
            "review-rating-3",
            "review-rating-4",
            "footer-Undo",
            "footer-Edit",
            "footer-Add",
        ]
        .map(|key| by_key(&plain.rt, key).rect);
        let answer_stage = by_key(&plain.rt, "review-stage-scroll-area").rect;

        let mut f = seed(1, no_save()).unwrap();
        f.rt.set_viewport(size, 1.0);
        start_review(&mut f);
        f.rt.update(|state, _| {
            state.toast(ToastKind::Success, "Saved");
        });
        f.rt.frame(0.1);
        let reveal = by_key(&f.rt, "review-reveal");
        let toast = by_key(&f.rt, "toast-card-1");
        assert_eq!(
            reveal.rect, reveal_rect,
            "{label}: reveal must not move for a toast"
        );
        assert_eq!(
            by_key(&f.rt, "review-stage-scroll-area").rect,
            question_stage,
            "{label}: question stage must not resize for a toast"
        );
        assert!(
            !overlaps(toast.visible, reveal.visible),
            "{label}: toast {toast:?} must clear reveal {reveal:?}"
        );

        press(&mut f.rt, Key::Text(" ".into()), Mods::default());
        f.rt.frame(0.1);
        let toast = by_key(&f.rt, "toast-card-1");
        assert_eq!(
            by_key(&f.rt, "review-stage-scroll-area").rect,
            answer_stage,
            "{label}: answer stage must not resize for a toast"
        );
        for (key, rect) in [
            "review-rating-1",
            "review-rating-2",
            "review-rating-3",
            "review-rating-4",
            "footer-Undo",
            "footer-Edit",
            "footer-Add",
        ]
        .into_iter()
        .zip(controls)
        {
            let control = by_key(&f.rt, key);
            assert_eq!(
                control.rect, rect,
                "{label}: {key} must not move for a toast"
            );
            assert!(
                !overlaps(toast.visible, control.visible),
                "{label}: toast {toast:?} must clear {key} {control:?}"
            );
        }
    }
}

#[test]
fn long_unbroken_notification_wraps_inside_the_card() {
    const MESSAGE: &str = "Imported 319 notes, 978 cards, 546 media from /home/alex/downloads/Ultimate_Geography_v5_Complete_Deck_With_Extra_Text_2026.apkg";
    for size in [(390.0, 844.0), (1280.0, 800.0)] {
        let mut fixture = seed(1, no_save()).unwrap();
        fixture.rt.set_viewport(size, 1.0);
        fixture.rt.update(|state, _| {
            state.toast(ToastKind::Success, MESSAGE);
        });
        for at in [0.1, 0.5] {
            fixture.rt.frame(at);
        }
        let toast = by_key(&fixture.rt, "toast-card-1");
        let title = by_key(&fixture.rt, "title");
        let [toast_x, toast_y, toast_w, toast_h] = toast.visible;
        let [text_x, text_y, text_w, text_h] = title.visible;
        let [laid_w, laid_h] = title.text_size.unwrap_or([0.0; 2]);
        assert!(
            laid_w <= text_w + 0.5 && laid_h <= text_h + 0.5,
            "{size:?}: title text {laid_w}x{laid_h} is clipped by its \
             {text_w}x{text_h} box"
        );
        assert!(
            text_x >= toast_x - 0.5
                && text_x + text_w <= toast_x + toast_w + 0.5,
            "{size:?}: title {title:?} spills outside toast {toast:?}"
        );
        assert!(
            text_y >= toast_y - 0.5
                && text_y + text_h <= toast_y + toast_h + 0.5,
            "{size:?}: title {title:?} spills outside toast {toast:?}"
        );
    }
}
