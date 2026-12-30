//! The view the keeper has of the graphics hardware.

use std::collections::BTreeMap;

/// A connected monitor that shows a picture.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Display {
    /// Maker, model and serial number, or the connector when these are missing.
    pub id: String,
    /// The connector as GNOME names it.
    pub connector: String,
    pub name: String,
    /// What the matrix holds now; `Some(None)` is no matrix, `None` is no support.
    pub matrix: Option<Option<Vec<u8>>>,
    /// The curve before the matrix, in the same form.
    pub curve: Option<Option<Vec<u8>>>,
    pub curve_size: usize,
    /// The settings with fixed values, by key.
    pub numbers: BTreeMap<&'static str, Number>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Number {
    pub value: u64,
    /// Every value the driver offers, with its name for the user.
    pub choices: Vec<(u64, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Matrix(Option<Vec<u8>>),
    Curve(Option<Vec<u8>>),
    Number(&'static str, u64),
}

pub trait Hardware {
    /// Reads every monitor of the user's GNOME session.
    fn scan(&mut self, user: u32) -> Result<Vec<Display>, String>;
    /// Makes all changes in one step, or none of them.
    fn apply(&mut self, user: u32, connector: &str, changes: &[Change]) -> Result<(), String>;
}
