use super::{click_key, no_save, press, seed};
use crate::app::now_secs;
use crate::exam;
use ranki_model::ExamPlan;
use rune::{Key, Mods};

fn rect_of(rt: &super::Rt, key: &str) -> Result<[f32; 4], String> {
    rt.elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .map(|element| element.rect)
        .ok_or_else(|| format!("no element with key {key}"))
}
fn open_with(
    f: &mut super::Fixture,
    days: i64,
    cap: u32,
) -> Result<(), String> {
    let today = exam::local_day(now_secs());
    let plan = ExamPlan {
        deck: f.deck,
        date: today.saturating_add(days),
        buffer_days: 0,
        review_cap: cap,
        created_at: now_secs(),
    };
    f.rt.state
        .store
        .write_exam_plan(&plan)
        .map_err(|error| error.to_string())?;
    exam::open(&mut f.rt.state, f.deck);
    f.rt.frame(0.5);
    Ok(())
}

#[test]
fn infeasible_plan_blocks_save_and_enter() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    open_with(&mut f, 1, 1)?;
    click_key(&mut f.rt, "exam-save")?;
    assert!(f.rt.state.exam.deck.is_some(), "disabled Save keeps dialog");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert!(f.rt.state.exam.deck.is_some(), "Enter keeps dialog");
    assert!(
        f.rt.state.exam.error.is_none(),
        "refusal stays silent: save is already disabled"
    );
    {
        let mut f = seed(3, no_save())?;
        open_with(&mut f, 24, 200)?;
        assert!(f.rt.find("exam-save-blocked").is_none());
        click_key(&mut f.rt, "exam-save")?;
        assert!(f.rt.state.exam.deck.is_none(), "Save closes the dialog");
    }
    {
        let mut f = seed(1, no_save())?;
        f.rt.set_viewport((390.0, 844.0), 1.0);
        f.rt.frame(0.2);
        open_with(&mut f, 24, 200)?;
        let modal = rect_of(&f.rt, "exam-dialog")?;
        assert!(
            modal[0] <= 0.5 && modal[2] >= 389.5,
            "sheet spans the window: {modal:?}"
        );
        let today = exam::local_day(now_secs());
        let day = exam::date_of(today + 24).ok_or("day outside calendar")?;
        let cell =
            rect_of(&f.rt, &format!("exam-day-{}", day.format("%Y-%m-%d")))?;
        assert!(
            cell[2] >= 44.0 && cell[3] >= 44.0,
            "day cell reaches 44px: {cell:?}"
        );
        let stepper = rect_of(&f.rt, "exam-month-prev")?;
        assert!(
            stepper[2] >= 44.0 && stepper[3] >= 44.0,
            "month stepper reaches 44px: {stepper:?}"
        );
    }
    Ok(())
}

#[test]
fn enter_saves_exam_dialog_from_the_close_button() -> Result<(), String> {
    let mut f = seed(3, no_save())?;
    open_with(&mut f, 24, 200)?;
    let close = super::by_key(&f.rt, "close");
    assert!(close.focused, "focus starts on the header close button");
    press(&mut f.rt, Key::Enter, Mods::default());
    assert!(f.rt.state.exam.deck.is_none(), "Enter closes the dialog");
    for _ in 0..10 {
        if f.rt
            .state
            .toasts
            .entries()
            .iter()
            .any(|toast| toast.options.text == "Exam date saved")
        {
            break;
        }
        f.rt.frame(0.2);
    }
    assert!(
        f.rt.state
            .toasts
            .entries()
            .iter()
            .any(|toast| toast.options.text == "Exam date saved"),
        "Enter saved the plan instead of only closing"
    );
    Ok(())
}
