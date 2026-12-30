//! The saved settings, one JSON file only this service writes.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{ErrorKind, Write},
    path::PathBuf,
};

use idc_core::color::Values;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Wanted values by user id and monitor. An empty set means the monitor was
    /// reset and has not been seen in its normal state yet.
    pub users: BTreeMap<u32, BTreeMap<String, Values>>,
    /// Driver values by monitor and setting from before the first change.
    pub originals: BTreeMap<String, BTreeMap<String, u64>>,
}

pub trait Storage {
    fn load(&mut self) -> Result<Saved, String>;
    fn save(&mut self, saved: &Saved) -> Result<(), String>;
}

pub struct JsonFile(pub PathBuf);

impl Storage for JsonFile {
    fn load(&mut self) -> Result<Saved, String> {
        let text = match fs::read(&self.0) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Saved::default()),
            Err(e) => return Err(format!("The saved settings could not be read: {e}")),
        };
        serde_json::from_slice(&text).map_err(|e| {
            let kept = self.0.with_extension("json.damaged");
            let place = match fs::rename(&self.0, &kept) {
                Ok(()) => format!("The file was kept as {}", kept.display()),
                Err(e) => format!("The file could not be kept: {e}"),
            };
            format!("The saved settings are damaged ({e}). {place}")
        })
    }

    fn save(&mut self, saved: &Saved) -> Result<(), String> {
        let new = self.0.with_extension("json.new");
        let write = || -> std::io::Result<()> {
            let mut file = File::create(&new)?;
            file.write_all(&serde_json::to_vec_pretty(saved)?)?;
            file.sync_all()?;
            fs::rename(&new, &self.0)
        };
        write().map_err(|e| format!("The settings could not be saved: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> JsonFile {
        let dir = std::env::temp_dir().join(format!("idc-store-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        JsonFile(dir.join("settings.json"))
    }

    fn remove(file: &JsonFile) {
        fs::remove_dir_all(file.0.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_missing_file_is_empty_and_a_saved_one_comes_back() {
        let mut f = file("round");
        assert_eq!(f.load().unwrap(), Saved::default());
        let mut saved = Saved::default();
        saved.users.entry(1000).or_default().insert(
            "LGD-0739".into(),
            Values::from([("saturation".into(), 130.0), ("gamma".into(), 1.05)]),
        );
        saved.originals.entry("LGD-0739".into()).or_default().insert("depth".into(), 12);
        f.save(&saved).unwrap();
        assert_eq!(f.load().unwrap(), saved);
        remove(&f);
    }

    #[test]
    fn a_damaged_file_is_reported_and_kept() {
        let mut f = file("damaged");
        fs::write(&f.0, "{ not json").unwrap();
        assert!(f.load().unwrap_err().contains("damaged"));
        assert!(f.0.with_extension("json.damaged").exists());
        assert_eq!(f.load().unwrap(), Saved::default());
        remove(&f);
    }

    #[test]
    fn a_failed_save_says_why() {
        let mut f = JsonFile("/nonexistent/settings.json".into());
        assert!(f.save(&Saved::default()).unwrap_err().contains("could not be saved"));
    }
}
