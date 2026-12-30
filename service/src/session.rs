//! Asks systemd-logind who is sitting at the computer.

use zbus::{
    Connection, OwnedObjectPath, Proxy,
    proxy::{self, CacheProperties},
};

pub trait Sessions {
    /// The user of the active session, or `None` at the login screen or on a
    /// text console.
    fn active_user(&mut self) -> Result<Option<u32>, String>;
}

pub struct Logind {
    connection: Connection,
    /// The session looked up last; its user never changes.
    known: Option<(String, Option<u32>)>,
}

const LOGIND: &str = "org.freedesktop.login1";

impl Logind {
    pub fn new(connection: Connection) -> Self {
        Self { connection, known: None }
    }

    /// Asks anew every time: a cached value would hide a switched session.
    async fn proxy(
        &self,
        path: OwnedObjectPath,
        interface: &'static str,
    ) -> zbus::Result<Proxy<'static>> {
        proxy::Builder::new(&self.connection)
            .destination(LOGIND)
            .path(path)
            .interface(interface)
            .cache_properties(CacheProperties::No)
            .build()
            .await
    }

    async fn look_up(&mut self) -> zbus::Result<Option<u32>> {
        let seat = self.proxy(
            "/org/freedesktop/login1/seat/seat0".try_into()?,
            "org.freedesktop.login1.Seat",
        ).await?;
        let (id, path): (String, OwnedObjectPath) = seat.get_property("ActiveSession").await?;
        if id.is_empty() {
            return Ok(None);
        }
        if let Some((known, user)) = &self.known
            && *known == id
        {
            return Ok(*user);
        }
        let session = self.proxy(path, "org.freedesktop.login1.Session").await?;
        let class: String = session.get_property("Class").await?;
        let kind: String = session.get_property("Type").await?;
        let (uid, _): (u32, OwnedObjectPath) = session.get_property("User").await?;
        let user = (class.starts_with("user") && kind == "wayland").then_some(uid);
        self.known = Some((id, user));
        Ok(user)
    }
}

impl Sessions for Logind {
    fn active_user(&mut self) -> Result<Option<u32>, String> {
        zbus::block_on(self.look_up()).map_err(|e| format!("The active session is unknown: {e}"))
    }
}
