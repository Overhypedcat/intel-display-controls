//! Reads and changes the Intel driver.
//!
//! Only GNOME Shell may change the display, because it is the master of the
//! graphics card. For each change this module takes a copy of the connection
//! GNOME Shell has open and closes it again at once: the copy is the same open
//! file, so holding on to it could keep the display claimed after GNOME ends.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use drm::{
    ClientCapability, Device,
    control::{
        AtomicCommitFlags as Flags, Device as ControlDevice, RawResourceHandle, ResourceHandle,
        atomic::AtomicModeReq, connector, property, property::ValueType,
    },
};
use idc_core::settings::{CHOICES, value_name};
use rustix::process::{Pid, PidfdFlags, PidfdGetfdFlags, pidfd_getfd, pidfd_open};

use crate::{
    edid,
    hardware::{Change, Display, Hardware, Number},
};

const GNOME_SHELL: &str = "/usr/bin/gnome-shell";
/// `DRM_IOCTL_AUTH_MAGIC`; asking with the invalid token 0 tells the master
/// from everyone else, as `drmIsMaster` in libdrm does.
const AUTH_MAGIC: libc::Ioctl = 0x4004_6411_u32 as libc::Ioctl;
const BUSY_TRIES: u32 = 6;

struct Card(OwnedFd);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl Device for Card {}
impl ControlDevice for Card {}

impl Card {
    fn is_master(&self) -> bool {
        let mut token = 0u32;
        // SAFETY: the request reads one u32, which `token` is.
        let result = unsafe { libc::ioctl(self.0.as_raw_fd(), AUTH_MAGIC, &mut token) };
        result == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::EACCES)
    }
}

/// Where a property of a monitor is changed.
struct Place {
    object: RawResourceHandle,
    property: property::Handle,
}

/// An Intel card that GNOME controls, with a connection of our own for reading.
struct Reader {
    path: PathBuf,
    device: u64,
    card: Card,
    properties: HashMap<property::Handle, (String, ValueType)>,
}

#[derive(Default)]
pub struct Driver {
    readers: Vec<Reader>,
    /// By connector and property name, from the last scan.
    places: HashMap<(String, String), (usize, Place)>,
}

impl Hardware for Driver {
    fn scan(&mut self, user: u32) -> Result<Vec<Display>, String> {
        if self.readers.is_empty() {
            self.readers = open_cards(user)?;
        }
        let result = self.read_all();
        if result.is_err() {
            // The card may be gone or replaced; the next scan opens it anew.
            self.readers.clear();
        }
        result.map_err(|e| format!("The graphics driver could not be read: {e}"))
    }

    fn apply(&mut self, user: u32, connector: &str, changes: &[Change]) -> Result<(), String> {
        let mut request = AtomicModeReq::new();
        let mut blobs = Vec::new();
        let mut card = None;
        let mut fill = || -> Result<(), String> {
            for change in changes {
                let property = match change {
                    Change::Matrix(_) => "CTM",
                    Change::Curve(_) => "DEGAMMA_LUT",
                    Change::Number(key, _) => {
                        CHOICES.iter().find(|c| c.key == *key).ok_or("unknown setting")?.property
                    }
                };
                let (index, place) = self
                    .places
                    .get(&(connector.to_owned(), property.to_owned()))
                    .ok_or("the monitor is no longer there")?;
                let reader = &self.readers[*index];
                card = Some(reader);
                let value = match change {
                    Change::Number(_, value) => *value,
                    Change::Matrix(None) | Change::Curve(None) => 0,
                    Change::Matrix(Some(data)) | Change::Curve(Some(data)) => {
                        let blob = reader.card.create_property_blob(&data[..]).map_err(explain)?;
                        let id: u64 = blob.into();
                        blobs.push(id);
                        id
                    }
                };
                request.add_raw_property(place.object, place.property, value);
            }
            Ok(())
        };
        let filled = fill();
        let result = match (filled, card) {
            (Err(e), _) => Err(e),
            (Ok(()), None) => Ok(()),
            (Ok(()), Some(reader)) => commit(reader, user, &request),
        };
        // The driver keeps its own reference to what it uses.
        if let Some(reader) = card {
            for blob in blobs {
                if let Err(e) = reader.card.destroy_property_blob(blob) {
                    eprintln!("could not release blob {blob}: {e}");
                }
            }
        }
        result
    }
}

fn commit(reader: &Reader, user: u32, request: &AtomicModeReq) -> Result<(), String> {
    let gnome = gnome_connection(user, reader.device)?
        .ok_or("GNOME is not in control of the display right now")?;
    let mut flags = Flags::empty();
    // Some settings need the picture to be set up again. The test tells which,
    // so that the others never flicker.
    if let Err(first) = busy_retry(|| gnome.atomic_commit(Flags::TEST_ONLY, request.clone())) {
        flags = Flags::ALLOW_MODESET;
        busy_retry(|| gnome.atomic_commit(Flags::TEST_ONLY | flags, request.clone())).map_err(
            |second| {
                eprintln!("the driver refused: {first}; with a new picture setup: {second}");
                explain(second)
            },
        )?;
    }
    busy_retry(|| gnome.atomic_commit(flags, request.clone())).map_err(explain)
}

/// GNOME may be changing the display in the same moment.
fn busy_retry(mut attempt: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut tries = 1;
    loop {
        match attempt() {
            Err(e)
                if tries < BUSY_TRIES
                    && matches!(e.raw_os_error(), Some(libc::EBUSY | libc::EINTR | libc::EAGAIN)) =>
            {
                tries += 1;
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

fn explain(e: io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::EINVAL | libc::ERANGE) => format!("the graphics driver refuses this value ({e})"),
        Some(libc::EACCES | libc::EPERM) => {
            format!("GNOME is not in control of the display right now ({e})")
        }
        Some(libc::EBUSY) => format!("the display was busy ({e})"),
        _ => e.to_string(),
    }
}

impl Driver {
    fn read_all(&mut self) -> io::Result<Vec<Display>> {
        self.places.clear();
        let mut displays = Vec::new();
        for (index, reader) in self.readers.iter_mut().enumerate() {
            reader.read(index, &mut self.places, &mut displays)?;
        }
        make_ids_unique(&mut displays);
        Ok(displays)
    }
}

/// Monitors that claim the same serial number are told apart by where they are
/// plugged in.
fn make_ids_unique(displays: &mut [Display]) {
    let mut count = HashMap::<String, u32>::new();
    for d in displays.iter() {
        *count.entry(d.id.clone()).or_default() += 1;
    }
    for d in displays {
        if d.id.is_empty() {
            d.id = d.connector.clone();
        } else if count[&d.id] > 1 {
            d.id = format!("{}@{}", d.id, d.connector);
        }
    }
}

impl Reader {
    fn read(
        &mut self,
        index: usize,
        places: &mut HashMap<(String, String), (usize, Place)>,
        displays: &mut Vec<Display>,
    ) -> io::Result<()> {
        for handle in self.card.resource_handles()?.connectors().to_vec() {
            // Unplugging a dock removes connectors at any moment.
            let Ok(info) = self.card.get_connector(handle, false) else { continue };
            if info.state() != connector::State::Connected {
                continue;
            }
            let on_connector = self.properties_of(handle)?;
            let Some(crtc) = on_connector
                .get("CRTC_ID")
                .and_then(|(_, _, value)| drm::control::from_u32::<drm::control::crtc::Handle>(*value as u32))
            else {
                continue; // Plugged in, but switched off.
            };
            let on_crtc = self.properties_of(crtc)?;

            let interface = match info.interface() {
                connector::Interface::HDMIA => "HDMI",
                other => other.as_str(),
            };
            let connector = format!("{interface}-{}", info.interface_id());
            let identity = match on_connector.get("EDID") {
                Some((_, _, blob)) if *blob != 0 => {
                    edid::read(&self.card.get_property_blob(*blob)?)
                }
                _ => None,
            };
            let mut display = Display {
                name: identity.as_ref().map_or(connector.clone(), |i| i.name.clone()),
                // Without a serial number the connector always belongs to the id, so
                // that it does not depend on which other monitors are there.
                id: identity.map_or(String::new(), |i| {
                    if i.has_serial || i.id.is_empty() { i.id } else { format!("{}@{connector}", i.id) }
                }),
                connector,
                ..Default::default()
            };

            let mut remember = |name: &str, object, property| {
                let key = (display.connector.clone(), name.to_owned());
                places.insert(key, (index, Place { object, property }));
            };
            let blob = |id: u64| -> io::Result<Option<Vec<u8>>> {
                if id == 0 { Ok(None) } else { self.card.get_property_blob(id).map(Some) }
            };
            if let Some((property, _, value)) = on_crtc.get("CTM") {
                display.matrix = Some(blob(*value)?);
                remember("CTM", crtc.into(), *property);
            }
            let size = on_crtc.get("DEGAMMA_LUT_SIZE").map_or(0, |(_, _, v)| *v as usize);
            if let Some((property, _, value)) = on_crtc.get("DEGAMMA_LUT")
                && size > 1
            {
                display.curve = Some(blob(*value)?);
                display.curve_size = size;
                remember("DEGAMMA_LUT", crtc.into(), *property);
            }
            for choice in CHOICES {
                let (object, found) = match on_crtc.get(choice.property) {
                    Some(found) => (crtc.into(), Some(found)),
                    None => (handle.into(), on_connector.get(choice.property)),
                };
                let Some((property, kind, value)) = found else { continue };
                let choices = choices(choice.key, kind);
                if choices.len() < 2 {
                    continue;
                }
                display.numbers.insert(choice.key, Number { value: *value, choices });
                remember(choice.property, object, *property);
            }
            displays.push(display);
        }
        Ok(())
    }

    fn properties_of<H: ResourceHandle>(
        &mut self,
        object: H,
    ) -> io::Result<BTreeMap<String, (property::Handle, ValueType, u64)>> {
        let mut found = BTreeMap::new();
        for (handle, value) in &self.card.get_properties(object)? {
            // A property itself never changes, so it is looked up only once.
            if !self.properties.contains_key(handle) {
                let info = self.card.get_property(*handle)?;
                let name = info.name().to_string_lossy().into_owned();
                self.properties.insert(*handle, (name, info.value_type().clone()));
            }
            let (name, kind) = &self.properties[handle];
            found.insert(name.clone(), (*handle, kind.clone(), *value));
        }
        Ok(found)
    }
}

/// Every value the driver offers for a setting.
fn choices(key: &str, kind: &ValueType) -> Vec<(u64, String)> {
    match kind {
        ValueType::Enum(values) => {
            let (_, names) = values.values();
            names
                .iter()
                .map(|v| (v.value(), value_name(key, &v.name().to_string_lossy())))
                .collect()
        }
        // The only range here is the color depth, which comes in even steps.
        ValueType::UnsignedRange(min, max) => {
            (*min..=(*max).min(16)).filter(|v| v % 2 == 0).map(|v| (v, format!("{v} bit"))).collect()
        }
        _ => Vec::new(),
    }
}

/// Opens every Intel card that the GNOME Shell of `user` controls.
fn open_cards(user: u32) -> Result<Vec<Reader>, String> {
    let entries = fs::read_dir("/dev/dri").map_err(|e| format!("There is no graphics card: {e}"))?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("card")));
    paths.sort();

    let (mut readers, mut intel) = (Vec::new(), false);
    for path in paths {
        if !is_intel(&path) {
            continue;
        }
        intel = true;
        let device = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?.rdev();
        // Opening a card without a master makes the opener its master and locks
        // GNOME out, so it is opened only while GNOME is known to be the master.
        if gnome_connection(user, device)?.is_none() {
            continue;
        }
        let open = || -> io::Result<Card> {
            let card = Card(fs::File::options().read(true).write(true).open(&path)?.into());
            if card.is_master() {
                card.release_master_lock()?;
                return Err(io::Error::other("GNOME gave up the display in this moment"));
            }
            card.set_client_capability(ClientCapability::Atomic, true)?;
            Ok(card)
        };
        let card = open().map_err(|e| format!("{} could not be opened: {e}", path.display()))?;
        readers.push(Reader { path, device, card, properties: HashMap::new() });
    }
    if !intel {
        return Err("This computer has no Intel graphics with the i915 or xe driver".into());
    }
    if readers.is_empty() {
        return Err("GNOME is not in control of the Intel graphics right now".into());
    }
    for r in &readers {
        eprintln!("reading {}", r.path.display());
    }
    Ok(readers)
}

fn is_intel(card: &Path) -> bool {
    let Some(name) = card.file_name() else { return false };
    let driver = Path::new("/sys/class/drm").join(name).join("device/driver");
    fs::read_link(driver)
        .ok()
        .and_then(|target| target.file_name().map(|n| n == "i915" || n == "xe"))
        .unwrap_or(false)
}

/// A copy of the connection to `device` through which GNOME Shell controls the
/// display, or `None` when it does not control it.
fn gnome_connection(user: u32, device: u64) -> Result<Option<Card>, String> {
    let problem = |e: io::Error| format!("The connection of GNOME could not be used: {e}");
    for entry in fs::read_dir("/proc").map_err(problem)?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else { continue };
        let process = entry.path();
        if entry.metadata().map(|m| m.uid()).ok() != Some(user) || !is_gnome_shell(&process) {
            continue;
        }
        let Some(pid) = Pid::from_raw(pid) else { continue };
        let Ok(pidfd) = pidfd_open(pid, PidfdFlags::empty()) else { continue };
        // Again, now that the process can no longer be mixed up with a new one.
        if !is_gnome_shell(&process) {
            continue;
        }
        for file in fs::read_dir(process.join("fd")).map_err(problem)?.flatten() {
            if fs::metadata(file.path()).map(|m| m.rdev()).ok() != Some(device) {
                continue;
            }
            let Some(number) = file.file_name().to_str().and_then(|n| n.parse().ok()) else {
                continue;
            };
            let copy = match pidfd_getfd(&pidfd, number, PidfdGetfdFlags::empty()) {
                Ok(copy) => Card(copy),
                Err(rustix::io::Errno::BADF | rustix::io::Errno::SRCH) => continue,
                Err(e) => return Err(problem(e.into())),
            };
            if copy.is_master() {
                return Ok(Some(copy));
            }
        }
    }
    Ok(None)
}

fn is_gnome_shell(process: &Path) -> bool {
    fs::read_link(process.join("exe")).is_ok_and(|exe| is_gnome_shell_program(&exe))
}

/// The kernel marks a program whose file was replaced by an update. The old one
/// keeps running until the next login and still controls the display.
fn is_gnome_shell_program(exe: &Path) -> bool {
    exe.to_str().is_some_and(|e| e.strip_suffix(" (deleted)").unwrap_or(e) == GNOME_SHELL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, connector: &str) -> Display {
        Display { id: id.into(), connector: connector.into(), ..Default::default() }
    }

    #[test]
    fn equal_or_missing_identities_fall_back_to_the_connector() {
        let mut d = [display("A", "DP-1"), display("A", "DP-2"), display("B", "DP-3"), display("", "HDMI-1")];
        make_ids_unique(&mut d);
        let ids: Vec<_> = d.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["A@DP-1", "A@DP-2", "B", "HDMI-1"]);
    }

    #[test]
    fn an_updated_gnome_shell_is_still_recognized() {
        let is = |p: &str| is_gnome_shell_program(Path::new(p));
        assert!(is("/usr/bin/gnome-shell") && is("/usr/bin/gnome-shell (deleted)"));
        assert!(!is("/tmp/gnome-shell") && !is("/usr/bin/gnome-shell-extension-tool"));
    }

    #[test]
    fn color_depth_comes_in_even_steps() {
        let names: Vec<_> =
            choices("depth", &ValueType::UnsignedRange(6, 12)).into_iter().map(|c| c.1).collect();
        assert_eq!(names, ["6 bit", "8 bit", "10 bit", "12 bit"]);
    }

    #[test]
    fn a_busy_display_is_tried_a_limited_number_of_times() {
        let mut tries = 0;
        let result = busy_retry(|| {
            tries += 1;
            Err(io::Error::from_raw_os_error(libc::EBUSY))
        });
        assert!(result.is_err());
        assert_eq!(tries, BUSY_TRIES);
        let mut tries = 0;
        let _ = busy_retry(|| {
            tries += 1;
            Err(io::Error::from_raw_os_error(libc::EINVAL))
        });
        assert_eq!(tries, 1);
    }
}
