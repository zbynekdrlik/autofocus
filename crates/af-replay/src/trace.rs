//! A trace: how the sharpness of the face and of the chest and the size of the face went, each as a
//! part of what is usual around that moment. Played over a simulated lens it says what the steering
//! makes of a real head. What the real lens did is still in it, so its place is there too: only a
//! stretch where it stood right says something about the head alone.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// What is usual is taken from so much time before and after, once for every second.
const AROUND_MS: u64 = 20_000;
/// The sharpness that a quarter of the pictures exceed counts as the usual one.
const USUAL: f64 = 0.75;
const MIDDLE: f64 = 0.5;

/// One picture. As text: the values in this order, `-` for one that is not known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// Since the first one.
    pub ms: u64,
    pub face: f64,
    pub chest: Option<f64>,
    pub size: f64,
    /// Where the camera said that the lens was.
    pub focus: Option<f64>,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = |value: Option<f64>, digits: usize| {
            value.map_or("-".to_owned(), |v| format!("{v:.digits$}"))
        };
        let (chest, focus) = (text(self.chest, 3), text(self.focus, 5));
        let Self { ms, face, size, .. } = self;
        write!(f, "{ms} {face:.3} {chest} {size:.3} {focus}")
    }
}

impl FromStr for Step {
    type Err = String;

    fn from_str(line: &str) -> Result<Self, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [ms, face, chest, size, focus] = words[..] else {
            return Err(format!("no five values: {line}"));
        };
        let number = |word: &str| word.parse::<f64>().map_err(|e| format!("{word}: {e}"));
        let maybe = |word: &str| (word != "-").then(|| number(word)).transpose();
        Ok(Self {
            ms: ms.parse().map_err(|e| format!("{ms}: {e}"))?,
            face: number(face)?,
            chest: maybe(chest)?,
            size: number(size)?,
            focus: maybe(focus)?,
        })
    }
}

/// A picture with the face, as it was recorded.
struct Seen {
    ms: u64,
    face: f64,
    chest: Option<f64>,
    size: f64,
    focus: Option<f64>,
}

/// The pictures with a face in these answers of one run of the service, in any order.
pub fn from_recording(answers: &[String]) -> Result<Vec<Step>, String> {
    let (mut run, mut seen) = (None, BTreeMap::new());
    for answer in answers {
        let answer: Value = serde_json::from_str(answer).map_err(|e| e.to_string())?;
        let id = answer["runId"].as_str().ok_or("no recording")?.to_owned();
        if *run.get_or_insert_with(|| id.clone()) != id {
            return Err("the service was started again between the files".into());
        }
        let columns = answer["columns"].as_array().ok_or("no columns")?;
        let place = |name: &str| {
            let at = columns.iter().position(|c| c == name);
            at.ok_or_else(|| format!("no column {name}"))
        };
        let [n, ms, face, chest, width, height] =
            ["n", "ms", "sharpness", "chest", "width", "height"].map(place);
        let (n, ms, face, chest) = (n?, ms?, face?, chest?);
        let (width, height, zoom) = (width?, height?, place("zoom")?);
        let (what, focus) = (place("seen")?, place("focus")?);
        for row in answer["rows"].as_array().ok_or("no rows")? {
            let number = |column: usize| row[column].as_f64();
            if row[what] != "face" {
                continue;
            }
            let (Some(n), Some(ms)) = (row[n].as_u64(), row[ms].as_u64()) else {
                return Err(format!("a row without its number or time: {row}"));
            };
            let values = (number(face), number(width), number(height), number(zoom));
            // Without the zoom the size says nothing.
            let (Some(face), Some(width), Some(height), Some(zoom)) = values else {
                continue;
            };
            let size = (width * height).sqrt() / zoom;
            seen.insert(
                n,
                Seen {
                    ms,
                    face,
                    chest: number(chest),
                    size,
                    focus: number(focus),
                },
            );
        }
    }
    let seen: Vec<Seen> = seen.into_values().collect();
    let Some(first) = seen.first().map(|s| s.ms) else {
        return Err("no picture with a face, its size and the zoom".into());
    };
    let mut steps = Vec::with_capacity(seen.len());
    let (mut second, mut usual) = (None, (1.0, 1.0, 1.0));
    for s in &seen {
        let now = s.ms.saturating_sub(first);
        if second.replace(now / 1000) != Some(now / 1000) {
            let from = seen.partition_point(|o| o.ms + AROUND_MS < s.ms);
            let to = seen.partition_point(|o| o.ms <= s.ms + AROUND_MS);
            let near = &seen[from..to];
            usual = (
                part(near.iter().map(|o| o.face), USUAL),
                part(near.iter().filter_map(|o| o.chest), USUAL),
                part(near.iter().map(|o| o.size), MIDDLE),
            );
        }
        steps.push(Step {
            ms: now,
            face: s.face / usual.0,
            chest: s.chest.map(|chest| chest / usual.1),
            size: s.size / usual.2,
            focus: s.focus,
        });
    }
    Ok(steps)
}

/// The value that this part of them does not exceed, at least a little.
fn part(values: impl Iterator<Item = f64>, part: f64) -> f64 {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    let at = (values.len().saturating_sub(1) as f64 * part) as usize;
    values.get(at).copied().unwrap_or(1.0).max(0.01)
}
