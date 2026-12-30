//! The connection to the display service.

use idc_core::message::{BUS_NAME, OBJECT_PATH, Report};
use zbus::{Connection, DBusError, Proxy, proxy};

#[derive(Clone)]
pub struct Service {
    proxy: Proxy<'static>,
}

impl Service {
    pub async fn connect(system: &Connection) -> zbus::Result<Self> {
        let proxy = proxy::Builder::new(system)
            .destination(BUS_NAME)
            .path(OBJECT_PATH)
            .interface("com.overhypedcat.IntelDisplayControls1")
            .cache_properties(proxy::CacheProperties::No)
            .build()
            .await?;
        Ok(Self { proxy })
    }

    pub fn proxy(&self) -> &Proxy<'static> {
        &self.proxy
    }

    pub async fn state(&self) -> Result<Report, String> {
        self.proxy.call("GetState", &()).await.map_err(|e| reason(&e))
    }

    pub async fn set(&self, monitor: &str, key: &str, value: f64) -> Result<Report, String> {
        self.proxy.call("Set", &(monitor, key, value)).await.map_err(|e| reason(&e))
    }

    pub async fn start_trial(&self, monitor: &str, key: &str, value: f64) -> Result<Report, String> {
        self.proxy.call("Try", &(monitor, key, value)).await.map_err(|e| reason(&e))
    }

    pub async fn settle(&self, trial: u32, keep: bool) -> Result<Report, String> {
        self.proxy.call("Settle", &(trial, keep)).await.map_err(|e| reason(&e))
    }

    pub async fn reset(&self, monitor: &str) -> Result<Report, String> {
        self.proxy.call("Reset", &(monitor,)).await.map_err(|e| reason(&e))
    }
}

/// The part of a D-Bus error that tells a person something.
pub fn reason(e: &zbus::Error) -> String {
    let (name, text) = match e {
        zbus::Error::MethodError(name, text, _) => (name.to_string(), text.clone()),
        zbus::Error::FDO(e) => (e.name().to_string(), e.description().map(str::to_owned)),
        zbus::Error::DBus(e) => (e.name().to_string(), e.description().map(str::to_owned)),
        other => return other.to_string(),
    };
    explain(&name, text)
}

fn explain(name: &str, text: Option<String>) -> String {
    let text = text.unwrap_or_else(|| name.to_owned());
    match name.rsplit('.').next() {
        Some("ServiceUnknown" | "NameHasNoOwner") => {
            format!("The program that has to answer is not installed or not running ({text})")
        }
        Some("NoReply" | "Timeout" | "TimedOut") => format!("There was no answer in time ({text})"),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_sentences_and_keep_the_details() {
        let failed = zbus::Error::FDO(Box::new(zbus::fdo::Error::Failed("Hue cannot be 999".into())));
        assert_eq!(reason(&failed), "Hue cannot be 999");
        let gone = zbus::Error::FDO(Box::new(zbus::fdo::Error::ServiceUnknown("a.b".into())));
        assert!(reason(&gone).contains("not running (a.b)"));
        assert_eq!(explain("org.example.Odd", None), "org.example.Odd");
    }
}
