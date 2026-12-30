//! What the app and the display service say to each other on the system bus.

use serde::{Deserialize, Serialize};
use zbus::zvariant::Type;

pub const BUS_NAME: &str = "com.overhypedcat.IntelDisplayControls";
pub const OBJECT_PATH: &str = "/com/overhypedcat/IntelDisplayControls";

/// Seconds a change on trial stays without an answer.
pub const TRIAL_SECONDS: u32 = 15;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct Report {
    pub monitors: Vec<Monitor>,
    /// The change on trial; empty or one entry, as D-Bus has no optional value.
    pub trial: Vec<Trial>,
    /// What does not work right now and why, ready to show.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct Monitor {
    /// Stays the same when the monitor is plugged in elsewhere.
    pub id: String,
    /// The connector under the name GNOME uses, such as `HDMI-1`.
    pub connector: String,
    pub name: String,
    /// Something differs from normal, so there is something to reset.
    pub changed: bool,
    pub settings: Vec<Setting>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct Setting {
    pub key: String,
    pub value: f64,
    /// The values to choose from; empty for a slider.
    pub choices: Vec<ChoiceValue>,
}

/// One value of a choice.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct ChoiceValue {
    pub value: f64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Type)]
pub struct Trial {
    pub id: u32,
    pub monitor: String,
    pub key: String,
    pub value_name: String,
    pub seconds_left: u32,
}
