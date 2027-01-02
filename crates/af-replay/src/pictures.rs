//! The pictures of a clip, played through the real eye. They are not in the repository: they show
//! people.

use crate::clip::Clip;
use crate::judge::State;
use crate::{PICTURES_PER_SECOND, time};
use af_api::config::{Config, HEIGHT, MIN_SIDE, WIDTH};
use af_core::sharpness::Region;
use af_service::eye::{Eye, Picture};
use af_service::faces::Faces;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

/// The brightness of a whole picture.
pub struct Luma(pub Vec<u8>);

impl Picture for Luma {
    fn copy(&mut self, r: Region, luma: &mut Vec<u8>) -> Result<(), String> {
        luma.clear();
        for y in r.y..r.y + r.height {
            let row = y * WIDTH + r.x;
            luma.extend_from_slice(&self.0[row..row + r.width]);
        }
        Ok(())
    }
}

/// Where the clips are: `AF_CLIPS`, or `autofocus-clips` at home.
pub fn directory() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::env::var_os("AF_CLIPS").map_or_else(|| home().join("autofocus-clips"), PathBuf::from)
}

/// The pictures one after another, read by ffmpeg.
pub struct Reader {
    ffmpeg: Child,
    pictures: ChildStdout,
}

/// A piece of the recording that a clip was cut from, to compare the two.
pub struct Recording {
    pub file: PathBuf,
    pub from: f64,
    pub seconds: f64,
}

impl Reader {
    pub fn clip(name: &str) -> Result<Self, String> {
        let file = directory().join(format!("{name}.mkv"));
        if !file.is_file() {
            return Err(format!("{file:?} is not there"));
        }
        Self::open(&file, &[], "extractplanes=y")
    }

    pub fn recording(from: &Recording) -> Result<Self, String> {
        let (start, seconds) = (from.from.to_string(), from.seconds.to_string());
        let part = ["-ss", &start, "-t", &seconds];
        let every = 30.0 / PICTURES_PER_SECOND;
        let filter = format!("select='not(mod(n,{every}))',extractplanes=y");
        Self::open(&from.file, &part, &filter)
    }

    fn open(file: &Path, part: &[&str], filter: &str) -> Result<Self, String> {
        let mut ffmpeg = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-hwaccel", "auto"])
            .args(["-threads", "1"])
            .args(part)
            .arg("-i")
            .arg(file)
            .args(["-an", "-vf", filter, "-fps_mode", "passthrough"])
            .args(["-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ffmpeg: {e}"))?;
        let pictures = ffmpeg.stdout.take().ok_or("ffmpeg has no output")?;
        Ok(Self { ffmpeg, pictures })
    }

    /// The next picture. `None` at the end.
    pub fn read(&mut self) -> Result<Option<Luma>, String> {
        let mut luma = vec![0; WIDTH * HEIGHT];
        match self.pictures.read_exact(&mut luma) {
            Ok(()) => Ok(Some(Luma(luma))),
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                let end = self.ffmpeg.wait().map_err(|e| e.to_string())?;
                end.success().then_some(None).ok_or("ffmpeg failed".into())
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// How soon an answer about a face is there, in milliseconds, and with which picture it begins. Between
/// two pictures are 133 ms, so answers nearer to each other than that are the same play.
pub const PLAYS: [(u64, usize); 5] = [(400, 0), (530, 0), (670, 0), (400, 1), (530, 1)];

/// One play.
pub struct Played {
    pub states: Vec<State>,
    /// The part of a core that an N100 would have used, in percent, and the looks at faces.
    pub share: f64,
    pub looks: usize,
}

/// Play the pictures as if autofocus was switched on with the picture `begins`.
pub fn play(
    clip: &Clip,
    mut reader: Reader,
    (answer_ms, begins): (u64, usize),
) -> Result<Played, String> {
    let mut config = Config {
        follow_face: true,
        ..Config::default()
    };
    let start = |middle: f64, limit: usize| {
        let start = middle - MIN_SIDE as f64 / 2.0;
        start.clamp(0.0, (limit - MIN_SIDE) as f64) as usize
    };
    let (x, y) = clip.wish;
    (config.area.x, config.area.y) = (start(x, WIDTH), start(y, HEIGHT));
    (config.area.width, config.area.height) = (MIN_SIDE, MIN_SIDE);

    let faces = Faces::default();
    let mut eye = Eye::new(faces.clone())?.replayed(answer_ms);
    eye.switched_on();
    let mut presses = clip.presses.iter().peekable();
    let (mut states, mut looks) = (Vec::new(), 0);
    for i in 0.. {
        let Some(mut picture) = reader.read()? else {
            break;
        };
        if i < begins {
            continue;
        }
        let at = i as f64 / PICTURES_PER_SECOND;
        faces.allow_choice(clip.may_choose(at));
        while presses.next_if(|p| p.0 <= at).is_some() {
            faces.press();
        }
        let now = time(i);
        eye.look(now, &mut picture, &config)?;
        looks += eye.looked().len();
        let shown = faces.shown_at(now);
        let head = shown.locked.map(|i| {
            let square = shown.faces[i];
            let (width, height) = (square.width as f64, square.height as f64);
            let (x, y) = (
                square.x as f64 + width / 2.0,
                square.y as f64 + height / 2.0,
            );
            // Head and shoulders are 2.4 heads wide, and their middle is 0.4 heads lower.
            let lower = if shown.back { width / 6.0 } else { 0.0 };
            (x, y - lower)
        });
        states.push(State { at, head });
    }
    if states.is_empty() {
        return Err(format!("{}: no pictures", clip.name));
    }
    let seconds = states.len() as f64 / PICTURES_PER_SECOND;
    Ok(Played {
        states,
        share: eye.replay_used() as f64 / 10.0 / seconds,
        looks,
    })
}
