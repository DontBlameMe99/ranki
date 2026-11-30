//! Settings screen: appearance, study options, answer keys, easy days, and sync.

mod screen;
mod sections;
mod study;

pub mod widgets;

pub use self::study::{State, refresh};
