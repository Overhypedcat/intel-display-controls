use std::sync::{Arc, Mutex};

use super::*;
use crate::hardware::Number;

/// A pretend computer that the test can change behind the keeper's back.
struct World {
    user: Option<u32>,
    displays: Vec<Display>,
    writes: Vec<Change>,
    refuse: Option<String>,
    disk: Saved,
    disk_full: bool,
}

#[derive(Clone)]
struct Shared(Arc<Mutex<World>>);

impl Shared {
    fn change(&self, f: impl FnOnce(&mut World)) {
        f(&mut self.0.lock().unwrap());
    }
    fn read<T>(&self, f: impl FnOnce(&World) -> T) -> T {
        f(&self.0.lock().unwrap())
    }
    fn matrix(&self) -> Option<Vec<u8>> {
        self.read(|w| w.displays[0].matrix.clone().unwrap())
    }
    fn number(&self, key: &str) -> u64 {
        self.read(|w| w.displays[0].numbers[key].value)
    }
    fn writes(&self) -> usize {
        self.read(|w| w.writes.len())
    }
}

impl Hardware for Shared {
    fn scan(&mut self, _: u32) -> Result<Vec<Display>, String> {
        Ok(self.read(|w| w.displays.clone()))
    }
    fn apply(&mut self, _: u32, connector: &str, changes: &[Change]) -> Result<(), String> {
        let w = &mut *self.0.lock().unwrap();
        if let Some(why) = &w.refuse {
            return Err(why.clone());
        }
        let d = w.displays.iter_mut().find(|d| d.connector == connector).unwrap();
        for change in changes {
            match change.clone() {
                Change::Matrix(m) => d.matrix = Some(m),
                Change::Curve(c) => d.curve = Some(c),
                Change::Number(key, v) => d.numbers.get_mut(key).unwrap().value = v,
            }
            w.writes.push(change.clone());
        }
        Ok(())
    }
}

impl Sessions for Shared {
    fn active_user(&mut self) -> Result<Option<u32>, String> {
        Ok(self.read(|w| w.user))
    }
}

impl Storage for Shared {
    fn load(&mut self) -> Result<Saved, String> {
        Ok(self.read(|w| w.disk.clone()))
    }
    fn save(&mut self, saved: &Saved) -> Result<(), String> {
        let w = &mut *self.0.lock().unwrap();
        if w.disk_full {
            return Err("disk full".into());
        }
        w.disk = saved.clone();
        Ok(())
    }
}

const ME: u32 = 1000;

fn panel() -> Display {
    let choices = |v: &[u64]| v.iter().map(|v| (*v, format!("value {v}"))).collect();
    Display {
        id: "PANEL".into(),
        connector: "eDP-1".into(),
        name: "Panel".into(),
        matrix: Some(None),
        curve: Some(None),
        curve_size: 129,
        numbers: BTreeMap::from([
            ("depth", Number { value: 12, choices: choices(&[6, 8, 10, 12]) }),
            ("filter", Number { value: 0, choices: choices(&[0, 1]) }),
        ]),
    }
}

struct Test {
    world: Shared,
    keeper: Keeper,
    now: Instant,
}

impl Test {
    fn new() -> Self {
        Self::with_disk(Saved::default())
    }
    fn with_disk(disk: Saved) -> Self {
        let world = Shared(Arc::new(Mutex::new(World {
            user: Some(ME),
            displays: vec![panel()],
            writes: Vec::new(),
            refuse: None,
            disk,
            disk_full: false,
        })));
        let keeper = start(&world);
        Self { world, keeper, now: Instant::now() }
    }
    /// Lets time pass the way the main loop does.
    fn seconds(&mut self, n: u32) {
        for _ in 0..n {
            self.now += Duration::from_secs(1);
            self.keeper.tick(self.now);
        }
    }
    fn ask(&mut self, request: Request) -> Result<Report, String> {
        self.keeper.handle(ME, request, self.now)
    }
    fn set(&mut self, key: &str, value: f64) -> Result<Report, String> {
        self.ask(Request::Set { monitor: "PANEL".into(), key: key.into(), value })
    }
    fn try_depth(&mut self, value: f64) -> Result<Report, String> {
        self.ask(Request::Try { monitor: "PANEL".into(), key: "depth".into(), value })
    }
    fn reset(&mut self) -> Report {
        self.ask(Request::Reset { monitor: "PANEL".into() }).unwrap()
    }
}

fn start(world: &Shared) -> Keeper {
    Keeper::new(Box::new(world.clone()), Box::new(world.clone()), Box::new(world.clone()))
}

#[test]
fn an_untouched_monitor_is_never_written() {
    let mut t = Test::new();
    t.world.change(|w| w.displays[0].matrix = Some(Some(vec![7; 72])));
    t.seconds(5);
    assert_eq!(t.world.writes(), 0);
    assert_eq!(t.keeper.next_check(), None);
}

#[test]
fn a_slider_changes_the_picture_and_is_saved_once_it_rests() {
    let mut t = Test::new();
    let report = t.set("saturation", 150.0).unwrap();
    assert!(t.world.matrix().is_some());
    assert!(report.monitors[0].changed && report.problems.is_empty());
    assert_eq!(report.monitors[0].settings[0].value, 150.0);
    assert!(t.world.read(|w| w.disk.users.is_empty()));
    t.seconds(1);
    assert_eq!(t.world.read(|w| w.disk.users[&ME]["PANEL"]["saturation"]), 150.0);
    let writes = t.world.writes();
    t.seconds(30);
    assert_eq!(t.world.writes(), writes, "nothing to do, nothing written");
}

#[test]
fn what_gnome_removes_comes_back() {
    let mut t = Test::new();
    t.set("saturation", 150.0).unwrap();
    let ours = t.world.matrix();
    t.seconds(20);
    t.world.change(|w| w.displays[0].matrix = Some(None));
    t.seconds(1);
    assert_eq!(t.world.matrix(), ours);
    assert!(t.ask(Request::State).unwrap().problems.is_empty());
}

#[test]
fn a_fight_over_the_picture_slows_down_and_ends_by_itself() {
    let mut t = Test::new();
    t.set("saturation", 150.0).unwrap();
    let before = t.world.writes();
    for _ in 0..60 {
        t.world.change(|w| w.displays[0].matrix = Some(None));
        t.seconds(1);
    }
    let writes = t.world.writes() - before;
    assert!(writes < 15, "{writes} writes in a minute");
    assert!(t.ask(Request::State).unwrap().problems[0].contains("another program"));
    t.seconds(130);
    assert!(t.world.matrix().is_some());
    assert!(t.ask(Request::State).unwrap().problems.is_empty());
}

#[test]
fn saved_values_return_after_a_restart() {
    let mut t = Test::new();
    t.set("saturation", 150.0).unwrap();
    t.set("filter", 1.0).unwrap();
    t.seconds(1);
    let ours = t.world.matrix();
    t.world.change(|w| w.displays = vec![panel()]);
    t.keeper = start(&t.world);
    t.seconds(1);
    assert_eq!(t.world.matrix(), ours);
    assert_eq!(t.world.number("filter"), 1);
}

#[test]
fn a_failure_is_reported_retried_with_pauses_and_clears_by_itself() {
    let mut t = Test::new();
    t.world.change(|w| w.refuse = Some("no".into()));
    let report = t.set("hue", 90.0).unwrap();
    assert_eq!(report.problems, ["Hue could not be applied: no"]);
    t.seconds(3);
    t.world.change(|w| w.refuse = None);
    t.seconds(64);
    assert!(t.world.matrix().is_some());
    assert!(t.ask(Request::State).unwrap().problems.is_empty());
}

#[test]
fn only_the_user_at_the_screen_may_ask() {
    let mut t = Test::new();
    assert!(t.keeper.handle(1001, Request::State, t.now).is_err());
    let set = Request::Set { monitor: "PANEL".into(), key: "hue".into(), value: 90.0 };
    assert!(t.keeper.handle(0, set, t.now).is_err());
    t.world.change(|w| w.user = None);
    assert!(t.set("hue", 90.0).is_err());
    assert_eq!(t.world.writes(), 0);
}

#[test]
fn values_outside_the_range_are_refused() {
    let mut t = Test::new();
    for (key, value) in [
        ("saturation", 201.0),
        ("saturation", f64::NAN),
        ("gamma", 0.0),
        ("filter", 2.0),
        ("filter", 0.5),
        ("aspect", 0.0),
        ("CTM", 1.0),
        ("depth", 8.0),
    ] {
        assert!(t.set(key, value).is_err(), "{key} {value}");
    }
    assert_eq!(t.world.writes(), 0);
    assert!(t.world.read(|w| w.disk.users.is_empty()));
}

#[test]
fn another_user_gets_a_normal_picture_and_the_first_one_theirs_again() {
    let mut t = Test::new();
    t.set("saturation", 150.0).unwrap();
    t.set("filter", 1.0).unwrap();
    let ours = t.world.matrix();
    t.world.change(|w| w.user = Some(1001));
    t.seconds(1);
    assert_eq!((t.world.matrix(), t.world.number("filter")), (None, 0));
    t.world.change(|w| w.user = Some(ME));
    t.seconds(1);
    assert_eq!((t.world.matrix(), t.world.number("filter")), (ours, 1));
}

#[test]
fn a_trial_without_an_answer_goes_back() {
    let mut t = Test::new();
    let report = t.try_depth(8.0).unwrap();
    assert_eq!((t.world.number("depth"), report.trial[0].seconds_left), (8, 15));
    assert_eq!(t.world.read(|w| w.disk.originals["PANEL"]["depth"]), 12, "saved beforehand");
    t.seconds(14);
    assert_eq!(t.world.number("depth"), 8);
    t.seconds(2);
    assert_eq!(t.world.number("depth"), 12);
    t.seconds(1);
    assert_eq!(t.world.read(|w| w.disk.clone()), Saved::default());
}

#[test]
fn a_kept_trial_stays_and_reset_brings_the_original_back() {
    let mut t = Test::new();
    let id = t.try_depth(8.0).unwrap().trial[0].id;
    for _ in 0..3 {
        let report = t.ask(Request::Settle { trial: id, keep: true }).unwrap();
        assert!(report.trial.is_empty() && report.monitors[0].changed);
    }
    t.seconds(30);
    assert_eq!(t.world.number("depth"), 8);
    let report = t.reset();
    assert_eq!(t.world.number("depth"), 12);
    assert!(!report.monitors[0].changed);
    t.seconds(1);
    assert_eq!(t.world.read(|w| w.disk.clone()), Saved::default());
}

#[test]
fn going_back_returns_to_the_kept_value_not_the_original() {
    let mut t = Test::new();
    let id = t.try_depth(8.0).unwrap().trial[0].id;
    t.ask(Request::Settle { trial: id, keep: true }).unwrap();
    let id = t.try_depth(6.0).unwrap().trial[0].id;
    t.ask(Request::Settle { trial: id, keep: false }).unwrap();
    assert_eq!(t.world.number("depth"), 8);
}

#[test]
fn a_second_trial_waits_for_the_first_and_an_old_answer_does_nothing() {
    let mut t = Test::new();
    let id = t.try_depth(8.0).unwrap().trial[0].id;
    assert!(t.try_depth(6.0).is_err());
    t.ask(Request::Settle { trial: id + 1, keep: true }).unwrap();
    assert_eq!(t.ask(Request::State).unwrap().trial.len(), 1);
}

#[test]
fn a_crash_during_a_trial_goes_back_at_the_next_start() {
    let mut t = Test::new();
    t.try_depth(8.0).unwrap();
    t.keeper = start(&t.world);
    t.seconds(1);
    assert_eq!(t.world.number("depth"), 12);
}

#[test]
fn a_refused_trial_changes_nothing_and_is_not_retried() {
    let mut t = Test::new();
    t.world.change(|w| w.refuse = Some("no".into()));
    assert!(t.try_depth(8.0).unwrap_err().contains("Color depth limit could not be changed: no"));
    t.world.change(|w| w.refuse = None);
    t.seconds(5);
    assert_eq!(t.world.writes(), 0);
    assert_eq!(t.world.read(|w| w.disk.clone()), Saved::default());
}

#[test]
fn no_trial_when_the_way_back_cannot_be_saved() {
    let mut t = Test::new();
    t.world.change(|w| w.disk_full = true);
    assert!(t.try_depth(8.0).is_err());
    assert_eq!(t.world.number("depth"), 12);
}

#[test]
fn unplugging_ends_the_trial_and_plugging_in_restores() {
    let mut t = Test::new();
    t.try_depth(8.0).unwrap();
    let mut unplugged = Vec::new();
    t.world.change(|w| unplugged = std::mem::take(&mut w.displays));
    t.seconds(1);
    assert!(t.ask(Request::State).unwrap().trial.is_empty());
    t.world.change(|w| w.displays = unplugged);
    t.seconds(1);
    assert_eq!(t.world.number("depth"), 12);
}

#[test]
fn reset_clears_everything_and_leaves_no_trace() {
    let mut t = Test::new();
    t.set("saturation", 0.0).unwrap();
    t.set("gamma", 1.5).unwrap();
    t.set("filter", 1.0).unwrap();
    let report = t.reset();
    assert_eq!(t.world.read(|w| w.displays[0].clone()), panel());
    assert!(!report.monitors[0].changed);
    t.seconds(1);
    assert_eq!(t.world.read(|w| w.disk.clone()), Saved::default());
    assert_eq!(t.keeper.next_check(), None);
}

#[test]
fn a_reset_that_failed_is_finished_after_a_restart() {
    let mut t = Test::new();
    t.set("saturation", 0.0).unwrap();
    t.world.change(|w| w.refuse = Some("no".into()));
    assert!(t.reset().problems[0].contains("Reset could not be applied"));
    t.world.change(|w| w.refuse = None);
    t.keeper = start(&t.world);
    t.seconds(2);
    assert_eq!(t.world.matrix(), None);
    assert_eq!(t.world.read(|w| w.disk.clone()), Saved::default());
}

#[test]
fn a_slider_moved_back_to_normal_leaves_no_trace() {
    let mut t = Test::new();
    t.set("saturation", 150.0).unwrap();
    let report = t.set("saturation", 100.0).unwrap();
    assert!(!report.monitors[0].changed);
    t.seconds(1);
    assert_eq!(t.world.matrix(), None);
    assert_eq!(t.world.read(|w| w.disk.clone()), Saved::default());
}

#[test]
fn a_failed_save_is_reported_and_retried() {
    let mut t = Test::new();
    t.world.change(|w| w.disk_full = true);
    t.set("saturation", 150.0).unwrap();
    t.seconds(2);
    assert_eq!(t.ask(Request::State).unwrap().problems, ["disk full"]);
    t.world.change(|w| w.disk_full = false);
    t.seconds(70);
    assert!(t.ask(Request::State).unwrap().problems.is_empty());
    assert_eq!(t.world.read(|w| w.disk.users.len()), 1);
}

#[test]
fn four_quick_clears_do_not_delay_the_picture() {
    let mut t = Test::new();
    t.set("saturation", 150.0).unwrap();
    for _ in 0..4 {
        t.seconds(6);
        t.world.change(|w| w.displays[0].matrix = Some(None));
    }
    t.seconds(4);
    assert!(t.world.matrix().is_some());
    assert!(t.ask(Request::State).unwrap().problems.is_empty());
}

#[test]
fn values_below_zero_stay_apart() {
    let mut t = Test::new();
    let (dvi, off) = (-2i64 as u64, -1i64 as u64);
    let choices = [(dvi, "dvi"), (off, "off"), (0, "auto"), (1, "on")];
    let choices = choices.map(|(v, n)| (v, n.to_owned())).to_vec();
    t.world.change(|w| {
        w.displays[0].numbers.insert("audio", Number { value: 0, choices });
    });
    for (value, raw, name) in [(-2.0, dvi, "dvi"), (-1.0, off, "off")] {
        let attempt = Request::Try { monitor: "PANEL".into(), key: "audio".into(), value };
        let report = t.ask(attempt).unwrap();
        assert_eq!((t.world.number("audio"), report.trial[0].value_name.as_str()), (raw, name));
        let settle = Request::Settle { trial: report.trial[0].id, keep: true };
        t.ask(settle).unwrap();
        t.seconds(1);
        assert_eq!(t.world.number("audio"), raw);
    }
    t.reset();
    assert_eq!(t.world.number("audio"), 0);
}

#[test]
fn keep_counts_for_as_long_as_the_question_is_open() {
    let mut t = Test::new();
    let id = t.try_depth(8.0).unwrap().trial[0].id;
    t.now += Duration::from_secs(16);
    t.ask(Request::Settle { trial: id, keep: true }).unwrap();
    t.seconds(5);
    assert_eq!(t.world.number("depth"), 8);
}
