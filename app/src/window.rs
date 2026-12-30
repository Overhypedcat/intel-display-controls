//! The main window and the dialog that asks whether to keep a change.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};

use adw::prelude::*;
use futures_lite::StreamExt;
use gtk::glib;
use idc_core::{
    message::{Monitor, Report, Setting, Trial},
    settings::{Part, choice_by_key, label, slider_by_key},
};
use zbus::Connection;

use crate::{
    gnome::{self, Gnome, Owned, OwnedSetting},
    row::{Columns, Row},
    service::Service,
};

const LONGEST_PAUSE: Duration = Duration::from_secs(15);

/// What a row looks like, apart from its value.
type Shape = Vec<(String, Vec<String>)>;

struct Question {
    trial: u32,
    dialog: adw::AlertDialog,
}

struct Ui {
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    title: adw::WindowTitle,
    chooser: gtk::DropDown,
    header: adw::HeaderBar,
    reset: gtk::Button,
    banner: adw::Banner,
    pages: gtk::Stack,
    viewport: gtk::Viewport,
    empty: adw::StatusPage,
    left: gtk::Box,
    right: gtk::Box,

    service: RefCell<Option<Service>>,
    gnome: RefCell<Option<Gnome>>,
    report: RefCell<Report>,
    gnome_state: RefCell<Option<gnome::State>>,
    /// Why the service or GNOME cannot be reached right now.
    unreachable: RefCell<Vec<String>>,
    /// The id of the monitor shown.
    selected: RefCell<String>,
    rows: RefCell<BTreeMap<String, Row>>,
    shape: RefCell<Option<(String, Shape)>>,
    names: RefCell<Vec<(String, String)>>,
    quiet_chooser: Cell<bool>,

    /// The newest value of each setting that was not sent yet.
    waiting: RefCell<BTreeMap<(String, String), f64>>,
    /// The setting being sent right now.
    sending: RefCell<Option<(String, String)>>,
    /// A change that has to be settled before the next one.
    busy: Cell<bool>,
    /// The row to give the keyboard back to once it can be used again.
    refocus: RefCell<Option<String>>,
    toast: RefCell<Option<(String, adw::Toast)>>,
    page_moving: Rc<Cell<bool>>,
    question: RefCell<Option<Question>>,
    wake: async_channel::Sender<()>,
}

pub fn open(app: &adw::Application) {
    let (wake, woken) = async_channel::bounded(1);
    let ui = Rc::new(build(app, wake));

    ui.reset.connect_clicked(glib::clone!(
        #[weak]
        ui,
        move |_| ui.reset()
    ));
    ui.chooser.connect_selected_notify(glib::clone!(
        #[weak]
        ui,
        move |chooser| {
            if !ui.quiet_chooser.get()
                && let Some((id, _)) = ui.names.borrow().get(chooser.selected() as usize)
            {
                ui.selected.replace(id.clone());
            } else {
                return;
            }
            ui.show();
        }
    ));
    // The window owns its state and lets go of it when it is closed.
    let task = glib::spawn_future_local(follow(Rc::downgrade(&ui), woken));
    ui.window.connect_destroy(move |_| task.abort());
    let window = ui.window.clone();
    let owner = RefCell::new(Some(ui));
    window.connect_destroy(move |_| drop(owner.take()));
    window.present();
}

fn build(app: &adw::Application, wake: async_channel::Sender<()>) -> Ui {
    let title = adw::WindowTitle::new("Intel Display Controls", "");
    let chooser = gtk::DropDown::builder().tooltip_text("Monitor").build();
    let reset = gtk::Button::builder().label("Reset").sensitive(false).build();
    let header = adw::HeaderBar::builder().title_widget(&title).build();
    // A click on a button that is switched off lands on what is behind it, and
    // two of them on a title bar maximize the window. This catches them.
    let around_reset = gtk::Box::default();
    around_reset.append(&reset);
    let catch = gtk::GestureClick::new();
    let button = reset.downgrade();
    catch.connect_pressed(move |catch, _, _, _| {
        if button.upgrade().is_some_and(|b| !b.is_sensitive()) {
            catch.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    around_reset.add_controller(catch);
    header.pack_end(&around_reset);

    let banner = adw::Banner::builder().use_markup(false).build();
    let column = || gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(24).build();
    let (left, right) = (column(), column());
    for side in [&left, &right] {
        side.set_hexpand(true);
    }
    let columns = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(12)
        .margin_end(12)
        .build();
    columns.append(&left);
    columns.append(&right);
    let clamp = adw::Clamp::builder().maximum_size(640).child(&columns).build();
    let viewport = gtk::Viewport::builder().child(&clamp).scroll_to_focus(true).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&viewport)
        .build();
    let page_moving = Rc::new(Cell::new(false));
    let moving = page_moving.clone();
    scroller.vadjustment().connect_value_changed(move |_| moving.set(true));
    let empty = adw::StatusPage::builder().icon_name("video-display-symbolic").build();
    let pages = gtk::Stack::builder().vhomogeneous(false).build();
    pages.add_named(&gtk::Box::default(), Some("start"));
    pages.add_named(&scroller, Some("settings"));
    pages.add_named(&empty, Some("empty"));

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&pages));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.add_top_bar(&banner);
    view.set_content(Some(&toasts));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Intel Display Controls")
        .default_width(560)
        .default_height(760)
        .width_request(360)
        .height_request(300)
        .content(&view)
        .build();

    // Measured on the window, which stands still while the page moves.
    let pointer = gtk::EventControllerMotion::new();
    pointer.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (moving, last) = (page_moving.clone(), Cell::new((f64::NAN, f64::NAN)));
    pointer.connect_motion(move |_, x, y| {
        if last.replace((x, y)) != (x, y) {
            moving.set(false);
        }
    });
    window.add_controller(pointer);

    // A wide window shows the two halves next to each other.
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MinWidth,
        880.0,
        adw::LengthUnit::Sp,
    ));
    wide.add_setter(&columns, "orientation", Some(&gtk::Orientation::Horizontal.to_value()));
    wide.add_setter(&columns, "homogeneous", Some(&true.to_value()));
    wide.add_setter(&clamp, "maximum-size", Some(&i32::MAX.to_value()));
    window.add_breakpoint(wide);

    Ui {
        window,
        toasts,
        title,
        chooser,
        header,
        reset,
        banner,
        pages,
        viewport,
        empty,
        left,
        right,
        service: RefCell::default(),
        gnome: RefCell::default(),
        report: RefCell::default(),
        gnome_state: RefCell::default(),
        unreachable: RefCell::default(),
        selected: RefCell::default(),
        rows: RefCell::default(),
        shape: RefCell::default(),
        names: RefCell::default(),
        quiet_chooser: Cell::default(),
        waiting: RefCell::default(),
        sending: RefCell::default(),
        busy: Cell::default(),
        refocus: RefCell::default(),
        toast: RefCell::default(),
        page_moving,
        question: RefCell::default(),
        wake,
    }
}

/// Keeps the window up to date for as long as it is open. Asks again at every
/// sign of a change, and with growing pauses while something is unreachable.
async fn follow(ui: std::rc::Weak<Ui>, woken: async_channel::Receiver<()>) {
    let mut pause = Duration::from_secs(1);
    loop {
        let Some(this) = ui.upgrade() else { return };
        let reachable = this.refresh().await;
        drop(this);
        if reachable {
            pause = Duration::from_secs(1);
            if woken.recv().await.is_err() {
                return;
            }
        } else {
            let _ = glib::future_with_timeout(pause, woken.recv()).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }
}

impl Ui {
    async fn refresh(self: &Rc<Self>) -> bool {
        let mut problems = Vec::new();
        match self.ask_service().await {
            Ok(report) => {
                self.report.replace(report);
            }
            Err(e) => {
                self.report.replace(Report::default());
                problems.push(format!("The display service cannot be reached: {e}"));
            }
        }
        match self.ask_gnome().await {
            Ok(state) => {
                self.gnome_state.replace(Some(state));
            }
            Err(e) => {
                self.gnome_state.replace(None);
                problems.push(format!("GNOME does not tell its display settings: {e}"));
            }
        }
        let reachable = problems.is_empty();
        if *self.unreachable.borrow() != problems {
            for problem in &problems {
                eprintln!("{problem}");
            }
        }
        self.unreachable.replace(problems);
        self.show();
        reachable
    }

    async fn ask_service(self: &Rc<Self>) -> Result<Report, String> {
        let known = self.service.borrow().clone();
        let service = match known {
            Some(service) => service,
            None => {
                let connect = async {
                    let service = Service::connect(&Connection::system().await?).await?;
                    let changed = service.proxy().receive_signal("Changed").await?;
                    let owner = service.proxy().receive_owner_changed().await?;
                    self.wake_on(changed.map(|_| ()));
                    self.wake_on(owner.map(|_| ()));
                    zbus::Result::Ok(service)
                };
                let service = connect.await.map_err(|e| crate::service::reason(&e))?;
                self.service.replace(Some(service.clone()));
                service
            }
        };
        service.state().await
    }

    async fn ask_gnome(self: &Rc<Self>) -> Result<gnome::State, String> {
        let known = self.gnome.borrow().clone();
        let gnome = match known {
            Some(gnome) => gnome,
            None => {
                let connect = async {
                    let gnome = Gnome::connect(&Connection::session().await?).await?;
                    let changed = gnome.proxy().receive_signal("MonitorsChanged").await?;
                    self.wake_on(changed.map(|_| ()));
                    zbus::Result::Ok(gnome)
                };
                let gnome = connect.await.map_err(|e| crate::service::reason(&e))?;
                self.gnome.replace(Some(gnome.clone()));
                gnome
            }
        };
        gnome.state().await.map_err(|e| crate::service::reason(&e))
    }

    fn wake_on(&self, mut signs: impl StreamExt<Item = ()> + Unpin + 'static) {
        let wake = self.wake.clone();
        glib::spawn_future_local(async move {
            while signs.next().await.is_some() {
                // A full channel means that a refresh is due anyway.
                if let Err(async_channel::TrySendError::Closed(())) = wake.try_send(()) {
                    return;
                }
            }
        });
    }

    fn wake(&self) {
        let _ = self.wake.try_send(());
    }

    /// Brings the whole window in line with what is known.
    fn show(self: &Rc<Self>) {
        self.show_names();
        let monitor = self.monitor();
        let problems: Vec<String> =
            self.unreachable.borrow().iter().chain(&self.report.borrow().problems).cloned().collect();

        let owned = self.owned_settings();
        if let Some(monitor) = &monitor {
            self.show_rows(monitor, &owned);
            self.pages.set_visible_child_name("settings");
            self.banner.set_title(&problems.join("\n"));
            self.banner.set_revealed(!problems.is_empty());
        } else {
            self.shape.replace(None);
            let title =
                if problems.is_empty() { "No monitor to adjust" } else { "Nothing can be adjusted right now" };
            self.empty.set_title(title);
            // The description takes markup, the reason is plain text.
            self.empty.set_description(Some(&glib::markup_escape_text(&problems.join("\n"))));
            self.pages.set_visible_child_name("empty");
            self.banner.set_revealed(false);
        }
        self.show_question();

        let idle = !self.busy.get() && self.report.borrow().trial.is_empty();
        let changed = monitor.is_some_and(|m| m.changed)
            || owned.iter().any(|s| s.value != s.kind.normal());
        self.reset.set_sensitive(changed && idle);
        for (key, row) in &*self.rows.borrow() {
            if waits_for_answer(key) {
                row.widget.set_sensitive(idle);
            }
        }
        if idle {
            self.viewport.set_scroll_to_focus(true);
        }
        if idle
            && let Some(key) = self.refocus.take()
            && let Some(row) = self.rows.borrow().get(&key)
        {
            row.widget.grab_focus();
        }
    }

    fn show_names(&self) {
        let names: Vec<(String, String)> = {
            let (report, state) = (self.report.borrow(), self.gnome_state.borrow());
            let name = |m: &Monitor| {
                state
                    .as_ref()
                    .and_then(|s| gnome::display_name(s, &m.connector))
                    .unwrap_or_else(|| m.name.clone())
            };
            let plain: Vec<String> = report.monitors.iter().map(name).collect();
            let twice = |n: &String| plain.iter().filter(|p| *p == n).count() > 1;
            let shown = report.monitors.iter().zip(&plain).map(|(m, n)| {
                let n = if twice(n) { format!("{n} ({})", m.connector) } else { n.clone() };
                (m.id.clone(), n)
            });
            shown.collect()
        };
        if !names.iter().any(|(id, _)| *id == *self.selected.borrow()) {
            let first = names.first().map_or(String::new(), |(id, _)| id.clone());
            self.selected.replace(first);
        }
        let selected = self.selected.borrow().clone();
        let position = names.iter().position(|(id, _)| *id == selected);

        self.quiet_chooser.set(true);
        if *self.names.borrow() != names {
            let list: Vec<&str> = names.iter().map(|(_, n)| n.as_str()).collect();
            self.chooser.set_model(Some(&gtk::StringList::new(&list)));
            if names.len() > 1 {
                self.header.set_title_widget(Some(&self.chooser));
            } else {
                let title = names.first().map_or("Intel Display Controls", |(_, n)| n);
                self.title.set_title(title);
                self.header.set_title_widget(Some(&self.title));
            }
            self.names.replace(names);
        }
        self.chooser.set_selected(position.map_or(gtk::INVALID_LIST_POSITION, |p| p as u32));
        self.quiet_chooser.set(false);
    }

    fn monitor(&self) -> Option<Monitor> {
        let selected = self.selected.borrow();
        self.report.borrow().monitors.iter().find(|m| m.id == *selected).cloned()
    }

    fn owned_settings(&self) -> Vec<OwnedSetting> {
        match (&*self.gnome_state.borrow(), self.monitor()) {
            (Some(state), Some(monitor)) => gnome::settings(state, &monitor.connector),
            _ => Vec::new(),
        }
    }

    fn show_rows(self: &Rc<Self>, monitor: &Monitor, owned: &[OwnedSetting]) {
        let names = |c: &[idc_core::message::ChoiceValue]| c.iter().map(|c| c.name.clone()).collect();
        let shape: Shape = monitor
            .settings
            .iter()
            .map(|s| (s.key.clone(), names(&s.choices)))
            .chain(owned.iter().map(|s| (s.kind.key().to_owned(), names(&s.choices))))
            .collect();
        let shape = Some((monitor.id.clone(), shape));
        // The rows stay the same objects while only values change, so a slider
        // is never pulled away from under the pointer.
        if *self.shape.borrow() != shape {
            self.build_rows(monitor, owned);
            self.shape.replace(shape);
        }
        let rows = self.rows.borrow();
        for setting in &monitor.settings {
            if !self.is_moving(&monitor.id, &setting.key)
                && let Some(row) = rows.get(&setting.key)
            {
                row.show(setting.value);
            }
        }
        for setting in owned {
            if let Some(row) = rows.get(setting.kind.key()) {
                row.show(setting.value.into());
            }
        }
    }

    /// The user is ahead of what the service knows.
    fn is_moving(&self, monitor: &str, key: &str) -> bool {
        let id = (monitor.to_owned(), key.to_owned());
        self.waiting.borrow().contains_key(&id) || *self.sending.borrow() == Some(id)
    }

    fn build_rows(self: &Rc<Self>, monitor: &Monitor, owned: &[OwnedSetting]) {
        for side in [&self.left, &self.right] {
            while let Some(child) = side.first_child() {
                side.remove(&child);
            }
        }
        let columns = Columns::new(self.page_moving.clone());
        let mut rows = BTreeMap::new();
        for (title, part) in [("Color", Part::Matrix), ("Light", Part::Curve)] {
            let group = adw::PreferencesGroup::builder().title(title).build();
            let sliders = monitor.settings.iter().filter_map(|s| slider_by_key(&s.key));
            let mut any = false;
            for slider in sliders.filter(|s| s.part == part) {
                let row = Row::slider(slider, &columns, self.on_change(&monitor.id, slider.key));
                group.add(&row.widget);
                rows.insert(slider.key.to_owned(), row);
                any = true;
            }
            if any {
                self.left.append(&group);
            }
        }

        let signal = adw::PreferencesGroup::builder().title("Signal").build();
        let mut add = |key: &str, row: Row| {
            signal.add(&row.widget);
            rows.insert(key.to_owned(), row);
        };
        let choice = |key: &str| -> Option<Row> {
            let setting: &Setting = monitor.settings.iter().find(|s| s.key == key)?;
            Some(Row::choice(label(key), &setting.choices, self.on_change(&monitor.id, key)))
        };
        let gnome_choice = |kind: Owned| -> Option<Row> {
            let setting = owned.iter().find(|s| s.kind == kind)?;
            let (ui, connector) = (Rc::downgrade(self), monitor.connector.clone());
            Some(Row::choice(kind.label(), &setting.choices, move |value| {
                if let Some(ui) = ui.upgrade() {
                    ui.change_in_gnome(connector.clone(), vec![(kind, value as u32)]);
                }
            }))
        };
        let order = [
            (Owned::Range.key(), gnome_choice(Owned::Range)),
            ("depth", choice("depth")),
            ("scaling", choice("scaling")),
            ("filter", choice("filter")),
            (Owned::ColorMode.key(), gnome_choice(Owned::ColorMode)),
            (Owned::VariableRate.key(), gnome_choice(Owned::VariableRate)),
            ("aspect", choice("aspect")),
            ("content", choice("content")),
            ("audio", choice("audio")),
        ];
        let mut any = false;
        for (key, row) in order {
            if let Some(row) = row {
                add(key, row);
                any = true;
            }
        }
        if any {
            self.right.append(&signal);
        }
        self.right.set_visible(any);
        self.left.set_visible(self.left.first_child().is_some());
        self.rows.replace(rows);
    }

    fn on_change(self: &Rc<Self>, monitor: &str, key: &str) -> impl Fn(f64) + 'static {
        let (ui, monitor, key) = (Rc::downgrade(self), monitor.to_owned(), key.to_owned());
        move |value| {
            let Some(ui) = ui.upgrade() else { return };
            if choice_by_key(&key).is_some_and(|c| c.trial) {
                ui.start_trial(monitor.clone(), key.clone(), value);
            } else {
                ui.waiting.borrow_mut().insert((monitor.clone(), key.clone()), value);
                ui.send_waiting();
            }
        }
    }

    /// Sends one value after another. While one is on its way, newer values of
    /// the same setting replace each other, so the picture never lags behind.
    fn send_waiting(self: &Rc<Self>) {
        if self.sending.borrow().is_some() {
            return;
        }
        let Some(service) = self.service.borrow().clone() else { return };
        let ui = self.clone();
        let Some(first) = ui.next_waiting() else { return };
        glib::spawn_future_local(async move {
            let mut next = Some(first);
            while let Some(((monitor, key), value)) = next {
                match service.set(&monitor, &key, value).await {
                    Ok(report) => {
                        ui.untell();
                        ui.report.replace(report);
                    }
                    Err(e) => {
                        ui.tell(&format!("{} was not changed: {e}", label(&key)));
                        ui.wake();
                    }
                }
                next = ui.next_waiting();
                ui.show();
            }
        });
    }

    fn next_waiting(&self) -> Option<((String, String), f64)> {
        let next = self.waiting.borrow_mut().pop_first();
        self.sending.replace(next.as_ref().map(|(id, _)| id.clone()));
        next
    }

    fn start_trial(self: &Rc<Self>, monitor: String, key: String, value: f64) {
        self.exclusive(async move |ui, service| {
            match service.start_trial(&monitor, &key, value).await {
                Ok(report) => {
                    ui.untell();
                    ui.report.replace(report);
                }
                Err(e) => {
                    ui.tell(&e);
                    ui.wake();
                }
            }
        });
    }

    fn reset(self: &Rc<Self>) {
        let Some(monitor) = self.monitor() else { return };
        let changes: Vec<(Owned, u32)> = self
            .owned_settings()
            .iter()
            .filter(|s| s.value != s.kind.normal())
            .map(|s| (s.kind, s.kind.normal()))
            .collect();
        self.waiting.borrow_mut().retain(|(id, _), _| *id != monitor.id);
        self.exclusive(async move |ui, service| {
            let mut errors = Vec::new();
            match service.reset(&monitor.id).await {
                Ok(report) => {
                    ui.report.replace(report);
                }
                Err(e) => errors.push(format!("The monitor was not reset: {e}")),
            }
            if !changes.is_empty() {
                errors.extend(ui.ask_gnome_to_change(&monitor.connector, &changes).await.err());
            }
            ui.tell_outcome(&errors);
            ui.wake();
        });
    }

    fn change_in_gnome(self: &Rc<Self>, connector: String, changes: Vec<(Owned, u32)>) {
        self.exclusive(async move |ui, _| {
            let error = ui.ask_gnome_to_change(&connector, &changes).await.err();
            ui.tell_outcome(error.as_slice());
            ui.wake();
        });
    }

    async fn ask_gnome_to_change(
        &self,
        connector: &str,
        changes: &[(Owned, u32)],
    ) -> Result<(), String> {
        let gnome = self.gnome.borrow().clone();
        let result = match gnome {
            Some(gnome) => gnome.change(connector, changes).await,
            None => Err("GNOME cannot be reached".into()),
        };
        result.map_err(|e| {
            let names: Vec<_> = changes.iter().map(|c| c.0.label()).collect();
            format!("GNOME did not change {}: {e}", names.join(", "))
        })
    }

    /// An action has one outcome, so that a part that worked does not hide the
    /// error of a part that failed.
    fn tell_outcome(self: &Rc<Self>, errors: &[String]) {
        match outcome(errors) {
            Some(text) => self.tell(&text),
            None => self.untell(),
        }
    }

    /// Runs one action at a time; further clicks are ignored until it is done.
    fn exclusive<F>(self: &Rc<Self>, action: F)
    where
        F: AsyncFnOnce(&Rc<Self>, Service) + 'static,
    {
        let service = self.service.borrow().clone();
        let Some(service) = service.filter(|_| !self.busy.get()) else {
            self.show();
            return;
        };
        self.busy.set(true);
        let ui = self.clone();
        ui.show_busy();
        glib::spawn_future_local(async move {
            action(&ui, service).await;
            ui.busy.set(false);
            ui.show();
        });
    }

    fn show_busy(&self) {
        // Switching off the row with the focus moves the focus to the next one.
        // The page must not follow it, and the row gets the focus back later.
        self.viewport.set_scroll_to_focus(false);
        let focus = gtk::prelude::RootExt::focus(&self.window);
        let holder = self.rows.borrow().iter().find_map(|(key, row)| {
            let inside = focus.as_ref().is_some_and(|f| {
                f == row.widget.upcast_ref::<gtk::Widget>() || f.is_ancestor(&row.widget)
            });
            (inside && waits_for_answer(key)).then(|| key.clone())
        });
        if holder.is_some() {
            self.refocus.replace(holder);
        }
        self.reset.set_sensitive(false);
        for (key, row) in &*self.rows.borrow() {
            if waits_for_answer(key) {
                row.widget.set_sensitive(false);
            }
        }
    }

    /// A one-time failure. What keeps failing is shown in the banner instead.
    fn tell(self: &Rc<Self>, text: &str) {
        let shown = self.toast.borrow().as_ref().is_some_and(|(shown, _)| shown == text);
        if shown {
            return;
        }
        eprintln!("{text}");
        self.untell();
        // The title of a toast is cut off when it is long; this one wraps.
        let label = gtk::Label::builder().label(text).wrap(true).xalign(0.0).build();
        let toast = adw::Toast::builder().custom_title(&label).timeout(8).build();
        toast.connect_dismissed(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |toast| {
                ui.toast.borrow_mut().take_if(|(_, shown)| shown == toast);
            }
        ));
        self.toasts.add_toast(toast.clone());
        self.toast.replace(Some((text.to_owned(), toast)));
    }

    /// Something worked, so an earlier failure is over.
    fn untell(&self) {
        let old = self.toast.take();
        if let Some((_, toast)) = old {
            toast.dismiss();
        }
    }

    fn show_question(self: &Rc<Self>) {
        let trial = self.report.borrow().trial.first().cloned();
        let open = self.question.borrow().as_ref().map(|q| q.trial);
        if open == trial.as_ref().map(|t| t.id) {
            return;
        }
        if let Some(old) = self.question.take() {
            old.dialog.force_close();
        }
        if let Some(trial) = trial {
            let dialog = self.ask(&trial);
            self.question.replace(Some(Question { trial: trial.id, dialog }));
        }
    }

    fn ask(self: &Rc<Self>, trial: &Trial) -> adw::AlertDialog {
        let what = format!("{}: {}", label(&trial.key), trial.value_name);
        let dialog = adw::AlertDialog::new(Some("Keep this change?"), None);
        dialog.add_responses(&[("back", "Go back"), ("keep", "Keep")]);
        dialog.set_response_appearance("keep", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("back"));
        dialog.set_close_response("back");

        // The service counts on its own; this only shows it.
        let until = Instant::now() + Duration::from_secs(trial.seconds_left.into());
        let count = move |dialog: &adw::AlertDialog| {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f64().ceil();
            let unit = if left == 1.0 { "second" } else { "seconds" };
            dialog.set_body(&format!("{what}\nGoing back in {left} {unit}"));
            left > 0.0
        };
        count(&dialog);
        let shown = dialog.downgrade();
        let ui = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let (Some(dialog), Some(ui)) = (shown.upgrade(), ui.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if count(&dialog) {
                return glib::ControlFlow::Continue;
            }
            ui.wake();
            glib::ControlFlow::Break
        });

        let (ui, id) = (Rc::downgrade(self), trial.id);
        dialog.connect_response(None, move |_, response| {
            let Some(ui) = ui.upgrade() else { return };
            let current = ui.question.borrow().as_ref().is_some_and(|q| q.trial == id);
            if !current {
                return; // Closed because the time was up.
            }
            let keep = response == "keep";
            ui.exclusive(async move |ui, service| {
                match service.settle(id, keep).await {
                    Ok(report) => {
                        ui.untell();
                        ui.report.replace(report);
                    }
                    Err(e) => {
                        ui.tell(&format!("The answer did not reach the display service: {e}"));
                        ui.wake();
                    }
                }
            });
        });
        dialog.present(Some(&self.window));
        dialog
    }
}

/// Rows whose change has to be settled before the next one can start.
fn waits_for_answer(key: &str) -> bool {
    choice_by_key(key).is_some_and(|c| c.trial) || Owned::ALL.iter().any(|o| o.key() == key)
}

/// The message for an action of several parts, or nothing if all of them worked.
fn outcome(errors: &[String]) -> Option<String> {
    (!errors.is_empty()).then(|| errors.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_that_worked_does_not_hide_an_error() {
        let (a, b) = ("service".to_owned(), "GNOME".to_owned());
        assert_eq!(outcome(&[]), None);
        assert_eq!(outcome(&[a.clone()]).as_deref(), Some("service"));
        assert_eq!(outcome(&[a, b]).as_deref(), Some("service\nGNOME"));
    }
}
