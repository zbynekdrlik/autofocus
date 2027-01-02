//! What the engine saw and did in the last half hour, one row for every picture, so that a bad minute
//! can be looked at afterwards and played again. Only numbers, only in memory.
//!
//! The engine writes with [`Writer`], the HTTP side copies a piece with [`Recorder::since`]. The
//! engine never waits for it.

use crate::engine::{Happened, Moment};
use crate::eye::{Person, Sight};
use af_api::Activity;
use af_core::controller::OnAir;
use af_core::lens::Lens;
use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

/// Half an hour with 30 pictures a second.
pub const ROWS: usize = 54_000;
pub const EVENTS: usize = 2_000;
/// One answer has at most so many rows.
pub const PIECE: usize = 3_000;

/// The names of the values of a row, in their order. Times are in milliseconds on the clock of the
/// pictures, `focusAt` and `sentAt` are when the camera answered.
const COLUMNS: [&str; 18] = [
    "ms",
    "focus",
    "focusAt",
    "sent",
    "sentAt",
    "zoom",
    "x",
    "y",
    "width",
    "height",
    "seen",
    "sharpness",
    "chest",
    "brightness",
    "expected",
    "state",
    "onAir",
    "n",
];

/// One picture. A value that is not known is `NAN`, a time `i32::MAX`.
#[derive(Debug, Clone, Copy)]
struct Row {
    n: u64,
    ms: u64,
    focus: f32,
    sent: f32,
    /// How much later than the picture.
    focus_at: i32,
    sent_at: i32,
    zoom: f32,
    /// The left top corner, the width and the height of the held face.
    face: [f32; 4],
    sharpness: f32,
    chest: f32,
    brightness: f32,
    expected: f32,
    seen: &'static str,
    state: Activity,
    on_air: OnAir,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    On,
    Off,
    /// The button was pressed, and whether it chose somebody else.
    Hfr {
        another: bool,
    },
    /// Another person was taken without the button.
    Another,
    Search {
        begins: bool,
    },
    Zoom {
        begins: bool,
        millimetres: f64,
    },
    Engine(Happened),
}

#[derive(Debug, Clone)]
struct Noted {
    n: u64,
    ms: u64,
    event: Event,
}

#[derive(Debug, Clone)]
enum Entry {
    Row(Row),
    Event(u64, Event),
}

#[derive(Debug, Default)]
struct Kept {
    /// The number of the next entry, whether row or event.
    next: u64,
    /// Everything from this number on is still there.
    whole_from: u64,
    rows: VecDeque<Row>,
    events: VecDeque<Noted>,
}

impl Kept {
    fn push(&mut self, entry: Entry) {
        let n = self.next;
        self.next += 1;
        let gone = match entry {
            Entry::Row(row) => {
                let full = self.rows.len() >= ROWS;
                let gone = full.then(|| self.rows.pop_front()).flatten().map(|r| r.n);
                self.rows.push_back(Row { n, ..row });
                gone
            }
            Entry::Event(ms, event) => {
                let full = self.events.len() >= EVENTS;
                let gone = full.then(|| self.events.pop_front()).flatten();
                self.events.push_back(Noted { n, ms, event });
                gone.map(|e| e.n)
            }
        };
        if let Some(gone) = gone {
            self.whole_from = self.whole_from.max(gone + 1);
        }
    }
}

/// The last half hour, shared by the engine and the HTTP side.
#[derive(Debug, Clone)]
pub struct Recorder(Arc<Mutex<Kept>>);

impl Default for Recorder {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Kept {
            rows: VecDeque::with_capacity(ROWS),
            events: VecDeque::with_capacity(EVENTS),
            ..Kept::default()
        })))
    }
}

/// A piece of the recording.
#[derive(Debug)]
pub struct Piece {
    rows: Vec<Row>,
    events: Vec<Noted>,
    next: u64,
    more: bool,
    whole: bool,
}

impl Recorder {
    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Everything from number `since` on, but at most [`PIECE`] rows.
    pub fn since(&self, since: u64) -> Piece {
        let kept = self.lock();
        // A number from before a restart.
        let since = if since > kept.next { 0 } else { since };
        let from = kept.rows.partition_point(|r| r.n < since);
        let rows: Vec<Row> = kept.rows.range(from..).take(PIECE).copied().collect();
        let end = kept.rows.get(from + rows.len()).map(|r| r.n);
        let next = end.unwrap_or(kept.next);
        let events = kept.events.iter();
        let events = events.filter(|e| (since..next).contains(&e.n));
        Piece {
            rows,
            events: events.cloned().collect(),
            next,
            more: end.is_some(),
            whole: since >= kept.whole_from,
        }
    }
}

/// How the camera with this lens tells its focus: from the lens itself, or it repeats the command.
fn read_back(lens: Lens) -> &'static str {
    match lens {
        // Pocket 4K: it tells the way of a move, and where a lens went by itself.
        Lens::Lumix100To300 => "lens",
        // Pocket 6K: 5 ms after a command it tells the commanded position.
        Lens::Canon24To105 | Lens::Canon70To200 | Lens::Canon16To35 => "command",
        Lens::Canon24To105Reduced => "unknown",
    }
}

fn state_name(state: Activity) -> &'static str {
    match state {
        Activity::Off => "off",
        Activity::Waiting => "waiting",
        Activity::NoFace => "noface",
        Activity::Holding => "holding",
        Activity::Searching => "searching",
    }
}

fn on_air_name(on_air: OnAir) -> &'static str {
    match on_air {
        OnAir::Unknown => "unknown",
        OnAir::Program => "program",
        OnAir::Preview => "preview",
        OnAir::No => "no",
    }
}

impl Piece {
    /// The answer of `GET /api/recording`. `clock` is now on the clock of the pictures and as the time
    /// of day, both in milliseconds.
    pub fn json(&self, run_id: &str, lens: Lens, clock: (u64, u64)) -> String {
        let mut out = String::with_capacity(400 + 130 * self.rows.len());
        // Writing into a string cannot fail.
        let _ = write!(
            out,
            "{{\"runId\":{},\"version\":\"{}\",\"readBack\":\"{}\",\"clock\":{{\"ms\":{},\"unixMs\":{}}},\
             \"next\":{},\"more\":{},\"whole\":{},\"columns\":{},\"rows\":[",
            serde_json::json!(run_id),
            env!("CARGO_PKG_VERSION"),
            read_back(lens),
            clock.0,
            clock.1,
            self.next,
            self.more,
            self.whole,
            serde_json::json!(COLUMNS),
        );
        for (i, row) in self.rows.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            row.write(&mut out);
        }
        out.push_str("],\"events\":[");
        for (i, noted) in self.events.iter().enumerate() {
            out.push_str(if i == 0 { "\n" } else { ",\n" });
            out.push_str(&noted.json().to_string());
        }
        out.push_str("]}\n");
        out
    }
}

impl Row {
    fn write(&self, out: &mut String) {
        let number = |out: &mut String, value: f32, decimals: usize| {
            let _ = if value.is_finite() {
                write!(out, "{value:.decimals$},")
            } else {
                write!(out, "null,")
            };
        };
        let time = |out: &mut String, later: i32| {
            let _ = if later == i32::MAX {
                write!(out, "null,")
            } else {
                write!(out, "{},", self.ms.saturating_add_signed(later.into()))
            };
        };
        let _ = write!(out, "[{},", self.ms);
        number(out, self.focus, 5);
        time(out, self.focus_at);
        number(out, self.sent, 5);
        time(out, self.sent_at);
        number(out, self.zoom, 1);
        for side in self.face {
            number(out, side, 1);
        }
        let _ = write!(out, "\"{}\",", self.seen);
        number(out, self.sharpness, 2);
        number(out, self.chest, 2);
        number(out, self.brightness, 1);
        number(out, self.expected, 2);
        let (state, on_air) = (state_name(self.state), on_air_name(self.on_air));
        let _ = write!(out, "\"{state}\",\"{on_air}\",{}]", self.n);
    }
}

impl Noted {
    fn json(&self) -> serde_json::Value {
        let ends = |begins: bool, what: [&'static str; 2]| what[usize::from(!begins)];
        let (what, focus, zoom, text) = match &self.event {
            Event::On => ("on", None, None, None),
            Event::Off => ("off", None, None, None),
            Event::Hfr { another: true } => ("hfrAnotherPerson", None, None, None),
            Event::Hfr { another: false } => ("hfrSamePerson", None, None, None),
            Event::Another => ("anotherPerson", None, None, None),
            Event::Search { begins } => {
                let what = ends(*begins, ["searchBegins", "searchEnds"]);
                (what, None, None, None)
            }
            Event::Zoom {
                begins,
                millimetres,
            } => {
                let what = ends(*begins, ["zoomBegins", "zoomEnds"]);
                (what, None, Some(*millimetres), None)
            }
            Event::Engine(Happened::Moved { to }) => ("lensMoved", Some(*to), None, None),
            Event::Engine(Happened::Chosen { focus }) => ("focusByHand", Some(*focus), None, None),
            Event::Engine(Happened::NoLens { why }) => ("relayFails", None, None, Some(why)),
            Event::Engine(Happened::LensBack) => ("relayWorks", None, None, None),
        };
        let mut json = serde_json::json!({"n": self.n, "ms": self.ms, "what": what});
        if let Some(focus) = focus {
            json["focus"] = focus.into();
        }
        if let Some(zoom) = zoom {
            json["zoom"] = zoom.into();
        }
        if let Some(text) = text {
            json["text"] = text.as_str().into();
        }
        json
    }
}

/// The engine's side. It never waits: what cannot be written now follows with the next picture.
#[derive(Debug)]
pub struct Writer {
    recorder: Recorder,
    waiting: VecDeque<Entry>,
    searching: bool,
    zooming: bool,
}

impl Writer {
    pub fn new(recorder: Recorder) -> Self {
        Self {
            recorder,
            waiting: VecDeque::new(),
            searching: false,
            zooming: false,
        }
    }

    pub fn event(&mut self, ms: u64, event: Event) {
        self.waiting.push_back(Entry::Event(ms, event));
        self.flush();
    }

    /// Autofocus was switched.
    pub fn switched(&mut self, ms: u64, on: bool) {
        (self.searching, self.zooming) = (false, false);
        self.event(ms, if on { Event::On } else { Event::Off });
    }

    /// The picture captured at `ms`: what was seen in it, and what the engine made of it.
    pub fn picture(&mut self, ms: u64, sight: &Sight, person: Person, engine: Moment) {
        let (seen, frame, zoom, zooming) = match sight {
            Sight::Measured(f) => ("face", Some(f), f.zoom, f.zooming),
            Sight::Back(f) => ("back", Some(f), f.zoom, f.zooming),
            Sight::Guess { zoom, zooming, .. } => ("guess", None, *zoom, *zooming),
            Sight::NoFace { zoom, zooming, .. } => ("nobody", None, *zoom, *zooming),
        };
        let searching = engine.activity == Activity::Searching;
        if std::mem::replace(&mut self.searching, searching) != searching {
            let event = Event::Search { begins: searching };
            self.waiting.push_back(Entry::Event(ms, event));
        }
        if let Some(millimetres) = zoom
            && std::mem::replace(&mut self.zooming, zooming) != zooming
        {
            let event = Event::Zoom {
                begins: zooming,
                millimetres,
            };
            self.waiting.push_back(Entry::Event(ms, event));
        }
        let number = |value: Option<f64>| value.map_or(f32::NAN, |v| v as f32);
        let later = |at: Option<(u64, f64)>| {
            at.map_or(i32::MAX, |(at, _)| {
                let later = at as i64 - ms as i64;
                later.clamp(i32::MIN.into(), (i32::MAX - 1).into()) as i32
            })
        };
        let face = person.face.map(|f| {
            let corner = (f.x - f.width / 2.0, f.y - f.height / 2.0);
            [corner.0, corner.1, f.width, f.height].map(|v| v as f32)
        });
        self.waiting.push_back(Entry::Row(Row {
            n: 0,
            ms,
            focus: number(engine.told.map(|t| t.1)),
            sent: number(engine.sent.map(|s| s.1)),
            focus_at: later(engine.told),
            sent_at: later(engine.sent),
            zoom: number(zoom),
            face: face.unwrap_or([f32::NAN; 4]),
            sharpness: number(frame.map(|f| f.sharpness)),
            chest: number(person.chest),
            brightness: number(frame.map(|f| f.brightness)),
            expected: number(engine.expected),
            seen,
            state: engine.activity,
            on_air: engine.on_air,
        }));
        self.flush();
    }

    /// Write what waits, unless somebody reads just now.
    pub fn flush(&mut self) {
        if self.waiting.is_empty() {
            return;
        }
        let mut kept = match self.recorder.0.try_lock() {
            Ok(kept) => kept,
            Err(TryLockError::Poisoned(kept)) => kept.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        self.waiting.drain(..).for_each(|entry| kept.push(entry));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn picture(writer: &mut Writer, ms: u64) {
        let engine = Moment {
            told: Some((ms + 20, 0.86)),
            sent: None,
            expected: None,
            activity: Activity::Holding,
            on_air: OnAir::Program,
        };
        writer.picture(ms, &Sight::no_face(None), Person::default(), engine);
    }

    /// Everything a reader gets who goes on until there is no more: the numbers, and the last answer.
    fn read(recorder: &Recorder, mut since: u64) -> (Vec<u64>, u64) {
        let mut numbers = Vec::new();
        loop {
            let piece = recorder.since(since);
            assert!(piece.rows.len() <= PIECE);
            numbers.extend(piece.rows.iter().map(|r| r.n));
            numbers.extend(piece.events.iter().map(|e| e.n));
            since = piece.next;
            if !piece.more {
                numbers.sort_unstable();
                return (numbers, since);
            }
        }
    }

    #[test]
    fn it_fits_beside_the_recogniser() {
        // The unit's limit is 200 MB, and with the recogniser 180 MB of them are used.
        let bytes = ROWS * size_of::<Row>() + EVENTS * size_of::<Noted>();
        assert!(bytes < 6_000_000, "{bytes}");
    }

    #[test]
    fn a_reader_gets_everything_once() {
        let recorder = Recorder::default();
        let mut writer = Writer::new(recorder.clone());
        writer.switched(5, true);
        for i in 0..7000 {
            picture(&mut writer, 10 + 33 * i);
            if i % 1000 == 999 {
                writer.event(33 * i, Event::Hfr { another: true });
            }
        }
        let (numbers, next) = read(&recorder, 0);
        assert_eq!(numbers, (0..7008).collect::<Vec<_>>());
        assert_eq!(read(&recorder, next), (vec![], 7008));
        picture(&mut writer, 300_000);
        assert_eq!(read(&recorder, next), (vec![7008], 7009));
        // The service was started again since: from the beginning.
        assert_eq!(read(&recorder, 9_000_000).0.len(), 7009);
    }

    #[test]
    fn it_keeps_the_last_half_hour_and_tells_what_is_gone() {
        let recorder = Recorder::default();
        let mut writer = Writer::new(recorder.clone());
        let room = recorder.lock().rows.capacity();
        for i in 0..ROWS as u64 + 10 {
            picture(&mut writer, 33 * i);
        }
        assert_eq!(recorder.lock().rows.len(), ROWS);
        assert_eq!(recorder.lock().rows.capacity(), room);
        assert!(!recorder.since(9).whole);
        assert!(recorder.since(10).whole);
        assert_eq!(read(&recorder, 0).0[0], 10);
        for i in 0..EVENTS as u64 + 5 {
            writer.event(i, Event::Hfr { another: false });
        }
        assert_eq!(recorder.lock().events.len(), EVENTS);
    }

    #[test]
    fn a_reader_never_holds_up_the_engine() {
        let recorder = Recorder::default();
        let mut writer = Writer::new(recorder.clone());
        picture(&mut writer, 0);
        // On this very thread: a writer that waits would never come back.
        let reading = recorder.lock();
        picture(&mut writer, 33);
        writer.switched(50, false);
        assert_eq!(reading.next, 1);
        drop(reading);
        writer.flush();
        assert_eq!(read(&recorder, 0).0, [0, 1, 2]);
    }

    #[test]
    fn a_row_tells_what_is_known() {
        let recorder = Recorder::default();
        let mut writer = Writer::new(recorder.clone());
        picture(&mut writer, 1000);
        let json = recorder.since(0).json("cam5-1", Lens::Canon24To105, (7, 8));
        let json: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(json["readBack"], "command");
        assert_eq!(json["columns"].as_array().unwrap().len(), 18);
        let row = json["rows"][0].as_array().unwrap();
        assert_eq!(row.len(), 18);
        assert_eq!(
            (&row[0], &row[1], &row[2]),
            (&1000.into(), &0.86.into(), &1020.into())
        );
        assert!(row[3..10].iter().all(Value::is_null), "{row:?}");
        assert_eq!(
            (&row[10], &row[15], &row[16]),
            (&"nobody".into(), &"holding".into(), &"program".into())
        );
    }
}
