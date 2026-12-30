//! The window of Intel Display Controls. It has no special rights: the display
//! service and GNOME make the changes.

mod gnome;
mod row;
mod service;
mod window;

use adw::prelude::*;

fn main() -> gtk::glib::ExitCode {
    let app = adw::Application::builder().application_id(idc_core::message::BUS_NAME).build();
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => window::open(app),
    });
    app.run()
}
