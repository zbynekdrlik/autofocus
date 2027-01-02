//! What is known about a clip: `clips/<name>.txt`, first what it is and its limits, then who is
//! where. Places are those of the middle of the head in the full picture.

use af_core::target::May;
use std::path::PathBuf;
use std::str::FromStr;

/// How much of a head is seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Whole,
    /// Partly covered, or turned to a sliver.
    Partly,
    Hidden,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// Seconds from the start of the clip.
    pub at: f64,
    pub who: char,
    pub x: f64,
    pub y: f64,
    pub seen: Seen,
}

/// What a version may do at most: what the last one has reached (`.claude/rules/af-replay.md`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Seconds on somebody else or on a place where nobody is: in the worst play, in the mean of
    /// all plays, and in one piece in the worst.
    pub others: f64,
    pub mean: f64,
    pub longest: f64,
    /// Percent of the time in which the held person is seen and has the square, in the mean of all
    /// plays: in a single one it is luck (`turned-among-singers` 6 to 57 %). And in the worst play: one
    /// that loses the person completely is not seen in the mean.
    pub right: f64,
    pub least: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub name: String,
    pub held: char,
    /// The button is pressed then, and this one is held from then on.
    pub presses: Vec<(f64, char)>,
    /// The camera is on the next one then, and nobody presses: this one should be held from then on.
    /// With any of these, another person may be taken without the button.
    pub goes: Vec<(f64, char)>,
    /// A new scene begins then, and allows another person for a while.
    pub scenes: Vec<f64>,
    /// Where somebody is chosen at first.
    pub wish: (f64, f64),
    /// The width of a head, in pixels.
    pub head: f64,
    /// Seconds between two marks.
    pub step: f64,
    /// For the pictures, and for the numbers taken out of them.
    pub pictures: Limits,
    pub numbers: Limits,
    pub marks: Vec<Mark>,
}

fn value<T: FromStr>(words: &mut std::str::SplitWhitespace) -> Result<T, String> {
    let word = words.next().ok_or("a value is missing")?;
    word.parse().map_err(|_| format!("{word:?} is wrong"))
}

impl Clip {
    fn directory() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("clips")
    }

    /// The names of all clips.
    pub fn all() -> Result<Vec<String>, String> {
        let list = std::fs::read_dir(Self::directory()).map_err(|e| e.to_string())?;
        let names = list.filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            Some(name.strip_suffix(".txt")?.to_owned())
        });
        let mut names: Vec<String> = names.collect();
        names.sort();
        Ok(names)
    }

    pub fn load(name: &str) -> Result<Self, String> {
        let path = Self::directory().join(format!("{name}.txt"));
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
        Self::parse(name, &text)
    }

    pub fn parse(name: &str, text: &str) -> Result<Self, String> {
        let limits = Limits {
            others: 0.0,
            mean: 0.0,
            longest: 0.0,
            right: 100.0,
            least: 100.0,
        };
        let mut clip = Self {
            name: name.to_owned(),
            held: '-',
            presses: Vec::new(),
            goes: Vec::new(),
            scenes: Vec::new(),
            wish: (960.0, 300.0),
            head: 0.0,
            step: 0.0,
            pictures: limits,
            numbers: limits,
            marks: Vec::new(),
        };
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default();
            clip.read(line)
                .map_err(|e| format!("{name}, line {}: {e}", i + 1))?;
        }
        if clip.held == '-' || clip.head <= 0.0 || clip.step <= 0.0 || clip.marks.is_empty() {
            return Err(format!("{name}: held, head, step or the marks are missing"));
        }
        Ok(clip)
    }

    fn read(&mut self, line: &str) -> Result<(), String> {
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else {
            return Ok(());
        };
        let words = &mut words;
        match first {
            "held" => self.held = value(words)?,
            "press" => self.presses.push((value(words)?, value(words)?)),
            "goes" => self.goes.push((value(words)?, value(words)?)),
            "scene" => self.scenes.push(value(words)?),
            "wish" => self.wish = (value(words)?, value(words)?),
            "head" => self.head = value(words)?,
            "step" => self.step = value(words)?,
            "pictures" | "numbers" => {
                let limits = Limits {
                    others: value(words)?,
                    mean: value(words)?,
                    longest: value(words)?,
                    right: value(words)?,
                    least: value(words)?,
                };
                if first == "numbers" {
                    self.numbers = limits;
                } else {
                    self.pictures = limits;
                }
            }
            at => {
                let at = at.parse().map_err(|_| format!("{at:?} is unknown"))?;
                let who = value(words)?;
                let (x, y) = (value(words)?, value(words)?);
                let seen = match words.next() {
                    Some("v") => Seen::Whole,
                    Some("p") => Seen::Partly,
                    Some("h") => Seen::Hidden,
                    other => return Err(format!("{other:?} is not v, p or h")),
                };
                self.marks.push(Mark {
                    at,
                    who,
                    x,
                    y,
                    seen,
                });
            }
        }
        Ok(())
    }

    /// Whether another person may be taken without the button at this time.
    pub fn may_choose(&self, at: f64) -> May {
        // As in `Hall::may_choose`.
        let new = |began: &f64| (began + 3.0..began + 20.0).contains(&at);
        let worship = self.scenes.is_empty() && !self.goes.is_empty();
        if self.scenes.iter().any(new) {
            May::Gone
        } else if worship {
            May::Left
        } else {
            May::No
        }
    }

    /// From when on somebody else should be held, with the button and without it.
    pub fn changes(&self) -> impl Iterator<Item = (f64, char)> {
        self.presses.iter().chain(&self.goes).copied()
    }

    /// Who should be held at this time.
    pub fn held_at(&self, at: f64) -> char {
        let last = self.changes().filter(|c| c.0 <= at);
        let last = last.max_by(|a, b| a.0.total_cmp(&b.0));
        last.map_or(self.held, |c| c.1)
    }

    /// Everybody who should be held at some time, in this order.
    pub fn all_held(&self) -> Vec<char> {
        let mut all = vec![self.held];
        for (_, who) in self.changes() {
            if !all.contains(&who) {
                all.push(who);
            }
        }
        all
    }
}
