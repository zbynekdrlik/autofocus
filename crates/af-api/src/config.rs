//! The settings an operator can change.

use af_core::controller;
use af_core::lens;
use af_core::sharpness::Region;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The grabber always delivers this size.
pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;
/// The smallest side of the area.
pub const MIN_SIDE: usize = 64;

/// The part of the picture that has to be sharp, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl From<Area> for Region {
    fn from(a: Area) -> Self {
        Self {
            x: a.x,
            y: a.y,
            width: a.width,
            height: a.height,
        }
    }
}

/// The lens on the camera, see [`lens::Lens`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lens {
    #[default]
    #[serde(rename = "lumix_100_300")]
    Lumix100To300,
    #[serde(rename = "canon_24_105")]
    Canon24To105,
    #[serde(rename = "canon_24_105_speed_booster")]
    Canon24To105Reduced,
    #[serde(rename = "canon_70_200")]
    Canon70To200,
    #[serde(rename = "canon_16_35")]
    Canon16To35,
}

/// In the first range only the 16-35 can be on the camera, above the second one only the 24-105.
/// Each is a millimetre beside the end of the other lens, because the camera rounds.
const ONLY_WIDE: std::ops::Range<f64> = 15.0..23.0;
const ONLY_LONG: f64 = 36.0;

impl Lens {
    /// The lens that is on the camera when it tells this focal length. Two lenses of Poprad are
    /// changed between their cameras, and a Pocket 6K tells no name (#29). Every other lens stays
    /// what it is set to, and between the two limits these do too.
    pub fn at(self, focal_length: f64) -> Self {
        match self {
            Self::Canon24To105 | Self::Canon16To35 if ONLY_WIDE.contains(&focal_length) => {
                Self::Canon16To35
            }
            Self::Canon24To105 | Self::Canon16To35 if focal_length > ONLY_LONG => {
                Self::Canon24To105
            }
            _ => self,
        }
    }

    /// Its focal lengths, as written on it.
    pub fn millimetres(self) -> &'static str {
        match self {
            Self::Lumix100To300 => "100–300",
            Self::Canon24To105 | Self::Canon24To105Reduced => "24–105",
            Self::Canon70To200 => "70–200",
            Self::Canon16To35 => "16–35",
        }
    }
}

impl From<Lens> for lens::Lens {
    fn from(lens: Lens) -> Self {
        match lens {
            Lens::Lumix100To300 => Self::Lumix100To300,
            Lens::Canon24To105 => Self::Canon24To105,
            Lens::Canon24To105Reduced => Self::Canon24To105Reduced,
            Lens::Canon70To200 => Self::Canon70To200,
            Lens::Canon16To35 => Self::Canon16To35,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// How the focus goes with the zoom and the distance depends on it.
    pub lens: Lens,
    /// Measure the face nearest to the middle of `area` and follow it. Otherwise measure `area`.
    pub follow_face: bool,
    pub area: Area,
    /// Distance of the outer measurements, see [`controller::Config::probe`].
    pub probe: f64,
    /// Largest distance from where autofocus was switched on.
    pub max_travel: f64,
    /// Time from a command to the picture that shows it, in milliseconds. 65 to 104 on cam5, longer
    /// when the command or the picture goes by radio.
    pub picture_delay_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        let core = controller::Config::default();
        Self {
            lens: Lens::default(),
            follow_face: true,
            area: Area {
                x: 720,
                y: 270,
                width: 480,
                height: 540,
            },
            probe: core.probe,
            max_travel: core.max_travel,
            picture_delay_ms: core.delay_ms,
        }
    }
}

const PROBE: (f64, f64) = (0.001, 0.02);
const TRAVEL: (f64, f64) = (0.005, 0.5);
const DELAY: (u64, u64) = (40, 500);

impl Config {
    /// Refuse values the service cannot work with. The text starts with the field.
    pub fn check(&self) -> Result<(), String> {
        let a = self.area;
        let fits = |start: usize, size: usize, limit: usize| {
            size >= MIN_SIDE && start.checked_add(size).is_some_and(|end| end <= limit)
        };
        if !fits(a.x, a.width, WIDTH) || !fits(a.y, a.height, HEIGHT) {
            return Err(format!(
                "area must lie inside {WIDTH}x{HEIGHT} and be at least {MIN_SIDE} pixels on each side"
            ));
        }
        for (name, value, (low, high)) in [
            ("probe", self.probe, PROBE),
            ("max_travel", self.max_travel, TRAVEL),
        ] {
            if !(low..=high).contains(&value) {
                return Err(format!("{name} must be between {low} and {high}"));
            }
        }
        let (low, high) = DELAY;
        if !(low..=high).contains(&self.picture_delay_ms) {
            return Err(format!("picture_delay_ms must be between {low} and {high}"));
        }
        if self.max_travel < 2.0 * self.probe {
            return Err("max_travel must be at least twice the probe".into());
        }
        Ok(())
    }

    pub fn controller(&self) -> controller::Config {
        let core = controller::Config::default();
        controller::Config {
            lens: self.lens.into(),
            probe: self.probe,
            // Keeps the proportion of the values measured on cam5.
            max_step: core.max_step * self.probe / core.probe,
            max_travel: self.max_travel,
            delay_ms: self.picture_delay_ms,
            ..core
        }
    }

    /// The JSON Schema of the settings, for dcontroller's form.
    pub fn schema() -> Value {
        let pixels = |title: &str, min: usize, max: usize| json!({"type": "integer", "title": title, "unit": "px", "minimum": min, "maximum": max});
        json!({
            "type": "object",
            "title": "Autofocus",
            "properties": {
                "lens": {"type": "string", "title": "Lens", "enum": [Lens::Lumix100To300, Lens::Canon24To105, Lens::Canon24To105Reduced, Lens::Canon70To200, Lens::Canon16To35]},
                "follow_face": {"type": "boolean", "title": "Follow the face"},
                "area": {
                    "type": "object",
                    "title": "Area kept sharp",
                    "properties": {
                        "x": pixels("Left", 0, WIDTH - MIN_SIDE),
                        "y": pixels("Top", 0, HEIGHT - MIN_SIDE),
                        "width": pixels("Width", MIN_SIDE, WIDTH),
                        "height": pixels("Height", MIN_SIDE, HEIGHT),
                    },
                    "required": ["x", "y", "width", "height"],
                },
                "probe": {"type": "number", "title": "Focus test step", "minimum": PROBE.0, "maximum": PROBE.1},
                "max_travel": {"type": "number", "title": "Largest focus travel", "minimum": TRAVEL.0, "maximum": TRAVEL.1},
                "picture_delay_ms": {"type": "integer", "title": "Delay of the picture", "unit": "ms", "minimum": DELAY.0, "maximum": DELAY.1},
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_valid_and_match_the_controller() {
        let c = Config::default();
        assert_eq!(c.check(), Ok(()));
        assert_eq!(c.controller(), controller::Config::default());
    }

    #[test]
    fn a_bigger_probe_takes_bigger_steps() {
        let c = Config {
            probe: 0.008,
            ..Config::default()
        };
        assert!((c.controller().max_step - 0.024).abs() < 1e-12);
    }

    #[test]
    fn the_delay_of_the_picture_can_be_set_and_is_85_ms_when_an_old_file_has_none() {
        let told = |text: &str| serde_json::from_str::<Config>(text).map(|c| c.controller());
        assert_eq!(told("{}").unwrap(), controller::Config::default());
        for good in [40, 250, 500] {
            let text = format!(r#"{{"picture_delay_ms": {good}}}"#);
            let config = serde_json::from_str::<Config>(&text).unwrap();
            assert_eq!(config.check(), Ok(()));
            assert_eq!(config.controller().delay_ms, good);
        }
        for bad in [0, 39, 501] {
            let text = format!(r#"{{"picture_delay_ms": {bad}}}"#);
            let error = serde_json::from_str::<Config>(&text).unwrap().check();
            assert!(error.unwrap_err().starts_with("picture_delay_ms"), "{bad}");
        }
        let schema = Config::schema();
        assert_eq!(schema["properties"]["picture_delay_ms"]["maximum"], 500);
    }

    #[test]
    fn the_two_lenses_of_poprad_are_told_apart_by_the_focal_length() {
        let (wide, long) = (Lens::Canon16To35, Lens::Canon24To105);
        for set in [wide, long] {
            for mm in [16.0, 20.0, 22.0] {
                assert_eq!(set.at(mm), wide, "{mm}");
            }
            for mm in [37.0, 56.0, 105.0] {
                assert_eq!(set.at(mm), long, "{mm}");
            }
            // Both can be there, also when the camera rounds. And no lens of ours tells 1 mm.
            for mm in [1.0, 10.0, 23.0, 24.0, 30.0, 35.0, 36.0] {
                assert_eq!(set.at(mm), set, "{mm}");
            }
        }
    }

    #[test]
    fn another_lens_is_never_changed_by_the_focal_length() {
        for set in [
            Lens::Lumix100To300,
            Lens::Canon24To105Reduced,
            Lens::Canon70To200,
        ] {
            for mm in [1.0, 16.0, 30.0, 105.0, 300.0] {
                assert_eq!(set.at(mm), set, "{mm}");
            }
        }
    }

    #[test]
    fn the_lens_can_be_chosen_and_is_the_lumix_when_an_old_file_has_none() {
        let told = |text: &str| serde_json::from_str::<Config>(text).map(|c| c.controller().lens);
        assert_eq!(told("{}").unwrap(), lens::Lens::Lumix100To300);
        let canon = told(r#"{"lens": "canon_24_105"}"#).unwrap();
        assert_eq!(canon, lens::Lens::Canon24To105);
        let reduced = told(r#"{"lens": "canon_24_105_speed_booster"}"#).unwrap();
        assert_eq!(reduced, lens::Lens::Canon24To105Reduced);
        let long = told(r#"{"lens": "canon_70_200"}"#).unwrap();
        assert_eq!(long, lens::Lens::Canon70To200);
        let wide = told(r#"{"lens": "canon_16_35"}"#).unwrap();
        assert_eq!(wide, lens::Lens::Canon16To35);
        assert!(told(r#"{"lens": "another"}"#).is_err());
        let names = &Config::schema()["properties"]["lens"]["enum"];
        assert_eq!(
            names,
            &json!([
                "lumix_100_300",
                "canon_24_105",
                "canon_24_105_speed_booster",
                "canon_70_200",
                "canon_16_35"
            ])
        );
    }

    #[test]
    fn bad_values_are_refused_by_name() {
        let good = Config::default();
        let area = |x, y, width, height| Config {
            area: Area {
                x,
                y,
                width,
                height,
            },
            ..good
        };
        for (config, field) in [
            (area(1500, 0, 480, 540), "area"),
            (area(0, 600, 480, 540), "area"),
            (area(0, 0, 63, 540), "area"),
            (area(0, 0, 480, 63), "area"),
            (area(usize::MAX, 0, 480, 540), "area"),
            (Config { probe: 0.0, ..good }, "probe"),
            (
                Config {
                    probe: f64::NAN,
                    ..good
                },
                "probe",
            ),
            (
                Config {
                    max_travel: 0.6,
                    ..good
                },
                "max_travel",
            ),
            (
                Config {
                    probe: 0.02,
                    max_travel: 0.03,
                    ..good
                },
                "max_travel",
            ),
        ] {
            let error = config.check().unwrap_err();
            assert!(error.starts_with(field), "{config:?}: {error}");
        }
    }
}
