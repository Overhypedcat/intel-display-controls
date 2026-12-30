//! The settings GNOME manages itself: color range, color mode and variable
//! refresh rate. The app asks GNOME to change them, and GNOME stores them.

use std::collections::HashMap;

use idc_core::message::ChoiceValue;
use zbus::{Connection, OwnedVariant, Proxy, Variant, proxy};

const NAME: &str = "org.gnome.Mutter.DisplayConfig";
const PATH: &str = "/org/gnome/Mutter/DisplayConfig";
const VARIABLE: &str = "+vrr";
/// GNOME stores the change after asking the user to confirm it.
const PERSISTENT: u32 = 2;

type Properties = HashMap<String, OwnedVariant>;
type Spec = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, Properties);
type MonitorState = (Spec, Vec<Mode>, Properties);
type LogicalMonitor = (i32, i32, f64, u32, bool, Vec<Spec>, Properties);
/// The answer of `GetCurrentState`.
pub type State = (u32, Vec<MonitorState>, Vec<LogicalMonitor>, Properties);

type MonitorConfig = (String, String, HashMap<&'static str, Variant<'static>>);
type LogicalConfig = (i32, i32, f64, u32, bool, Vec<MonitorConfig>);
/// The arguments of `ApplyMonitorsConfig`.
type Config = (u32, u32, Vec<LogicalConfig>, HashMap<&'static str, Variant<'static>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owned {
    Range,
    ColorMode,
    VariableRate,
}

impl Owned {
    pub const ALL: [Self; 3] = [Self::Range, Self::ColorMode, Self::VariableRate];

    pub fn key(self) -> &'static str {
        match self {
            Self::Range => "gnome-range",
            Self::ColorMode => "gnome-color-mode",
            Self::VariableRate => "gnome-variable-rate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Range => "Color range",
            Self::ColorMode => "Color mode",
            Self::VariableRate => "Variable refresh rate",
        }
    }

    pub fn normal(self) -> u32 {
        match self {
            Self::Range => 1,
            Self::ColorMode | Self::VariableRate => 0,
        }
    }
}

/// A setting as GNOME reports it for one monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnedSetting {
    pub kind: Owned,
    pub value: u32,
    pub choices: Vec<ChoiceValue>,
}

#[derive(Clone)]
pub struct Gnome {
    proxy: Proxy<'static>,
}

impl Gnome {
    pub async fn connect(session: &Connection) -> zbus::Result<Self> {
        let proxy = proxy::Builder::new(session)
            .destination(NAME)
            .path(PATH)
            .interface(NAME)
            .cache_properties(proxy::CacheProperties::No)
            .build()
            .await?;
        Ok(Self { proxy })
    }

    pub fn proxy(&self) -> &Proxy<'static> {
        &self.proxy
    }

    pub async fn state(&self) -> zbus::Result<State> {
        self.proxy.call("GetCurrentState", &()).await
    }

    pub async fn change(&self, connector: &str, changes: &[(Owned, u32)]) -> Result<(), String> {
        let state = self.state().await.map_err(|e| crate::service::reason(&e))?;
        let config = config(&state, connector, changes)?;
        self.proxy
            .call::<_, _, ()>("ApplyMonitorsConfig", &config)
            .await
            .map_err(|e| crate::service::reason(&e))
    }
}

fn flag(properties: &Properties, name: &str) -> bool {
    properties.get(name).is_some_and(|v| matches!(&**v, Variant::Bool(true)))
}

fn number(properties: &Properties, name: &str) -> Option<u32> {
    match &**properties.get(name)? {
        Variant::U32(v) => Some(*v),
        _ => None,
    }
}

fn numbers(properties: &Properties, name: &str) -> Vec<u32> {
    properties
        .get(name)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<u32>::try_from(v).ok())
        .unwrap_or_default()
}

fn current_mode(monitor: &MonitorState) -> Option<&str> {
    monitor.1.iter().find(|m| flag(&m.6, "is-current")).map(|m| m.0.as_str())
}

/// The mode that differs only in how the refresh rate behaves.
fn mode_with_rate(monitor: &MonitorState, variable: bool) -> Option<String> {
    let fixed = current_mode(monitor)?.trim_end_matches(VARIABLE);
    let id = if variable { format!("{fixed}{VARIABLE}") } else { fixed.to_owned() };
    monitor.1.iter().any(|m| m.0 == id).then_some(id)
}

/// The name GNOME shows for a monitor.
pub fn display_name(state: &State, connector: &str) -> Option<String> {
    let monitor = state.1.iter().find(|m| m.0.0 == connector)?;
    match &**monitor.2.get("display-name")? {
        Variant::Str(name) => Some(name.to_string()),
        _ => None,
    }
}

/// The settings of one monitor, without those it does not have.
pub fn settings(state: &State, connector: &str) -> Vec<OwnedSetting> {
    let Some(monitor) = state.1.iter().find(|m| m.0.0 == connector) else { return Vec::new() };
    let choice = |value: u32, name: &str| ChoiceValue { value: value.into(), name: name.into() };
    let mut found = Vec::new();
    // 0 means that GNOME does not know the range.
    if let Some(value) = number(&monitor.2, "rgb-range").filter(|v| *v != 0) {
        found.push(OwnedSetting {
            kind: Owned::Range,
            value,
            choices: vec![choice(1, "Automatic"), choice(2, "Full"), choice(3, "Limited")],
        });
    }
    let modes = numbers(&monitor.2, "supported-color-modes");
    if let Some(value) = number(&monitor.2, "color-mode")
        && modes.len() > 1
    {
        let name = |mode: u32| match mode {
            0 => "Standard".to_owned(),
            1 => "HDR".to_owned(),
            2 => "Full panel colors".to_owned(),
            other => format!("Mode {other}"),
        };
        let choices = modes.iter().map(|m| choice(*m, &name(*m))).collect();
        found.push(OwnedSetting { kind: Owned::ColorMode, value, choices });
    }
    if mode_with_rate(monitor, true).is_some() && mode_with_rate(monitor, false).is_some() {
        let on = current_mode(monitor).is_some_and(|m| m.ends_with(VARIABLE));
        found.push(OwnedSetting {
            kind: Owned::VariableRate,
            value: on.into(),
            choices: vec![choice(0, "Off"), choice(1, "On")],
        });
    }
    found
}

/// GNOME only takes a whole monitor layout, so this repeats the current one
/// and differs from it in nothing but the changes.
fn config(state: &State, connector: &str, changes: &[(Owned, u32)]) -> Result<Config, String> {
    let (serial, monitors, layout, global) = state;
    let change = |kind| changes.iter().find(|c| c.0 == kind).map(|c| c.1);
    let mut found = false;
    let mut logical = Vec::new();
    for (x, y, scale, transform, primary, specs, _) in layout {
        let mut configs = Vec::new();
        for spec in specs {
            let monitor = monitors
                .iter()
                .find(|m| m.0 == *spec)
                .ok_or_else(|| format!("GNOME does not describe the monitor {}", spec.0))?;
            let ours = spec.0 == connector;
            found |= ours;
            let mode = match change(Owned::VariableRate).filter(|_| ours) {
                Some(on) => mode_with_rate(monitor, on == 1),
                None => current_mode(monitor).map(str::to_owned),
            }
            .ok_or_else(|| format!("GNOME offers no matching mode for {}", spec.0))?;

            let mut properties = HashMap::new();
            for (kind, name) in [(Owned::Range, "rgb-range"), (Owned::ColorMode, "color-mode")] {
                let value =
                    change(kind).filter(|_| ours).or_else(|| number(&monitor.2, name));
                if let Some(value) = value {
                    properties.insert(name, Variant::U32(value));
                }
            }
            if monitor.2.contains_key("is-underscanning") {
                let on = flag(&monitor.2, "is-underscanning");
                properties.insert("underscanning", Variant::Bool(on));
            }
            configs.push((spec.0.clone(), mode, properties));
        }
        logical.push((*x, *y, *scale, *transform, *primary, configs));
    }
    if !found {
        return Err("GNOME does not use this monitor right now".into());
    }
    let mut properties = HashMap::new();
    if flag(global, "supports-changing-layout-mode")
        && let Some(mode) = number(global, "layout-mode")
    {
        properties.insert("layout-mode", Variant::U32(mode));
    }
    let lease: Vec<Spec> =
        monitors.iter().filter(|m| flag(&m.2, "is-for-lease")).map(|m| m.0.clone()).collect();
    if !lease.is_empty() {
        properties.insert("monitors-for-lease", Variant::new(lease));
    }
    Ok((*serial, PERSISTENT, logical, properties))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: Vec<(&str, Variant<'static>)>) -> Properties {
        list.into_iter().map(|(k, v)| (k.to_owned(), v.try_into().unwrap())).collect()
    }

    fn mode(id: &str, current: bool) -> Mode {
        let p = if current { props(vec![("is-current", Variant::Bool(true))]) } else { props(vec![]) };
        (id.into(), 1920, 1080, 60.0, 1.0, vec![1.0], p)
    }

    fn spec(connector: &str) -> Spec {
        (connector.into(), "ABC".into(), "Model".into(), "1".into())
    }

    /// Two monitors: a plain panel and one with everything.
    fn state() -> State {
        let panel = (
            spec("eDP-1"),
            vec![mode("1920x1080@60.020", true)],
            props(vec![
                ("rgb-range", Variant::U32(1)),
                ("color-mode", Variant::U32(0)),
                ("supported-color-modes", Variant::new(vec![0u32])),
                ("display-name", Variant::new("Built-in display")),
            ]),
        );
        let big = (
            spec("DP-1"),
            vec![mode("2560x1440@144.000", true), mode("2560x1440@144.000+vrr", false)],
            props(vec![
                ("rgb-range", Variant::U32(3)),
                ("color-mode", Variant::U32(1)),
                ("supported-color-modes", Variant::new(vec![0u32, 1])),
                ("is-underscanning", Variant::Bool(true)),
            ]),
        );
        let layout = vec![
            (0, 0, 1.25, 0, true, vec![spec("eDP-1")], props(vec![])),
            (1536, 0, 1.0, 1, false, vec![spec("DP-1")], props(vec![])),
        ];
        let global = props(vec![
            ("layout-mode", Variant::U32(1)),
            ("supports-changing-layout-mode", Variant::Bool(true)),
        ]);
        (7, vec![panel, big], layout, global)
    }

    #[test]
    fn only_offers_what_the_monitor_has() {
        let kinds = |c| settings(&state(), c).iter().map(|s| s.kind).collect::<Vec<_>>();
        assert_eq!(kinds("eDP-1"), [Owned::Range]);
        assert_eq!(kinds("DP-1"), Owned::ALL);
        assert!(kinds("HDMI-1").is_empty());
        assert_eq!(display_name(&state(), "eDP-1").unwrap(), "Built-in display");
    }

    #[test]
    fn a_change_repeats_everything_else() {
        let (serial, method, logical, global) =
            config(&state(), "DP-1", &[(Owned::Range, 2)]).unwrap();
        assert_eq!((serial, method), (7, 2));
        assert_eq!(global["layout-mode"], Variant::U32(1));
        let panel = &logical[0];
        assert_eq!((panel.0, panel.2, panel.4), (0, 1.25, true));
        assert_eq!(panel.5[0].2["rgb-range"], Variant::U32(1));
        assert!(!panel.5[0].2.contains_key("underscanning"));
        let big = &logical[1];
        assert_eq!((big.0, big.3, big.4), (1536, 1, false));
        let (_, mode, p) = &big.5[0];
        assert_eq!(mode, "2560x1440@144.000");
        assert_eq!(p["rgb-range"], Variant::U32(2));
        assert_eq!(p["color-mode"], Variant::U32(1));
        assert_eq!(p["underscanning"], Variant::Bool(true));
    }

    #[test]
    fn variable_refresh_rate_picks_the_sibling_mode() {
        let (_, _, logical, _) = config(&state(), "DP-1", &[(Owned::VariableRate, 1)]).unwrap();
        assert_eq!(logical[1].5[0].1, "2560x1440@144.000+vrr");
        assert_eq!(logical[0].5[0].1, "1920x1080@60.020");
        assert!(config(&state(), "eDP-1", &[(Owned::VariableRate, 1)]).is_err());
    }

    #[test]
    fn several_changes_go_in_one_request() {
        let changes = Owned::ALL.map(|k| (k, k.normal()));
        let (_, _, logical, _) = config(&state(), "DP-1", &changes).unwrap();
        let p = &logical[1].5[0].2;
        assert_eq!((&p["rgb-range"], &p["color-mode"]), (&Variant::U32(1), &Variant::U32(0)));
    }

    #[test]
    fn an_unused_monitor_is_refused() {
        assert!(config(&state(), "HDMI-1", &[(Owned::Range, 2)]).is_err());
    }
}
