//! Every setting the display service handles.

/// A setting with a continuous range, calculated into the matrix or the curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slider {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub normal: f64,
    pub part: Part,
}

/// Which of the driver's two color stages a slider ends up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Matrix,
    Curve,
}

/// A setting with a few fixed values, passed to the driver as it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub key: &'static str,
    pub label: &'static str,
    /// The name of the property in the driver.
    pub property: &'static str,
    /// A wrong value can leave the monitor black, so it is applied on trial.
    pub trial: bool,
}

const fn slider(
    key: &'static str,
    label: &'static str,
    range: (f64, f64, f64),
    normal: f64,
    part: Part,
) -> Slider {
    Slider { key, label, min: range.0, max: range.1, step: range.2, normal, part }
}

pub const SLIDERS: [Slider; 7] = [
    slider("saturation", "Saturation", (0.0, 200.0, 5.0), 100.0, Part::Matrix),
    slider("hue", "Hue", (-180.0, 180.0, 5.0), 0.0, Part::Matrix),
    slider("warmth", "Warmth", (3000.0, 10000.0, 100.0), 6500.0, Part::Matrix),
    slider("tint", "Tint", (-100.0, 100.0, 5.0), 0.0, Part::Matrix),
    slider("brightness", "Brightness", (-50.0, 50.0, 5.0), 0.0, Part::Curve),
    slider("contrast", "Contrast", (50.0, 150.0, 5.0), 100.0, Part::Curve),
    slider("gamma", "Gamma", (0.5, 2.0, 0.05), 1.0, Part::Curve),
];

pub const CHOICES: [Choice; 6] = [
    Choice { key: "depth", label: "Color depth limit", property: "max bpc", trial: true },
    Choice { key: "scaling", label: "Scaling", property: "scaling mode", trial: true },
    Choice { key: "filter", label: "Scaling filter", property: "SCALING_FILTER", trial: false },
    Choice { key: "aspect", label: "Aspect ratio", property: "aspect ratio", trial: true },
    Choice { key: "content", label: "Content type", property: "content type", trial: false },
    Choice { key: "audio", label: "Sound over HDMI", property: "audio", trial: true },
];

pub fn slider_by_key(key: &str) -> Option<&'static Slider> {
    SLIDERS.iter().find(|s| s.key == key)
}

pub fn choice_by_key(key: &str) -> Option<&'static Choice> {
    CHOICES.iter().find(|c| c.key == key)
}

pub fn label(key: &str) -> &'static str {
    slider_by_key(key)
        .map(|s| s.label)
        .or_else(|| choice_by_key(key).map(|c| c.label))
        .unwrap_or("This setting")
}

impl Slider {
    /// The nearest step inside the range.
    pub fn snap(&self, value: f64) -> f64 {
        let steps = ((value - self.min) / self.step).round();
        let snapped = (self.min + steps * self.step).clamp(self.min, self.max);
        // Keeps 0.05 steps free of binary dust, so equal values compare equal.
        (snapped * 1000.0).round() / 1000.0
    }

    /// Where a value lies on the slider, and the other way round. Warmth counts in
    /// kelvins, of which a warm picture has fewer, so its slider runs backwards.
    pub fn mirror(&self, value: f64) -> f64 {
        if self.key == "warmth" { self.min + self.max - value } else { value }
    }

    /// The value as the user reads it.
    pub fn text(&self, value: f64) -> String {
        match self.key {
            "saturation" | "contrast" => format!("{value:.0}%"),
            "hue" => format!("{value:.0}°"),
            "warmth" => format!("{value:.0} K"),
            "gamma" => format!("{value:.2}"),
            _ => format!("{value:.0}"),
        }
    }
}

/// The driver's name for a value, in the words of the app.
pub fn value_name(key: &str, driver_name: &str) -> String {
    let name = match (key, driver_name) {
        ("scaling", "Full") => "Fill the screen",
        ("scaling", "Full aspect") => "Keep proportions",
        ("filter", "Default") => "Smooth",
        ("filter", "Nearest Neighbor") => "Sharp pixels",
        ("content", "No Data") => "None",
        ("audio", "force-dvi") => "Off, as DVI",
        ("audio", "off") => "Off",
        ("audio", "auto") => "Automatic",
        ("audio", "on") => "On",
        (_, other) => other,
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_stays_on_the_steps_and_in_the_range() {
        let gamma = slider_by_key("gamma").unwrap();
        assert_eq!(gamma.snap(1.0300001), 1.05);
        assert_eq!(gamma.snap(9.0), 2.0);
        assert_eq!(gamma.snap(-1.0), 0.5);
        let warmth = slider_by_key("warmth").unwrap();
        assert_eq!(warmth.snap(6549.0), 6500.0);
    }

    #[test]
    fn every_normal_value_is_a_step() {
        for s in SLIDERS {
            assert_eq!(s.snap(s.normal), s.normal, "{}", s.key);
        }
    }

    #[test]
    fn warm_is_on_the_right() {
        let warmth = slider_by_key("warmth").unwrap();
        assert_eq!(warmth.mirror(warmth.max), warmth.min);
        for s in SLIDERS {
            assert_eq!(s.mirror(s.mirror(s.min)), s.min, "{}", s.key);
            assert_eq!(s.mirror(s.normal), s.normal, "{}", s.key);
        }
    }

    #[test]
    fn keys_are_unique() {
        let mut keys: Vec<_> =
            SLIDERS.iter().map(|s| s.key).chain(CHOICES.iter().map(|c| c.key)).collect();
        let count = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), count);
    }
}
