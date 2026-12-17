use std::fmt::Write as _;

use ranki_model::Card;
use ranki_model::Id;

use std::iter::Peekable;
use std::vec::IntoIter;

use ranki_model::num::f32_from_usize;
pub(super) fn review_order_sql(order: u32, today: i64, rank: &str) -> String {
    let hash = "fnvhash(c.id, c.mod)";
    match order {
        1 => format!("c.due, {rank}, {hash}"),
        2 => format!("{rank}, c.due, {hash}"),
        3 => format!("c.ivl, {hash}"),
        4 => format!("c.ivl DESC, {hash}"),
        5 => format!("c.factor, {hash}"),
        6 => format!("c.factor DESC, {hash}"),
        8 => hash.to_owned(),
        9 => String::from("c.nid, c.ord"),
        10 => String::from("c.nid DESC, c.ord"),
        12 => format!(
            "-(1 + CAST({today}-c.due+0.001 AS REAL)/MAX(c.ivl, 1)) ASC, {hash}"
        ),
        _ => format!("c.due, {hash}"),
    }
}

pub(super) fn deck_rank_sql(order: &[Id]) -> String {
    let mut sql = String::from("CASE c.did");
    for (index, id) in order.iter().enumerate() {
        let _ = write!(sql, " WHEN {id} THEN {index}");
    }
    let _ = write!(sql, " ELSE {} END", order.len());
    sql
}

pub(super) fn intersperse(one: Vec<Card>, two: Vec<Card>) -> Vec<Card> {
    let one_len = one.len();
    let two_len = two.len();
    if one_len == 0 {
        return two;
    }
    if two_len == 0 {
        return one;
    }
    let ratio = f32_from_usize(one_len.saturating_add(1))
        / f32_from_usize(two_len.saturating_add(1));
    let mut result = Vec::with_capacity(one_len.saturating_add(two_len));
    let mut one_iter = one.into_iter().peekable();
    let mut two_iter = two.into_iter().peekable();
    let mut one_idx = 0_usize;
    let mut two_idx = 0_usize;
    while one_iter.peek().is_some() || two_iter.peek().is_some() {
        let take_two = if one_iter.peek().is_some() && two_iter.peek().is_some()
        {
            let position = f32_from_usize(two_idx.saturating_add(1)) * ratio;
            let limit = f32_from_usize(one_idx.saturating_add(1));
            position < limit
        } else {
            two_iter.peek().is_some()
        };
        if take_two {
            take_next(&mut two_iter, &mut result, &mut two_idx);
        } else if one_iter.peek().is_some() {
            take_next(&mut one_iter, &mut result, &mut one_idx);
        }
    }
    result
}

fn take_next(
    iterator: &mut Peekable<IntoIter<Card>>,
    result: &mut Vec<Card>,
    index: &mut usize,
) {
    if let Some(card) = iterator.next() {
        result.push(card);
        *index = index.saturating_add(1);
    }
}

pub(super) fn merge(one: Vec<Card>, two: Vec<Card>, mode: u32) -> Vec<Card> {
    match mode {
        1 => {
            let mut merged = one;
            merged.extend(two);
            merged
        }
        2 => {
            let mut merged = two;
            merged.extend(one);
            merged
        }
        _ => intersperse(one, two),
    }
}
