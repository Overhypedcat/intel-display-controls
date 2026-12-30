//! The service on the system bus.

use std::sync::mpsc::Sender;

use idc_core::message::Report;
use zbus::{fdo, interface, message::Header, object_server::SignalEmitter};

use crate::keeper::Request;

/// One request on its way to the keeper.
pub struct Call {
    pub caller: u32,
    pub request: Request,
    pub answer: async_channel::Sender<Result<Report, String>>,
}

pub struct Interface {
    keeper: Sender<Call>,
}

impl Interface {
    pub fn new(keeper: Sender<Call>) -> Self {
        Self { keeper }
    }

    async fn ask(
        &self,
        header: Header<'_>,
        connection: &zbus::Connection,
        request: Request,
    ) -> fdo::Result<Report> {
        let sender = header.sender().ok_or_else(|| failed("The caller is unknown"))?;
        // The bus itself vouches for this number.
        let caller = fdo::DBusProxy::new(connection)
            .await?
            .get_connection_unix_user(sender.to_owned().into())
            .await?;
        let (answer, answered) = async_channel::bounded(1);
        self.keeper
            .send(Call { caller, request, answer })
            .map_err(|_| failed("The display service is stopping"))?;
        answered
            .recv()
            .await
            .map_err(|_| failed("The display service is stopping"))?
            .map_err(|e| failed(&e))
    }
}

fn failed(text: &str) -> fdo::Error {
    fdo::Error::Failed(text.to_owned())
}

#[interface(name = "com.overhypedcat.IntelDisplayControls1")]
impl Interface {
    async fn get_state(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> fdo::Result<Report> {
        self.ask(header, connection, Request::State).await
    }

    /// Changes a setting and saves it.
    async fn set(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        monitor: String,
        key: String,
        value: f64,
    ) -> fdo::Result<Report> {
        self.ask(header, connection, Request::Set { monitor, key, value }).await
    }

    /// Changes a setting that goes back by itself unless `Settle` keeps it.
    async fn r#try(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        monitor: String,
        key: String,
        value: f64,
    ) -> fdo::Result<Report> {
        self.ask(header, connection, Request::Try { monitor, key, value }).await
    }

    async fn settle(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        trial: u32,
        keep: bool,
    ) -> fdo::Result<Report> {
        self.ask(header, connection, Request::Settle { trial, keep }).await
    }

    async fn reset(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        monitor: String,
    ) -> fdo::Result<Report> {
        self.ask(header, connection, Request::Reset { monitor }).await
    }

    /// The monitors, the trial or the problems are different now.
    #[zbus(signal)]
    pub async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}
