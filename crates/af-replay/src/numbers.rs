//! What the detectors saw in the pictures of a clip, as numbers: where the faces and bodies are,
//! and how much each face is like the held one. No picture and no print of a face, so nobody can be
//! known by it, and it may be in the repository. Played through the real [`Who`], which decides.

use crate::clip::{Clip, Seen};
use crate::judge::{Plays, State, judge};
use crate::pictures::{Luma, Reader};
use crate::{PICTURES_PER_SECOND, time};
use af_api::config::{HEIGHT, WIDTH};
use af_core::body::{BINS, Look};
use af_core::memory::{Portrait, Print};
use af_core::target::{Face, May};
use af_face::known::{Cut, Recogniser};
use af_face::person::People;
use af_face::{Detector, SHRINK, View};
use af_service::eye::{Picture, find_people, grey};
use af_service::who::Who;
use std::convert::Infallible;
use std::fmt::Write;
use std::path::PathBuf;

/// Faces are looked for in every second picture, as the eye does.
const EVERY: usize = 2;
/// How soon an answer about a face is there, in milliseconds: with the next detection or one or two
/// later. And with which detection a play begins.
const ANSWERS_MS: [u64; 3] = [200, 400, 700];
const BEGINS: usize = 4;
/// Two places of the same face share this much.
const SAME: f64 = 0.3;

#[derive(Debug, Clone, PartialEq)]
struct Seeing {
    face: Face,
    sharp: bool,
    good: bool,
    turned: bool,
    /// How much it is like each of those who are held in the clip. Empty: it could not be told.
    like: Vec<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Moment {
    at: f64,
    faces: Vec<Seeing>,
    people: Vec<(Face, Look)>,
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("numbers/{name}.txt"))
}

/// Take the numbers out of the pictures and write them down.
pub fn take(clip: &Clip, mut reader: Reader) -> Result<(), String> {
    let (detector, bodies) = (Detector::new()?, People::new()?);
    let recogniser = Recogniser::new()?;
    let mut moments: Vec<Moment> = Vec::new();
    // Only in memory, and only until the likeness is told.
    let mut prints: Vec<Vec<Option<Portrait>>> = Vec::new();
    for i in 0.. {
        let Some(mut picture) = reader.read()? else {
            break;
        };
        if i % EVERY != 0 {
            continue;
        }
        let mut moment = Moment {
            at: i as f64 / PICTURES_PER_SECOND,
            people: find_people(&bodies, &grey(&View::whole(SHRINK), &mut picture)?)?,
            faces: Vec::new(),
        };
        let mut portraits = Vec::new();
        for (face, portrait) in faces(&detector, &recogniser, &mut picture)? {
            moment.faces.push(Seeing {
                face,
                sharp: portrait.is_some_and(|p| p.sharp),
                good: portrait.is_some_and(|p| p.good),
                turned: portrait.is_some_and(|p| p.turned),
                like: Vec::new(),
            });
            portraits.push(portrait);
        }
        moments.push(moment);
        prints.push(portraits);
    }
    let held = clip.all_held();
    let mut means = Vec::new();
    for who in &held {
        means.push(mean(clip, *who, &moments, &prints)?);
    }
    for (moment, portraits) in moments.iter_mut().zip(&prints) {
        for (seeing, portrait) in moment.faces.iter_mut().zip(portraits) {
            if let Some(portrait) = portrait {
                let like = |mean: &Vec<f64>| {
                    let both = mean.iter().zip(&portrait.print);
                    both.map(|(m, p)| m * f64::from(*p)).sum()
                };
                seeing.like = means.iter().map(like).collect();
            }
        }
    }
    let path = path(&clip.name);
    std::fs::write(&path, write(&moments)).map_err(|e| format!("{path:?}: {e}"))
}

type Looked = (Face, Option<Portrait>);

/// Every face of a picture, and a closer look at it.
fn faces(
    detector: &Detector,
    recogniser: &Recogniser,
    picture: &mut Luma,
) -> Result<Vec<Looked>, String> {
    let mut faces: Vec<Looked> = Vec::new();
    let whole = View::whole(3);
    for rough in detector.find(&whole, &grey(&whole, picture)?)? {
        let near = View::around(&rough.face);
        let found = detector.find(&near, &grey(&near, picture)?)?;
        let shared = |f: &af_face::Found| f.face.shared(&rough.face);
        let best = found
            .into_iter()
            .max_by(|a, b| shared(a).total_cmp(&shared(b)));
        let Some(fine) = best.filter(|f| shared(f) > SAME) else {
            faces.push((rough.face, None));
            continue;
        };
        if faces.iter().any(|(f, _)| f.shared(&fine.face) > SAME) {
            continue;
        }
        let portrait = match Cut::new(fine, WIDTH, HEIGHT) {
            Some(mut cut) => {
                picture.copy(cut.region, &mut cut.luma)?;
                Some(recogniser.look(&cut)?)
            }
            None => None,
        };
        faces.push((fine.face, portrait));
    }
    Ok(faces)
}

/// What this person looks like in the clip, from the clear looks where the list says they are.
fn mean(
    clip: &Clip,
    who: char,
    moments: &[Moment],
    prints: &[Vec<Option<Portrait>>],
) -> Result<Vec<f64>, String> {
    let mut sum = vec![0.0; 128];
    let marks = clip
        .marks
        .iter()
        .filter(|m| m.who == who && m.seen == Seen::Whole);
    for mark in marks {
        let near = moments.iter().zip(prints);
        for (moment, portraits) in near.filter(|(m, _)| (m.at - mark.at).abs() < 0.14) {
            for (seeing, portrait) in moment.faces.iter().zip(portraits) {
                let beside = (seeing.face.x - mark.x)
                    .abs()
                    .max((seeing.face.y - mark.y).abs());
                if let Some(portrait) = portrait.filter(|p| p.good && beside < 0.6 * clip.head) {
                    for (s, p) in sum.iter_mut().zip(&portrait.print) {
                        *s += f64::from(*p);
                    }
                }
            }
        }
    }
    let length = sum.iter().map(|s| s * s).sum::<f64>().sqrt();
    if length == 0.0 {
        return Err(format!("{}: no clear look at {who}", clip.name));
    }
    Ok(sum.iter().map(|s| s / length).collect())
}

fn write(moments: &[Moment]) -> String {
    let mut text = String::new();
    let place = |f: &Face| format!("{:.0} {:.0} {:.0} {:.0}", f.x, f.y, f.width, f.height);
    // Writing into a string cannot fail.
    for moment in moments {
        let _ = writeln!(text, "T {:.3}", moment.at);
        for s in &moment.faces {
            let flag = |on: bool, letter: &'static str| if on { letter } else { "" };
            let flags = [
                flag(s.sharp, "s"),
                flag(s.good, "g"),
                flag(s.turned, "t"),
                ".",
            ];
            let _ = write!(text, "F {} {}", place(&s.face), flags.concat());
            for like in &s.like {
                let _ = write!(text, " {like:.2}");
            }
            text.push('\n');
        }
        for (body, look) in &moment.people {
            let _ = write!(text, "B {}", place(body));
            for part in look {
                let _ = write!(text, " {:.0}", 100.0 * part);
            }
            text.push('\n');
        }
    }
    text
}

fn read(text: &str) -> Result<Vec<Moment>, String> {
    let mut moments: Vec<Moment> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let wrong = || format!("line {}: {line:?}", i + 1);
        let mut words = line.split(' ');
        let kind = words.next();
        let words: Vec<&str> = words.collect();
        let number = |i: usize| -> Result<f64, String> {
            words.get(i).and_then(|w| w.parse().ok()).ok_or_else(wrong)
        };
        let place = || {
            Ok::<_, String>(Face {
                x: number(0)?,
                y: number(1)?,
                width: number(2)?,
                height: number(3)?,
            })
        };
        if kind == Some("T") {
            moments.push(Moment {
                at: number(0)?,
                ..Moment::default()
            });
            continue;
        }
        let moment = moments.last_mut().ok_or_else(wrong)?;
        match kind {
            Some("F") => {
                let flags = words.get(4).ok_or_else(wrong)?;
                moment.faces.push(Seeing {
                    face: place()?,
                    sharp: flags.contains('s'),
                    good: flags.contains('g'),
                    turned: flags.contains('t'),
                    like: (5..words.len()).map(number).collect::<Result<_, _>>()?,
                });
            }
            Some("B") => {
                let mut look = [0.0; BINS];
                for (i, part) in look.iter_mut().enumerate() {
                    *part = number(4 + i)? / 100.0;
                }
                moment.people.push((place()?, look));
            }
            _ => return Err(wrong()),
        }
    }
    Ok(moments)
}

/// A made-up print that is as much like the made-up prints of the held ones as the real one was.
/// The rest is different in every look.
fn made_up(seeing: &Seeing, look: usize) -> Option<Portrait> {
    if seeing.like.is_empty() {
        return None;
    }
    let mut print: Print = [0.0; 128];
    let mut left = 1.0;
    for (value, like) in print.iter_mut().zip(&seeing.like) {
        let like = like.clamp(-left, left);
        *value = like as f32;
        left = (left * left - like * like).max(0.0).sqrt();
    }
    let others = print.len() - seeing.like.len();
    print[seeing.like.len() + look % others] = left as f32;
    Some(Portrait {
        print,
        sharp: seeing.sharp,
        good: seeing.good,
        turned: seeing.turned,
    })
}

/// Play the numbers of a clip in every way.
pub fn play(clip: &Clip) -> Result<Plays, String> {
    play_with(clip, |at| clip.may_choose(at))
}

/// The same with this permission to take another person without the button.
pub fn play_with(clip: &Clip, may: impl Fn(f64) -> May) -> Result<Plays, String> {
    let path = path(&clip.name);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
    let moments = read(&text).map_err(|e| format!("{path:?}: {e}"))?;
    let ways = (0..BEGINS).flat_map(|begins| ANSWERS_MS.map(|answer| (answer, begins)));
    let outcome = |way| judge(clip, &play_once(clip, &moments, way, &may));
    Ok(Plays(ways.map(outcome).collect()))
}

fn play_once(
    clip: &Clip,
    moments: &[Moment],
    (answer_ms, begins): (u64, usize),
    may: &impl Fn(f64) -> May,
) -> Vec<State> {
    let mut who = Who::new(WIDTH, HEIGHT);
    let mut presses = clip.presses.iter().peekable();
    let mut answer: Option<(u64, u32, Option<Portrait>)> = None;
    let (mut states, mut looks) = (Vec::new(), 0);
    who.switched_on(time(0));
    for (i, moment) in moments.iter().enumerate().skip(begins) {
        let now = time(i * EVERY);
        if let Some((_, track, portrait)) = answer.take_if(|a| a.0 <= now) {
            who.told(now, track, portrait);
        }
        who.may_choose(may(moment.at));
        let pressed = presses.next_if(|p| p.0 <= moment.at).is_some();
        if pressed {
            who.look_everywhere();
        }
        let faces: Vec<Face> = moment.faces.iter().map(|s| s.face).collect();
        let people = || Ok::<_, Infallible>(moment.people.clone());
        let Ok(untied) = who.found(now, &faces, clip.wish, people);
        if let Some(face) = untied {
            who.tie(now, &face, &moment.people);
        }
        if pressed {
            who.next(now);
        }
        if answer.is_none()
            && let Some((track, wanted)) = who.wants(now)
        {
            let shared = |s: &&Seeing| s.face.shared(&wanted);
            let seeing = moment
                .faces
                .iter()
                .max_by(|a, b| shared(a).total_cmp(&shared(b)));
            looks += 1;
            let portrait = seeing
                .filter(|s| shared(s) > SAME)
                .and_then(|s| made_up(s, looks));
            let clear = portrait.is_some_and(|p| p.good || p.turned);
            if portrait.is_none() {
                who.told(now, track, None);
            } else if who.knows_them() || clear {
                answer = Some((now + answer_ms, track, portrait));
                who.asked(track);
            }
        }
        let head = who.face(now);
        let head = head.or_else(|| who.head(now).filter(|_| who.is_turned()));
        states.push(State {
            at: moment.at,
            head: head.map(|h| (h.x, h.y)),
        });
    }
    states
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let face = Face {
            x: 900.0,
            y: 200.0,
            width: 100.0,
            height: 130.0,
        };
        let seeing = |like: Vec<f64>| Seeing {
            face,
            sharp: true,
            good: false,
            turned: true,
            like,
        };
        let moments = vec![
            Moment {
                at: 0.0,
                faces: vec![seeing(vec![0.75, -0.1]), seeing(vec![])],
                people: vec![(face, [0.25, 0.75, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])],
            },
            Moment {
                at: 0.267,
                ..Moment::default()
            },
        ];
        assert_eq!(read(&write(&moments)).unwrap(), moments);
        assert!(read("F 1 2 3 4 .").is_err() && read("T 0\nX 1").is_err());
    }

    #[test]
    fn a_made_up_print_has_the_likeness_and_nothing_else() {
        let seeing = Seeing {
            face: Face {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            sharp: true,
            good: true,
            turned: false,
            like: vec![0.6, 0.3],
        };
        let print = made_up(&seeing, 5).unwrap().print;
        let length = print.iter().map(|v| v * v).sum::<f32>();
        assert!((length - 1.0).abs() < 1e-5);
        assert_eq!((print[0], print[1]), (0.6, 0.3));
        assert_eq!(print.iter().filter(|v| **v != 0.0).count(), 3);
    }
}
