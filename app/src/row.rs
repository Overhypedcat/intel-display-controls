//! One setting on the screen: a slider or a choice.

use std::{cell::Cell, rc::Rc};

use adw::prelude::*;
use gtk::glib;
use idc_core::{message::ChoiceValue, settings::Slider};

/// What all sliders share: columns that are in line, and the page they are on.
pub struct Columns {
    labels: gtk::SizeGroup,
    values: gtk::SizeGroup,
    /// The page moved and the pointer has not moved since, so the wheel belongs
    /// to the page, whatever arrives under the pointer.
    pub page_moving: Rc<Cell<bool>>,
}

impl Columns {
    pub fn new(page_moving: Rc<Cell<bool>>) -> Self {
        Self {
            page_moving,
            labels: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            values: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
        }
    }
}

enum Control {
    Slider { scale: gtk::Scale, slider: &'static Slider },
    Choice { combo: adw::ComboRow, values: Vec<f64> },
}

pub struct Row {
    pub widget: adw::PreferencesRow,
    control: Control,
    /// Set while the program itself moves the control.
    quiet: Rc<Cell<bool>>,
}

impl Row {
    pub fn slider(slider: &'static Slider, columns: &Columns, changed: impl Fn(f64) + 'static) -> Self {
        let label = gtk::Label::builder().label(slider.label).xalign(0.0).build();
        let scale =
            gtk::Scale::with_range(gtk::Orientation::Horizontal, slider.min, slider.max, slider.step);
        scale.set_hexpand(true);
        scale.set_width_request(120);
        scale.adjustment().set_page_increment(slider.step * 4.0);
        scale.add_mark(slider.normal, gtk::PositionType::Bottom, None);
        scale.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);
        let value = gtk::Label::builder().xalign(1.0).css_classes(["numeric"]).build();
        // As wide as the longest value, so the slider never moves under the pointer.
        let widest = [slider.min, slider.max].map(|v| slider.text(v).chars().count());
        value.set_width_chars(widest.into_iter().max().unwrap_or(0) as i32);
        columns.labels.add_widget(&label);
        columns.values.add_widget(&value);

        let line = gtk::Box::builder()
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        line.append(&label);
        line.append(&scale);
        line.append(&value);
        let widget = adw::PreferencesRow::builder()
            .title(slider.label)
            .activatable(false)
            .focusable(false)
            .child(&line)
            .build();

        let quiet = Rc::new(Cell::new(false));
        let last = Cell::new(f64::NAN);
        let silent = quiet.clone();
        scale.connect_value_changed(move |scale| {
            let snapped = slider.snap(slider.mirror(scale.value()));
            let text = slider.text(snapped);
            scale.update_property(&[gtk::accessible::Property::ValueText(&text)]);
            value.set_label(&text);
            // Between two steps nothing is new.
            if last.replace(snapped) != snapped && !silent.get() {
                changed(snapped);
            }
        });
        scroll_by_steps(&scale, slider, columns.page_moving.clone());
        Self { widget, control: Control::Slider { scale, slider }, quiet }
    }

    pub fn choice(label: &str, choices: &[ChoiceValue], changed: impl Fn(f64) + 'static) -> Self {
        let names: Vec<&str> = choices.iter().map(|c| c.name.as_str()).collect();
        let values: Vec<f64> = choices.iter().map(|c| c.value).collect();
        let combo = adw::ComboRow::builder()
            .title(label)
            .use_markup(false)
            .model(&gtk::StringList::new(&names))
            .selected(gtk::INVALID_LIST_POSITION)
            .build();
        let quiet = Rc::new(Cell::new(false));
        let (silent, offered) = (quiet.clone(), values.clone());
        combo.connect_selected_notify(move |combo| {
            if let Some(value) = offered.get(combo.selected() as usize)
                && !silent.get()
            {
                changed(*value);
            }
        });
        Self { widget: combo.clone().upcast(), control: Control::Choice { combo, values }, quiet }
    }

    /// Shows a value without reporting it as a change by the user.
    pub fn show(&self, value: f64) {
        self.quiet.set(true);
        match &self.control {
            Control::Slider { scale, slider } => {
                if slider.snap(slider.mirror(scale.value())) != value {
                    scale.set_value(slider.mirror(value));
                }
                // The first value may equal the one the slider starts with.
                scale.emit_by_name::<()>("value-changed", &[]);
            }
            Control::Choice { combo, values } => {
                let position = values.iter().position(|v| *v == value);
                combo.set_selected(position.map_or(gtk::INVALID_LIST_POSITION, |p| p as u32));
            }
        }
        self.quiet.set(false);
    }
}

/// One notch of the wheel is one step, whatever the length of the slider.
fn scroll_by_steps(scale: &gtk::Scale, slider: &'static Slider, page_moving: Rc<Cell<bool>>) {
    // The slider's own wheel handling would still act when this one stands back.
    let own: Vec<gtk::EventControllerScroll> =
        scale.observe_controllers().iter::<glib::Object>().flatten().filter_map(|c| c.downcast().ok()).collect();
    for controller in own {
        scale.remove_controller(&controller);
    }
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let travelled = Cell::new(0.0);
    let target = scale.downgrade();
    wheel.connect_scroll(move |wheel, dx, dy| {
        let Some(scale) = target.upgrade() else { return glib::Propagation::Proceed };
        if page_moving.get() {
            return glib::Propagation::Proceed;
        }
        // A touchpad reports pixels, of which about ten feel like one step.
        let unit = if wheel.unit() == gtk::gdk::ScrollUnit::Surface { 10.0 } else { 1.0 };
        let total = travelled.get() + (dx - dy) / unit;
        let steps = total.trunc();
        travelled.set(total - steps);
        if steps != 0.0 {
            scale.set_value(slider.snap(slider.snap(scale.value()) + steps * slider.step));
        }
        glib::Propagation::Stop
    });
    scale.add_controller(wheel);
}
