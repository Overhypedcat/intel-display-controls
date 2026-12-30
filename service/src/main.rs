//! The part with root rights: keeps the display settings applied.

mod bus;
mod driver;
mod edid;
mod hardware;
mod keeper;
mod session;
mod store;

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::mpsc::{self, RecvTimeoutError},
    time::Instant,
};

use idc_core::message::{BUS_NAME, OBJECT_PATH, Report};
use zbus::{Connection, block_on, connection};

use crate::{bus::Interface, keeper::Keeper, session::Logind, store::JsonFile};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("the display service has to stop: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> zbus::Result<()> {
    // systemd creates this folder and names it.
    let folder = std::env::var_os("STATE_DIRECTORY")
        .map_or_else(|| PathBuf::from("/var/lib/intel-display-controls"), PathBuf::from);
    let mut keeper = Keeper::new(
        Box::new(driver::Driver::default()),
        Box::new(Logind::new(block_on(Connection::system())?)),
        Box::new(JsonFile(folder.join("settings.json"))),
    );
    let (sender, requests) = mpsc::channel::<bus::Call>();
    let builder = connection::Builder::system()
        .serve_at(OBJECT_PATH, Interface::new(sender))
        .name(BUS_NAME);
    let connection = block_on(builder.build())?;
    let interface =
        block_on(connection.object_server().interface::<_, Interface>(OBJECT_PATH))?;

    let mut announced = None;
    let mut last_check = Instant::now();
    keeper.tick(last_check);
    loop {
        let call = match keeper.next_check() {
            Some(wait) => requests.recv_timeout(wait),
            None => requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let now = Instant::now();
        let timed_out = matches!(call, Err(RecvTimeoutError::Timeout));
        match call {
            Ok(call) => {
                let answer = keeper.handle(call.caller, call.request, now);
                // The caller may have given up waiting.
                let _ = call.answer.try_send(answer);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        // Also while requests keep coming in.
        if now.duration_since(last_check) >= keeper::CHECK || timed_out {
            last_check = now;
            keeper.tick(now);
        }
        let news = outline(&keeper.report(now));
        if announced.as_ref() != Some(&news) {
            announced = Some(news);
            block_on(Interface::changed(interface.signal_emitter()))?;
        }
    }
}

/// What the app has to hear about without asking. Values are left out: they
/// only change when the app itself changes them.
fn outline(report: &Report) -> (Vec<String>, Vec<u32>, Vec<String>) {
    (
        report.monitors.iter().map(|m| m.id.clone()).collect(),
        report.trial.iter().map(|t| t.id).collect(),
        report.problems.clone(),
    )
}
