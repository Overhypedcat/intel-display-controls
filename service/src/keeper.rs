//! Holds the wanted values and makes the screen match them.
//!
//! GNOME removes the matrix whenever it sets up the monitors, and nothing
//! announces that reliably. So the keeper looks at the hardware once a second
//! and writes only what differs, which covers login, wake and new monitors too.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use idc_core::{
    color::{self, Values},
    message::{ChoiceValue, Monitor, Report, Setting, TRIAL_SECONDS, Trial},
    settings::{CHOICES, Part, SLIDERS, choice_by_key, label, slider_by_key},
};

use crate::{
    hardware::{Change, Display, Hardware},
    session::Sessions,
    store::{Saved, Storage},
};

/// How often the hardware is compared with the wanted values.
pub const CHECK: Duration = Duration::from_secs(1);
/// How long a slider has to rest before its value is saved.
const REST: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// A change that is gone again this soon was undone by someone.
const UNDONE_WITHIN: Duration = Duration::from_secs(10);
const UNDONE_TOLERATED: u32 = 3;

pub enum Request {
    State,
    Set { monitor: String, key: String, value: f64 },
    Try { monitor: String, key: String, value: f64 },
    Settle { trial: u32, keep: bool },
    Reset { monitor: String },
}

struct OnTrial {
    id: u32,
    user: u32,
    monitor: String,
    key: &'static str,
    value: u64,
    until: Instant,
}

/// Growing pauses for one half of a monitor's settings.
#[derive(Default)]
struct Attempts {
    failures: u32,
    undone: u32,
    applied: Option<Instant>,
    wait_until: Option<Instant>,
    problem: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Half {
    Color,
    Signal,
}

pub struct Keeper {
    hardware: Box<dyn Hardware + Send>,
    sessions: Box<dyn Sessions + Send>,
    storage: Box<dyn Storage + Send>,
    saved: Saved,
    unsaved_since: Option<Instant>,
    save_failures: u32,
    storage_problem: Option<String>,
    user: Option<u32>,
    displays: Vec<Display>,
    display_problem: Option<String>,
    trial: Option<OnTrial>,
    last_trial: u32,
    attempts: BTreeMap<(String, Half), Attempts>,
    /// Monitors whose matrix or curve is ours.
    colored: BTreeSet<String>,
}

impl Keeper {
    pub fn new(
        hardware: Box<dyn Hardware + Send>,
        sessions: Box<dyn Sessions + Send>,
        mut storage: Box<dyn Storage + Send>,
    ) -> Self {
        let (saved, storage_problem) = match storage.load() {
            Ok(saved) => (saved, None),
            Err(e) => (Saved::default(), Some(e)),
        };
        Self {
            hardware,
            sessions,
            storage,
            saved,
            unsaved_since: None,
            save_failures: 0,
            storage_problem,
            user: None,
            displays: Vec::new(),
            display_problem: None,
            trial: None,
            last_trial: 0,
            attempts: BTreeMap::new(),
            colored: BTreeSet::new(),
        }
    }

    /// How long the keeper may sleep; `None` when there is nothing to look after.
    pub fn next_check(&self) -> Option<Duration> {
        if self.unsaved_since.is_some() {
            return Some(REST);
        }
        let idle = self.saved.users.is_empty()
            && self.saved.originals.is_empty()
            && self.trial.is_none()
            && self.colored.is_empty()
            && self.display_problem.is_none();
        (!idle).then_some(CHECK)
    }

    pub fn tick(&mut self, now: Instant) {
        if self.trial.as_ref().is_some_and(|t| now >= t.until) {
            eprintln!("trial not confirmed, going back");
            self.trial = None;
        }
        self.look(now);
        self.reconcile(now);
        self.save_if_due(now);
    }

    pub fn handle(&mut self, caller: u32, request: Request, now: Instant) -> Result<Report, String> {
        self.look(now);
        // The gate: only the person at the screen may read or change it.
        if self.user != Some(caller) {
            return Err(match &self.display_problem {
                Some(problem) if self.user.is_none() => problem.clone(),
                _ => "Only the user whose GNOME session is on the screen can do this".into(),
            });
        }
        match request {
            Request::State => {}
            Request::Set { monitor, key, value } => self.set(caller, &monitor, &key, value, now)?,
            Request::Try { monitor, key, value } => {
                self.start_trial(caller, &monitor, &key, value, now)?
            }
            Request::Settle { trial, keep } => self.settle(trial, keep, now)?,
            Request::Reset { monitor } => self.reset(caller, &monitor, now)?,
        }
        self.save_if_due(now);
        Ok(self.report(now))
    }

    fn display(&self, monitor: &str) -> Result<&Display, String> {
        self.displays
            .iter()
            .find(|d| d.id == monitor)
            .ok_or_else(|| "This monitor is no longer connected".into())
    }

    fn set(
        &mut self,
        user: u32,
        monitor: &str,
        key: &str,
        value: f64,
        now: Instant,
    ) -> Result<(), String> {
        let display = self.display(monitor)?;
        let half = if let Some(slider) = slider_by_key(key) {
            if !value.is_finite() || value < slider.min || value > slider.max {
                return Err(format!("{} cannot be {value}", slider.label));
            }
            if !supports(display, slider.part) {
                return Err(format!("This monitor has no setting for {}", slider.label));
            }
            Half::Color
        } else {
            let choice = check_choice(display, key, value)?;
            if choice.trial {
                return Err(format!("{} can only be changed on trial", choice.label));
            }
            Half::Signal
        };
        self.want(user, monitor, key, value, now);
        self.attempts.remove(&(monitor.to_owned(), half));
        self.reconcile(now);
        Ok(())
    }

    fn start_trial(
        &mut self,
        user: u32,
        monitor: &str,
        key: &str,
        value: f64,
        now: Instant,
    ) -> Result<(), String> {
        if self.trial.is_some() {
            return Err("Another change is still waiting for an answer".into());
        }
        let display = self.display(monitor)?;
        let choice = check_choice(display, key, value)?;
        let before = display.numbers[choice.key].value;
        let value = from_message(value);
        if before == value {
            return Ok(());
        }
        // On disk first: should the computer have to be switched off now, the
        // next start still knows what to go back to.
        let originals = self.saved.originals.entry(monitor.to_owned()).or_default();
        originals.entry(choice.key.to_owned()).or_insert(before);
        self.save();
        if let Some(problem) = &self.storage_problem {
            return Err(problem.clone());
        }
        let connector = self.display(monitor)?.connector.clone();
        let started = Instant::now();
        self.hardware
            .apply(user, &connector, &[Change::Number(choice.key, value)])
            .map_err(|e| format!("{} could not be changed: {e}", choice.label))?;
        self.attempts.remove(&(monitor.to_owned(), Half::Signal));
        self.last_trial = self.last_trial.wrapping_add(1);
        self.trial = Some(OnTrial {
            id: self.last_trial,
            user,
            monitor: monitor.to_owned(),
            key: choice.key,
            value,
            // Setting up the picture again takes a second the user cannot use.
            until: now + started.elapsed() + Duration::from_secs(TRIAL_SECONDS.into()),
        });
        self.look(now);
        Ok(())
    }

    fn settle(&mut self, id: u32, keep: bool, now: Instant) -> Result<(), String> {
        // A late or repeated answer has nothing left to decide.
        let Some(trial) = self.trial.take_if(|t| t.id == id) else { return Ok(()) };
        if keep {
            self.want(trial.user, &trial.monitor, trial.key, to_message(trial.value), now);
            self.save();
        }
        self.reconcile(now);
        Ok(())
    }

    fn reset(&mut self, user: u32, monitor: &str, now: Instant) -> Result<(), String> {
        self.display(monitor)?;
        self.trial.take_if(|t| t.monitor == monitor);
        self.saved.users.entry(user).or_default().insert(monitor.to_owned(), Values::new());
        self.attempts.retain(|(m, _), _| m != monitor);
        self.reconcile(now);
        self.save();
        Ok(())
    }

    fn want(&mut self, user: u32, monitor: &str, key: &str, value: f64, now: Instant) {
        let monitors = self.saved.users.entry(user).or_default();
        let values = monitors.entry(monitor.to_owned()).or_default();
        match slider_by_key(key) {
            Some(slider) if slider.snap(value) == slider.normal => values.remove(key),
            Some(slider) => values.insert(key.to_owned(), slider.snap(value)),
            None => {
                let original = self.saved.originals.get(monitor).and_then(|o| o.get(key));
                if original == Some(&from_message(value)) {
                    values.remove(key)
                } else {
                    values.insert(key.to_owned(), value)
                }
            }
        };
        self.unsaved_since = Some(now);
    }

    /// Finds out who is at the screen and what the hardware is set to.
    fn look(&mut self, _now: Instant) {
        let user = match self.sessions.active_user() {
            Ok(user) => user,
            Err(e) => {
                self.set_display_problem(Some(e));
                self.displays.clear();
                self.user = None;
                return;
            }
        };
        if user != self.user {
            eprintln!("active user: {user:?}");
            self.user = user;
            self.attempts.clear();
        }
        let Some(user) = user else {
            self.displays.clear();
            self.set_display_problem(Some("No GNOME session on Wayland is on the screen".into()));
            return;
        };
        match self.hardware.scan(user) {
            Ok(displays) => {
                let ids = |d: &[Display]| d.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
                if ids(&displays) != ids(&self.displays) {
                    eprintln!("monitors: {:?}", ids(&displays));
                    self.attempts.clear();
                }
                self.displays = displays;
                self.set_display_problem(None);
            }
            Err(e) => {
                self.displays.clear();
                self.set_display_problem(Some(e));
            }
        }
        let gone = |t: &mut OnTrial| {
            self.display_problem.is_none() && !self.displays.iter().any(|d| d.id == t.monitor)
        };
        if self.trial.take_if(gone).is_some() {
            eprintln!("the monitor on trial was unplugged");
        }
    }

    fn set_display_problem(&mut self, problem: Option<String>) {
        if problem != self.display_problem {
            eprintln!("{}", problem.as_deref().unwrap_or("the monitors can be read again"));
            self.display_problem = problem;
        }
    }

    fn reconcile(&mut self, now: Instant) {
        let Some(user) = self.user else { return };
        for display in std::mem::take(&mut self.displays) {
            let after = self.reconcile_display(user, display, now);
            self.displays.push(after);
        }
        self.forget_finished_resets(user, now);
    }

    fn reconcile_display(&mut self, user: u32, mut display: Display, now: Instant) -> Display {
        let id = display.id.clone();
        let record = self.saved.users.get(&user).and_then(|m| m.get(&id)).cloned();
        let wanted = record.clone().unwrap_or_default();

        // Never touches the colors of a monitor nobody has changed.
        if record.is_some() || self.colored.contains(&id) {
            let mut changes = Vec::new();
            let (matrix, curve) =
                (color::matrix(&wanted), color::curve(&wanted, display.curve_size));
            if display.matrix.as_ref().is_some_and(|m| *m != matrix) {
                changes.push(Change::Matrix(matrix.clone()));
            }
            if display.curve.as_ref().is_some_and(|c| *c != curve) {
                changes.push(Change::Curve(curve.clone()));
            }
            let names = SLIDERS.iter().filter(|s| wanted.contains_key(s.key)).map(|s| s.label);
            let what = names.collect::<Vec<_>>().join(", ");
            let what = if what.is_empty() { "Reset".to_owned() } else { what };
            if self.attempt(user, &display, Half::Color, &changes, &what, now) {
                display.matrix = display.matrix.map(|_| matrix.clone());
                display.curve = display.curve.map(|_| curve.clone());
                if matrix.is_some() || curve.is_some() {
                    self.colored.insert(id.clone());
                } else {
                    self.colored.remove(&id);
                }
            }
        }

        let mut changes = Vec::new();
        let mut names = Vec::new();
        for (key, number) in &display.numbers {
            let on_trial = self.trial.as_ref().filter(|t| t.monitor == id && t.key == *key);
            let original = self.saved.originals.get(&id).and_then(|o| o.get(*key)).copied();
            let target = on_trial
                .map(|t| t.value)
                .or_else(|| wanted.get(*key).map(|v| from_message(*v)))
                .or(original);
            let Some(target) = target.filter(|t| *t != number.value) else { continue };
            if original.is_none() {
                let originals = self.saved.originals.entry(id.clone()).or_default();
                originals.insert((*key).to_owned(), number.value);
                self.unsaved_since.get_or_insert(now);
            }
            changes.push(Change::Number(key, target));
            names.push(label(key));
        }
        if self.attempt(user, &display, Half::Signal, &changes, &names.join(", "), now) {
            for change in &changes {
                if let Change::Number(key, value) = change
                    && let Some(number) = display.numbers.get_mut(key)
                {
                    number.value = *value;
                }
            }
        }
        display
    }

    /// Applies the changes unless a pause is running. True when the hardware
    /// now is as wanted.
    fn attempt(
        &mut self,
        user: u32,
        display: &Display,
        half: Half,
        changes: &[Change],
        what: &str,
        now: Instant,
    ) -> bool {
        let state = self.attempts.entry((display.id.clone(), half)).or_default();
        if changes.is_empty() {
            state.failures = 0;
            state.wait_until = None;
            state.problem = None;
            if state.applied.is_none_or(|a| now >= a + UNDONE_WITHIN) {
                state.undone = 0;
            }
            return true;
        }
        if state.wait_until.is_some_and(|w| now < w) {
            return false;
        }
        // `set` starts with fresh attempts, so an earlier success means that
        // the same values were removed by someone else. Each success counts
        // once: after a pause comes a real attempt.
        if state.applied.take().is_some_and(|a| now < a + UNDONE_WITHIN) {
            state.undone += 1;
            eprintln!("{what} on {} was undone {} times", display.connector, state.undone);
            if state.undone > UNDONE_TOLERATED {
                state.wait_until = Some(now + pause(state.undone - UNDONE_TOLERATED));
                state.problem = Some(format!(
                    "{what}: another program keeps changing it back. Trying again with longer pauses"
                ));
                return false;
            }
        }
        match self.hardware.apply(user, &display.connector, changes) {
            Ok(()) => {
                state.failures = 0;
                state.wait_until = None;
                state.problem = None;
                state.applied = Some(now);
                true
            }
            Err(e) => {
                state.failures += 1;
                state.wait_until = Some(now + pause(state.failures));
                let problem = format!("{what} could not be applied: {e}");
                eprintln!("{} (attempt {}) {problem}", display.connector, state.failures);
                state.problem = Some(problem);
                false
            }
        }
    }

    /// Drops what a reset leaves behind once the monitor really is normal.
    fn forget_finished_resets(&mut self, user: u32, now: Instant) {
        for display in &self.displays {
            let id = &display.id;
            let values = self.saved.users.get(&user).and_then(|m| m.get(id));
            if let Some(originals) = self.saved.originals.get_mut(id) {
                let before = originals.len();
                originals.retain(|key, original| {
                    let wanted = values.is_some_and(|v| v.contains_key(key));
                    let on_trial =
                        self.trial.as_ref().is_some_and(|t| t.monitor == *id && t.key == key);
                    let normal =
                        display.numbers.get(key.as_str()).is_some_and(|n| n.value == *original);
                    wanted || on_trial || !normal
                });
                if originals.len() != before {
                    self.unsaved_since.get_or_insert(now);
                }
                if originals.is_empty() {
                    self.saved.originals.remove(id);
                }
            }
            let plain = !matches!(display.matrix, Some(Some(_)))
                && !matches!(display.curve, Some(Some(_)))
                && !self.saved.originals.contains_key(id);
            if values.is_some_and(Values::is_empty) && plain {
                if let Some(monitors) = self.saved.users.get_mut(&user) {
                    monitors.remove(id);
                    if monitors.is_empty() {
                        self.saved.users.remove(&user);
                    }
                }
                self.unsaved_since.get_or_insert(now);
            }
        }
    }

    fn save_if_due(&mut self, now: Instant) {
        let wait = if self.save_failures == 0 { REST } else { pause(self.save_failures) };
        if self.unsaved_since.is_some_and(|since| now >= since + wait) {
            self.save();
            if self.storage_problem.is_some() {
                self.unsaved_since = Some(now);
            }
        }
    }

    fn save(&mut self) {
        match self.storage.save(&self.saved) {
            Ok(()) => {
                self.unsaved_since = None;
                self.save_failures = 0;
                self.storage_problem = None;
            }
            Err(e) => {
                eprintln!("{e}");
                self.unsaved_since.get_or_insert_with(Instant::now);
                self.save_failures += 1;
                self.storage_problem = Some(e);
            }
        }
    }

    pub fn report(&self, now: Instant) -> Report {
        let user_values = self.user.and_then(|u| self.saved.users.get(&u));
        let monitors = self.displays.iter().map(|d| {
            let values = user_values.and_then(|m| m.get(&d.id));
            self.describe(d, values.unwrap_or(&Values::new()))
        });
        let trial = self.trial.iter().map(|t| Trial {
            id: t.id,
            monitor: t.monitor.clone(),
            key: t.key.to_owned(),
            value_name: self.name_of(t),
            seconds_left: (t.until.saturating_duration_since(now).as_secs_f64().ceil() as u32)
                .min(TRIAL_SECONDS),
        });
        let failed = self.attempts.values().filter_map(|a| a.problem.clone());
        Report {
            monitors: monitors.collect(),
            trial: trial.collect(),
            problems: self
                .display_problem
                .iter()
                .chain(&self.storage_problem)
                .cloned()
                .chain(failed)
                .collect(),
        }
    }

    fn name_of(&self, trial: &OnTrial) -> String {
        self.display(&trial.monitor)
            .ok()
            .and_then(|d| d.numbers.get(trial.key))
            .and_then(|n| n.choices.iter().find(|c| c.0 == trial.value))
            .map_or(String::new(), |c| c.1.clone())
    }

    fn describe(&self, display: &Display, values: &Values) -> Monitor {
        let mut settings = Vec::new();
        for slider in SLIDERS.iter().filter(|s| supports(display, s.part)) {
            settings.push(Setting {
                key: slider.key.into(),
                value: values.get(slider.key).copied().unwrap_or(slider.normal),
                choices: Vec::new(),
            });
        }
        for choice in CHOICES {
            let Some(number) = display.numbers.get(choice.key) else { continue };
            settings.push(Setting {
                key: choice.key.into(),
                value: to_message(number.value),
                choices: number
                    .choices
                    .iter()
                    .map(|(value, name)| ChoiceValue { value: to_message(*value), name: name.clone() })
                    .collect(),
            });
        }
        Monitor {
            id: display.id.clone(),
            connector: display.connector.clone(),
            name: display.name.clone(),
            changed: !values.is_empty(),
            settings,
        }
    }
}

fn supports(display: &Display, part: Part) -> bool {
    match part {
        Part::Matrix => display.matrix.is_some(),
        Part::Curve => display.curve.is_some(),
    }
}

fn check_choice(
    display: &Display,
    key: &str,
    value: f64,
) -> Result<&'static idc_core::settings::Choice, String> {
    let choice = choice_by_key(key).ok_or_else(|| format!("There is no setting called {key}"))?;
    let number = display
        .numbers
        .get(choice.key)
        .ok_or_else(|| format!("This monitor has no setting for {}", choice.label))?;
    if !number.choices.iter().any(|(offered, _)| to_message(*offered) == value) {
        return Err(format!("This monitor does not offer {value} for {}", choice.label));
    }
    Ok(choice)
}

/// The driver counts some of its values below zero (sound: -2 and -1), which
/// only fit into the number of a message with their sign.
fn to_message(value: u64) -> f64 {
    value as i64 as f64
}

fn from_message(value: f64) -> u64 {
    value as i64 as u64
}

fn pause(count: u32) -> Duration {
    Duration::from_secs(1 << count.saturating_sub(1).min(6)).min(LONGEST_PAUSE)
}

#[cfg(test)]
#[path = "keeper_tests.rs"]
mod tests;
