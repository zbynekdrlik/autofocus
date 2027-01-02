//! Keeps the measured region on one face.

use crate::memory::{Memory, Portrait};
use crate::sharpness::Region;

/// A face in picture pixels. `x`, `y` is its middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Face {
    /// The shared part of two faces, `0..1` of both together.
    pub fn shared(&self, other: &Face) -> f64 {
        let overlap = |a: f64, aw: f64, b: f64, bw: f64| {
            ((a + aw / 2.0).min(b + bw / 2.0) - (a - aw / 2.0).max(b - bw / 2.0)).max(0.0)
        };
        let both = overlap(self.x, self.width, other.x, other.width)
            * overlap(self.y, self.height, other.y, other.height);
        both / (self.width * self.height + other.width * other.height - both)
    }

    fn distance(&self, x: f64, y: f64) -> f64 {
        (self.x - x).hypot(self.y - y)
    }
}

/// From one look to the next a face goes at most this far, in its widths, and changes its size by
/// at most this many times.
const NEAR: f64 = 1.5;
const OTHER: f64 = 1.35;
/// Farther than this is a jump.
const JUMP: f64 = 0.5;
/// So many widths somebody comes while the camera is turned and the held one is not seen.
const CAME: f64 = 2.5;
/// Not found for longer than this, somebody else may have come to the place: with somebody beside
/// after one missed look already.
const MISSED_MS: u64 = 600;
const MISSED_BESIDE_MS: u64 = 300;
/// Two people who may have changed places: when it is this little farther, in widths, for the other
/// one, nobody knows by the place who it is.
const EITHER: f64 = 0.5;
/// So long a face that is missed can still be the next one that is found near.
const TRACK_MS: u64 = 4000;
/// Whoever is seen for so long and still not known by the face is told to the operator.
const UNKNOWN_MS: u64 = 10_000;
/// Lost for longer than this, the old size says nothing about the new one.
const LONG_MS: u64 = 1500;
/// One look with this likeness, and it is the held person. On the recording of 27.12.2026 nobody
/// else reached 0.498 in 140,981 comparisons, and the right one was below 0.50 in 12 %.
const KNOWN: f64 = 0.50;
/// Somebody else, when so many sharp looks stay below this on average (the right one: 0.4 %).
const STRANGE: f64 = 0.30;
const STRANGE_LOOKS: usize = 3;
/// For somebody who is not held one sharp look below this is enough: there may be many of them, and
/// they are asked again later.
const STRANGER: f64 = 0.15;
/// A look this alike is kept, so that the memory goes along with the light and the beard.
const KEPT: f64 = 0.60;
/// Below so many looks the memory may still be wrong, and it is filled quickly.
const FEW: usize = 3;
const ENOUGH: usize = 5;
/// How long until the same face is looked at again: a new one, then less and less often. One look
/// costs a third of a second of an N100's core.
const ASK_MS: u64 = 300;
const ASK_LATER_MS: u64 = 1000;
const ASK_SELDOM_MS: u64 = 3000;
/// The held one with somebody within so many widths, and alone. With somebody beside less often is
/// not enough: at 3 s, also when only their body is seen, two who cross were mixed up twice as often.
const BESIDE: f64 = 2.0;
const CHECK_BESIDE_MS: u64 = 2000;
const CHECK_MS: u64 = 3000;
/// With somebody beside for so long, the held one is let go when no look has known them: after a gap
/// or a jump, and without one.
const PROVE_MS: u64 = 2000;
const STALE_MS: u64 = 5000;
/// Whoever was somebody else is asked again after this: one pose in a hundred is misleading.
const AGAIN_MS: u64 = 10_000;
/// A lost person who is too blurred to be known is looked for once with the lens: so near to their last
/// place, in widths, with a size that has changed by at most this much, and so long after the loss.
/// Before that so many looks have shown a blurred face that is not unlike them.
const GUESS_NEAR: f64 = 0.75;
const GUESS_SIZE: f64 = 1.6;
const GUESS_AFTER_MS: u64 = 20_000;
const GUESS_LOOKS: u32 = 2;
/// The lens goes there within 0.3 s, and two or three looks fit in.
const GUESS_MS: u64 = 2500;
/// Where it is allowed to go on to another person without the operator: so long the held one is not
/// seen, longer when nobody knows their face, and so long the other one has been in the picture.
const GONE_MS: u64 = 1500;
const GONE_LONG_MS: u64 = 3000;
const GONE_ON_AIR_MS: u64 = 5000;
/// They leave the picture when they are seen so near to its side, in widths, or when any face goes so
/// far from one look to the next: that is the camera. It counts so shortly before and after they were
/// seen last.
const AT_SIDE: f64 = 1.0;
const PANNED: f64 = 0.6;
const LEAVES_MS: u64 = 1000;
const STAYS_MS: u64 = 1000;
const UNLIKE: u32 = 2;
/// Before anybody's face is known, a lost one is taken again only where they were, in widths, and
/// with nearly the same size.
const SAME_PLACE: f64 = 0.5;
const SAME_SIZE: f64 = 1.15;
/// Weight of a new face size. The position is taken at once, the size slowly: a box that grows
/// and shrinks would change the measured sharpness.
const SIZE_WEIGHT: f64 = 0.35;

/// The measured middle part of a face. Its outline would bring in the background.
const INNER: f64 = 0.7;

/// What the looks at a face have told.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Said {
    /// From behind, in profile, blurred, dark, or not looked at yet.
    Unknown,
    /// The held person, with this likeness.
    Them(f64),
    /// Somebody else, since then.
    Other(u64),
}

/// One face from detection to detection.
#[derive(Debug, Clone)]
struct Track {
    id: u32,
    face: Face,
    /// When it was found first, and last.
    born: u64,
    seen: u64,
    said: Said,
    /// The likeness of the last sharp looks that were too low.
    low: Vec<f64>,
    /// When it was known last to be the held person: by a look, or because the operator took them.
    proven: u64,
    /// Since then somebody else may have taken the place: it has jumped, was missed, or was taken
    /// because of the body.
    open: Option<u64>,
    /// Since when somebody was beside while it was open: it has to be proven soon.
    crossed: Option<u64>,
    /// When it was looked at last, and how often since it was unknown.
    asked: Option<u64>,
    times: u32,
    /// So many looks in a row were blurred and not unlike the lost person.
    blurred: u32,
    /// How much the last looks were not like them. A good one that is strange is enough, of a turned
    /// face and of somebody who is a little like them it takes two (31.12.2026: two singers, 0.45).
    /// That is not enough to call it somebody else, but to go on to them when the held one is gone: if
    /// it was them after all, they are held again.
    unlike: u32,
    /// Before the first look: they may be the held one, and are not seen since. Seen again beside that
    /// one, they are somebody else. When they stay away, nobody can tell any more.
    missing: bool,
    /// Before the first look: the held one was found somewhat aside. With somebody beside, that may be a
    /// third one.
    jumped: bool,
}

/// A look that was asked for. Its answer is about the moment of its picture.
#[derive(Debug, Clone, Copy)]
struct Asked {
    id: u32,
    /// It shows the one who was chosen, and nobody else can be there yet.
    chosen: bool,
}

/// A face that may be the lost person, too blurred to be known.
#[derive(Debug, Clone, Copy)]
struct Guess {
    id: u32,
    since: u64,
    face: Face,
}

impl Track {
    fn new(id: u32, now: u64, face: Face) -> Self {
        Self {
            id,
            face,
            born: now,
            seen: now,
            said: Said::Unknown,
            low: Vec::new(),
            proven: now,
            open: None,
            crossed: None,
            asked: None,
            times: 0,
            blurred: 0,
            unlike: 0,
            missing: false,
            jumped: false,
        }
    }

    /// Nobody knows any more who it is. With the new number an answer to an older look, which may
    /// have shown somebody else, finds nobody.
    fn doubt(&mut self, id: u32) {
        self.said = Said::Unknown;
        self.low.clear();
        self.ask_anew(id);
    }

    /// Somebody else may be there since now.
    fn is_open(&mut self, id: u32, now: u64) {
        self.open.get_or_insert(now);
        self.ask_anew(id);
    }

    fn ask_anew(&mut self, id: u32) {
        (self.id, self.asked, self.times, self.blurred) = (id, None, 0, 0);
        self.unlike = 0;
    }

    /// The camera turns sideways: a face much higher or lower than this one is no reason to doubt.
    fn is_level(&self, face: &Face) -> bool {
        (self.face.y - face.y).abs() < face.width
    }

    fn waits(&self) -> u64 {
        match self.times {
            0..3 => ASK_MS,
            3..6 => ASK_LATER_MS,
            _ => ASK_SELDOM_MS,
        }
    }
}

/// Whether somebody else may be taken without the operator when the held person is gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum May {
    #[default]
    No,
    /// When the camera has left them.
    Left,
    /// After a new scene, which brings another person, when they are out of sight for long and one single
    /// other face is there.
    Gone,
}

/// Follows one person. Between two detections a face is the same one when nobody else can be it.
/// Everything else is told by what the face looks like ([`Target::wants`], [`Target::told`]): it is
/// them, it is somebody else, or it is unknown, and an unknown one is not taken.
#[derive(Debug, Clone)]
pub struct Target {
    width: usize,
    height: usize,
    keep_ms: u64,
    /// The held person where they were last, with a smooth size.
    last: Option<(u64, Face)>,
    /// The focal length of the last picture. A zoom changes the size of a face and its place.
    focal_length: Option<f64>,
    tracks: Vec<Track>,
    next_id: u32,
    /// The track of the held person.
    held: Option<u32>,
    memory: Memory,
    /// The memory holds only a turned look.
    provisional: bool,
    /// The faces of the last detection from left to right, and which of them is followed.
    seen: Vec<Face>,
    followed: Option<usize>,
    seen_at: u64,
    /// Where the head of the followed person was last, while they were turned away.
    head: Option<(u64, Face)>,
    /// Somebody is near the held person, although their face may not be seen.
    beside: bool,
    /// Since when somebody is beside, and when that was seen last. A short gap does not count.
    company: Option<(u64, u64)>,
    guess: Option<Guess>,
    /// They were known since the last guess.
    may_guess: bool,
    /// When the held person was really seen last, the face or the body.
    sight: u64,
    /// When they were on the way out of the picture, or the camera was turned.
    leaves: Vec<u64>,
    /// The next person may be taken without the operator, and was.
    may_choose: May,
    has_chosen: bool,
    asked: Option<Asked>,
    /// Before anybody knew their face the held one may have been mistaken for somebody else. Nobody
    /// is learnt then until the operator chooses again; only the place is held.
    mistaken: bool,
    /// So long they were seen since the choice and nobody knows their face.
    unknown_ms: u64,
}

/// The bigger size divided by the smaller one.
fn size_ratio(a: &Face, b: &Face) -> f64 {
    let ratio = (a.width * a.height / (b.width * b.height)).sqrt();
    ratio.max(1.0 / ratio)
}

/// `new` with its size on the way from the `old` one. With the sizes as they are found the lens
/// moved 42 times a minute on the walks of 20.12.2026 and swung back 18 times, instead of 22 and 3.
fn smooth(old: Face, new: Face) -> Face {
    let size = |old: f64, new: f64| old + SIZE_WEIGHT * (new - old);
    Face {
        width: size(old.width, new.width),
        height: size(old.height, new.height),
        ..new
    }
}

impl Target {
    /// For pictures of `width` x `height`. A face is kept for `keep_ms` after it was last seen.
    pub fn new(width: usize, height: usize, keep_ms: u64) -> Self {
        Self {
            width,
            height,
            keep_ms,
            last: None,
            focal_length: None,
            tracks: Vec::new(),
            next_id: 0,
            held: None,
            memory: Memory::default(),
            provisional: false,
            seen: Vec::new(),
            followed: None,
            seen_at: 0,
            head: None,
            beside: false,
            company: None,
            guess: None,
            may_guess: false,
            may_choose: May::No,
            sight: 0,
            leaves: Vec::new(),
            has_chosen: false,
            asked: None,
            mistaken: false,
            unknown_ms: 0,
        }
    }

    /// Tell before the faces whether somebody's body is near the held person.
    pub fn somebody_beside(&mut self, beside: bool) {
        self.beside = beside;
    }

    /// Whether somebody else is near enough to be mistaken for the held person. Before their face
    /// is known only other faces count: whoever stands with the back to the camera is not learnt.
    fn is_beside(&self) -> bool {
        self.beside && !self.memory.is_empty()
            || self.last.is_some_and(|(_, last)| {
                let near = |t: &Track| t.face.distance(last.x, last.y) < BESIDE * last.width;
                self.tracks
                    .iter()
                    .any(|t| self.held != Some(t.id) && near(t))
            })
    }

    /// Tell the zoom, before the faces that were found with it.
    pub fn zoomed(&mut self, focal_length: Option<f64>) {
        let Some(new) = focal_length.filter(|mm| *mm > 0.0) else {
            return;
        };
        let by = new / self.focal_length.replace(new).unwrap_or(new);
        let (x, y) = (self.width as f64 / 2.0, self.height as f64 / 2.0);
        let zoom = |f: &mut Face| {
            (f.x, f.y) = (x + by * (f.x - x), y + by * (f.y - y));
            (f.width, f.height) = (by * f.width, by * f.height);
        };
        self.last.iter_mut().for_each(|(_, face)| zoom(face));
        self.head.iter_mut().for_each(|(_, face)| zoom(face));
        self.tracks.iter_mut().for_each(|t| zoom(&mut t.face));
        self.guess.iter_mut().for_each(|g| zoom(&mut g.face));
    }

    /// Whether somebody else may be taken without the operator, when the held one is gone.
    pub fn may_choose(&mut self, may: May) {
        self.may_choose = may;
    }

    /// Whether somebody else was taken that way since the last call.
    pub fn has_chosen(&mut self) -> bool {
        std::mem::take(&mut self.has_chosen)
    }

    /// Whether the held one was on the way out of the picture when they were seen last. Otherwise they
    /// are covered, or the face is not found, and still there.
    fn has_left(&self) -> bool {
        let near = |at: &u64| at.abs_diff(self.sight) <= LEAVES_MS;
        self.leaves.iter().any(near)
    }

    /// They are on the way out now, or the camera goes away from them. Which of these times counts is
    /// known only when they are lost: the square may be on somebody else for a while by then.
    fn leave(&mut self, now: u64) {
        self.leaves
            .retain(|at| now.saturating_sub(*at) <= GONE_LONG_MS * 2);
        self.leaves.push(now);
    }

    /// The held one is gone and somebody else is there, who is not them: the one nearest to the wish.
    /// Nobody whom the camera only passes, and nobody while a face is there that may be the held one:
    /// turned away, somebody in plain view is not known either.
    fn another_one(&self, now: u64, wish: (f64, f64)) -> Option<Face> {
        if self.may_choose == May::No || self.last.is_none() {
            return None;
        }
        // Of somebody whose face nobody knows no look can tell that it is not them.
        let unknown = self.memory.is_empty() || self.mistaken;
        let (may, after) = match self.may_choose {
            May::No => (false, 0),
            May::Left if unknown => (self.has_left(), GONE_LONG_MS),
            May::Left => (self.has_left(), GONE_MS),
            // Everybody may see it. A turn of the camera says too little there.
            May::Gone => (!unknown, GONE_ON_AIR_MS),
        };
        if !may || now.saturating_sub(self.sight) < after {
            return None;
        }
        // Everybody who was seen meanwhile may be them, and may only not be found for a moment.
        let lately = |t: &&Track| now.saturating_sub(t.seen) < after;
        let mut lately = self.tracks.iter().filter(lately);
        // One face alone: less is enough.
        let alone = lately.clone().count() == 1;
        let other = |t: &Track| matches!(t.said, Said::Other(_));
        let clear = if alone {
            unknown || lately.all(|t| t.unlike >= UNLIKE || other(t))
        } else {
            // Of somebody unknown nobody could tell which of two it is.
            !unknown && self.may_choose == May::Left && lately.all(other)
        };
        if !clear {
            return None;
        }
        let away = |t: &Track| t.face.distance(wish.0, wish.1);
        let stays = |t: &&Track| now.saturating_sub(t.born) >= STAYS_MS;
        let here = self.tracks.iter().filter(|t| self.is_here(t)).filter(stays);
        let nearest = here.min_by(|a, b| away(a).total_cmp(&away(b)));
        nearest.map(|t| t.face)
    }

    /// The operator starts anew: whoever is nearest to the wish.
    pub fn forget(&mut self) {
        (self.last, self.head, self.held, self.followed) = (None, None, None, None);
        self.leaves.clear();
        self.forget_face();
    }

    /// Nobody's face is known any more. Whoever is seen just now stays the held one: the operator has
    /// chosen them, so every doubt from before that ends.
    pub fn forget_face(&mut self) {
        (self.mistaken, self.unknown_ms) = (false, 0);
        self.memory.forget();
        self.provisional = false;
        (self.guess, self.may_guess) = (None, false);
        self.asked = None;
        for track in &mut self.tracks {
            let id = self.next_id;
            self.next_id = id.wrapping_add(1);
            if self.held == Some(track.id) {
                self.held = Some(id);
            }
            track.doubt(id);
            (track.open, track.crossed) = (None, None);
            (track.missing, track.jumped) = (false, false);
        }
    }

    /// Whether the looks know the held one, and nobody else can be there since then.
    pub fn is_sure(&self) -> bool {
        let sure = |t: &Track| matches!(t.said, Said::Them(_)) && t.open.is_none();
        self.held.and_then(|id| self.track(id)).is_some_and(sure)
    }

    /// Whether it is known what the held person looks like.
    pub fn knows_them(&self) -> bool {
        !self.memory.is_empty()
    }

    /// Whether somebody is held and seen for long, and their face is still not known: gone, they will
    /// not be found again. The operator can choose them anew.
    pub fn is_unknown(&self) -> bool {
        self.is_held() && !self.knows_them() && self.unknown_ms >= UNKNOWN_MS
    }

    fn track(&self, id: u32) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    /// Whether this track was found by the last detection.
    fn is_here(&self, track: &Track) -> bool {
        track.seen == self.seen_at
    }

    /// Go on with the tracks. A face that two of them can explain is nobody's for sure.
    fn go_on(&mut self, now: u64, faces: &[Face]) {
        self.seen = faces.to_vec();
        self.seen.sort_by(|a, b| a.x.total_cmp(&b.x));
        let before = std::mem::replace(&mut self.seen_at, now);
        self.followed = None;
        let lately = |t: &Track| now.saturating_sub(t.seen) <= TRACK_MS && t.seen <= now;
        self.mistaken |= self.tracks.iter().any(|t| t.missing && !lately(t));
        self.tracks.retain(lately);
        let away = |t: &Track, f: &Face| t.face.distance(f.x, f.y) / t.face.width;
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for (i, track) in self.tracks.iter().enumerate() {
            for (j, face) in self.seen.iter().enumerate() {
                let far = away(track, face);
                if far <= NEAR && size_ratio(face, &track.face) < OTHER {
                    pairs.push((far, i, j));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut taken: Vec<Option<usize>> = vec![None; self.tracks.len()];
        for (_, i, j) in pairs {
            if taken[i].is_none() && !taken.contains(&Some(j)) {
                taken[i] = Some(j);
            }
        }
        // Whether it is about as near when somebody else is this face, and this one theirs.
        let either = |i: usize, j: usize| {
            let mine = away(&self.tracks[i], &self.seen[j]);
            (0..self.tracks.len()).any(|k| {
                let other = &self.tracks[k];
                let swapped = away(other, &self.seen[j]);
                if k == i || swapped > NEAR || size_ratio(&other.face, &self.seen[j]) >= OTHER {
                    return false;
                }
                match taken[k] {
                    // Whoever is not seen may be this face. For one that is not held only when they
                    // were there a moment ago: otherwise answers to looks are lost for nothing.
                    None => {
                        let lately = other.seen == before || self.held == Some(self.tracks[i].id);
                        lately && swapped < mine + EITHER
                    }
                    Some(theirs) => {
                        let back = away(&self.tracks[i], &self.seen[theirs]);
                        swapped + back < mine + away(other, &self.seen[theirs]) + EITHER
                    }
                }
            })
        };
        // Whether a face that is nobody's yet is about as near.
        let which = |i: usize, j: usize| {
            let track = &self.tracks[i];
            let near = (away(track, &self.seen[j]) + EITHER).min(NEAR);
            self.seen.iter().enumerate().any(|(k, face)| {
                let new = k != j && !taken.contains(&Some(k));
                new && away(track, face) < near && size_ratio(face, &track.face) < OTHER
            })
        };
        // Whoever appeared while the held one was not seen may be them, and this somebody else: the
        // camera was turned (cam5, 27.12.2026: the next singer stood where the first one had been).
        let instead = |i: usize| {
            let mine = &self.tracks[i];
            self.held == Some(mine.id)
                && self.tracks.iter().any(|t| {
                    t.born > mine.seen
                        && t.is_level(&mine.face)
                        && size_ratio(&t.face, &mine.face) < OTHER
                })
        };
        // Whoever was seen later than the held one, and is not now, may have come to their place while
        // the camera was turned. The size tells which of the two fits better.
        let later = |i: usize, j: usize| {
            let (mine, face) = (&self.tracks[i], &self.seen[j]);
            let fits = |t: &Track| {
                t.is_level(face) && size_ratio(&t.face, face) < size_ratio(&mine.face, face)
            };
            self.held == Some(mine.id)
                && self.tracks.iter().zip(&taken).any(|(t, j)| {
                    j.is_none() && t.seen > mine.seen && away(t, face) < CAME && fits(t)
                })
        };
        let either: Vec<bool> = taken
            .iter()
            .enumerate()
            .map(|(i, j)| {
                j.is_some_and(|j| instead(i) || later(i, j) || which(i, j) || either(i, j))
            })
            .collect();
        let missed = if self.is_beside() {
            MISSED_BESIDE_MS
        } else {
            MISSED_MS
        };
        // Somebody who was beside and is not seen now may be the one in front.
        let covers = |i: usize, j: usize| {
            let theirs = |(k, t): (usize, &Track)| {
                k != i && taken[k].is_none() && t.seen == before && away(t, &self.seen[j]) < NEAR
            };
            self.tracks.iter().enumerate().any(theirs)
        };
        let covered: Vec<bool> = taken
            .iter()
            .enumerate()
            .map(|(i, j)| j.is_some_and(|j| covers(i, j)))
            .collect();
        // How far all the faces went together, when the camera was turned.
        let mut ways = Vec::new();
        for (track, j) in self.tracks.iter().zip(&taken) {
            if let Some(face) = j.map(|j| self.seen[j]) {
                ways.push((
                    face.x - track.face.x,
                    face.y - track.face.y,
                    track.face.width,
                ));
            }
        }
        let count = ways.len().max(1) as f64;
        let (x, y) = ways
            .iter()
            .fold((0.0, 0.0), |sum, w| (sum.0 + w.0, sum.1 + w.1));
        let mean = (x / count, y / count);
        let together = |w: &(f64, f64, f64)| (w.0 - mean.0).hypot(w.1 - mean.1) <= JUMP / 2.0 * w.2;
        // One face alone tells nothing: it may be somebody else's.
        let pan = ways.len() > 1 && ways.iter().all(together);
        let (mut back, mut panned) = (None, false);
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let Some(j) = taken[i] else {
                continue;
            };
            let way = (self.seen[j].x - track.face.x).abs();
            panned |= track.seen == before && way > PANNED * track.face.width;
            let gap = now.saturating_sub(track.seen);
            let unknown = either[i] || gap > LONG_MS;
            let is_held = self.held == Some(track.id);
            let gone = is_held && (gap > missed || covered[i] && track.open.is_none());
            // For the held one a pan is a jump like any other: it is looked at soon anyway.
            let jumped = away(track, &self.seen[j]) > JUMP && (is_held || !pan);
            if unknown || gone || jumped {
                let id = self.next_id;
                self.next_id = id.wrapping_add(1);
                if unknown || !is_held {
                    track.doubt(id);
                }
                if is_held {
                    track.is_open(id, now);
                    // Without a memory there is nothing better than the nearest one.
                    self.held = (!unknown || self.memory.is_empty()).then_some(id);
                }
            }
            if is_held && self.memory.is_empty() {
                track.jumped |= jumped;
                back = Some(((track.seen, track.face), self.seen[j]));
            }
            (track.face, track.seen, track.missing) = (self.seen[j], now, false);
        }
        if panned {
            self.leave(now);
        }
        for (j, face) in self.seen.iter().enumerate() {
            if !taken.contains(&Some(j)) {
                self.tracks.push(Track::new(self.next_id, now, *face));
                self.next_id = self.next_id.wrapping_add(1);
            }
        }
        if let Some((old, face)) = back {
            self.is_back(now, old, &face);
        }
    }

    /// Somebody is at the place of the held one, whose face nobody knows yet. They were seen last at
    /// `seen`, as `old`. Whoever may be them just as well and is not seen now is missing: who came since
    /// then, who is about as near, and who was seen later and fits better by the size.
    fn is_back(&mut self, now: u64, (seen, old): (u64, Face), face: &Face) {
        let away = |f: &Face| f.distance(face.x, face.y) / f.width;
        let size = size_ratio(&old, face);
        for t in self.tracks.iter_mut().filter(|t| t.seen < now) {
            let theirs = size_ratio(&t.face, face);
            let came = t.born > seen && t.is_level(face);
            let near = away(&t.face) < (away(&old) + EITHER).min(NEAR);
            let later = t.seen > seen && away(&t.face) < CAME && theirs < size && t.is_level(face);
            t.missing |= theirs < OTHER && (came || near || later);
        }
    }

    /// Take the faces found at `now`. Without a person to follow, the face nearest to `x`, `y` is
    /// chosen.
    pub fn found(&mut self, now: u64, faces: &[Face], x: f64, y: f64) {
        self.found_with(now, faces, (x, y), None);
    }

    /// The same. `at_head` is the face at the head of the followed body, when nobody else is near:
    /// it is theirs, unless it is known to be somebody else's.
    pub fn found_with(
        &mut self,
        now: u64,
        faces: &[Face],
        wish: (f64, f64),
        at_head: Option<Face>,
    ) {
        let since = now.saturating_sub(self.seen_at).min(self.keep_ms);
        self.take(now, faces, wish, at_head);
        if self.is_found() && !self.knows_them() {
            self.unknown_ms += since;
        }
        self.make_a_guess(now);
    }

    fn take(&mut self, now: u64, faces: &[Face], wish: (f64, f64), at_head: Option<Face>) {
        self.go_on(now, faces);
        self.rest_unless_sure(now);
        // The last sight of the body counts as one of the face, when that is not kept any more.
        let kept = |l: (u64, Face)| now.saturating_sub(l.0) <= self.keep_ms;
        let head = self
            .head
            .filter(|h| self.last.is_none_or(|l| l.0 < h.0 && !kept(l)));
        if let Some((seen, face)) = head {
            self.last = Some((seen.min(now.saturating_sub(self.keep_ms + 1)), face));
        }
        if let Some(id) = self.known_here().or_else(|| {
            let held = self.held.and_then(|id| self.track(id));
            held.filter(|t| self.is_here(t)).map(|t| t.id)
        }) {
            self.hold(now, id);
            return;
        }
        let here = |face: Face| {
            let same = |t: &&Track| self.is_here(t) && t.face == face;
            self.tracks.iter().find(same)
        };
        if let Some(track) = at_head.and_then(here)
            && !matches!(track.said, Said::Other(_))
        {
            let id = track.id;
            self.hold(now, id);
            // Nobody has seen yet that it is them.
            let anew = self.next_id;
            self.next_id = anew.wrapping_add(1);
            self.held = Some(anew);
            if let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) {
                track.is_open(anew, now);
            }
            return;
        }
        if let Some(face) = self.another_one(now, wish) {
            // As after a press of the button.
            self.forget();
            self.has_chosen = true;
            if let Some(id) = self
                .tracks
                .iter()
                .find(|t| self.is_here(t) && t.face == face)
                .map(|t| t.id)
            {
                self.hold(now, id);
            }
            return;
        }
        let chosen = match self.last {
            None => {
                let away = |f: &&Face| f.distance(wish.0, wish.1);
                self.seen
                    .iter()
                    .min_by(|a, b| away(a).total_cmp(&away(b)))
                    .copied()
            }
            // Nobody knows their face yet, so only the place and the size are left.
            Some((_, old)) if self.memory.is_empty() => {
                let away = |f: &Face| f.distance(old.x, old.y) / old.width;
                let mut near = self.seen.iter().filter(|f| away(f) < BESIDE);
                // With somebody beside it may be either of them.
                let only = near.next().filter(|_| near.next().is_none()).copied();
                only.filter(|f| away(f) < SAME_PLACE && size_ratio(f, &old) < SAME_SIZE)
            }
            Some(_) => None,
        };
        if let Some(id) = chosen.and_then(here).map(|t| t.id) {
            if let (Some(old), Some(face)) = (self.last, chosen) {
                self.is_back(now, old, &face);
            }
            self.hold(now, id);
        }
    }

    /// With somebody beside, the held one is followed only while the looks go on to know them. The
    /// place alone does not tell the two apart.
    fn rest_unless_sure(&mut self, now: u64) {
        let (held, beside) = (self.held, self.is_beside());
        let since = |at: u64| now.saturating_sub(at);
        let company = self.company.filter(|c| since(c.1) <= STALE_MS);
        self.company = if beside {
            Some((company.map_or(now, |c| c.0), now))
        } else {
            company
        };
        // Before that nobody could prove it.
        if self.memory.is_empty() {
            return;
        }
        let came = self.company.map_or(now, |c| c.0);
        let Some(track) = self.tracks.iter_mut().find(|t| held == Some(t.id)) else {
            return;
        };
        // The time counts from when somebody came: before that nobody else could be it.
        let crossed = track.crossed.or(beside.then_some(now));
        track.crossed = crossed.filter(|_| track.open.is_some());
        let unproven = track.crossed.is_some_and(|at| since(at) > PROVE_MS);
        let stale = beside && since(track.proven) > STALE_MS && since(came) > PROVE_MS;
        if unproven || stale {
            track.said = Said::Unknown;
            self.lose(now);
        }
    }

    /// The track that is known to be the held person: the most alike one, if there are two.
    fn known_here(&self) -> Option<u32> {
        let known = |t: &Track| match t.said {
            Said::Them(likeness) if self.is_here(t) => Some((t.id, likeness)),
            _ => None,
        };
        let known = self.tracks.iter().filter_map(known);
        known.max_by(|a, b| a.1.total_cmp(&b.1)).map(|k| k.0)
    }

    /// This track, found just now, is the person.
    fn hold(&mut self, now: u64, id: u32) {
        let Some(face) = self.track(id).map(|t| t.face) else {
            return;
        };
        let lately = self.last.filter(|(seen, old)| {
            now.saturating_sub(*seen) <= LONG_MS
                && size_ratio(old, &face) < OTHER
                && old.distance(face.x, face.y) <= NEAR * old.width
        });
        if face.x.min(self.width as f64 - face.x) < AT_SIDE * face.width {
            self.leave(now);
        }
        self.sight = now;
        self.last = Some((now, lately.map_or(face, |(_, old)| smooth(old, face))));
        self.held = Some(id);
        self.followed = self.seen.iter().position(|f| *f == face);
    }

    /// Nobody is held, and one blurred face is where they were: it may be them. Only once, until they
    /// are known again.
    fn make_a_guess(&mut self, now: u64) {
        let Some((lost, last)) = self.last.filter(|_| self.followed.is_none()) else {
            self.guess = None;
            return;
        };
        if let Some(mut guess) = self.guess.take() {
            let kept = |t: &&Track| now.saturating_sub(t.seen) <= self.keep_ms;
            let track = self.track(guess.id).filter(kept).map(|t| t.face);
            if let Some(face) = track
                && now.saturating_sub(guess.since) < GUESS_MS
            {
                guess.face = smooth(guess.face, face);
                self.guess = Some(guess);
            }
            return;
        }
        if !self.may_guess || now.saturating_sub(lost) > GUESS_AFTER_MS {
            return;
        }
        let near = |t: &&Track| {
            self.is_here(t) && t.face.distance(last.x, last.y) < GUESS_NEAR * last.width
        };
        let mut near = self.tracks.iter().filter(near);
        let (Some(track), None) = (near.next(), near.next()) else {
            return;
        };
        if track.blurred < GUESS_LOOKS || size_ratio(&track.face, &last) > GUESS_SIZE {
            return;
        }
        let (id, face) = (track.id, track.face);
        let since = now;
        (self.guess, self.may_guess) = (Some(Guess { id, since, face }), false);
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) {
            (track.asked, track.times) = (None, 0);
        }
    }

    /// A face that may be the lost person, too blurred to be known. Where somebody of this size is
    /// sharp a look can tell.
    pub fn guess(&self) -> Option<Face> {
        self.guess.map(|g| g.face)
    }

    /// The face to look at closely now, one of the last detection, and the number of its track.
    pub fn wants(&self, now: u64) -> Option<(u32, Face)> {
        let (_, last) = self.last?;
        if self.mistaken {
            return None;
        }
        let due = |t: &Track, wait: u64| t.asked.is_none_or(|at| now.saturating_sub(at) >= wait);
        if let Some(held) = self
            .held
            .and_then(|id| self.track(id))
            .filter(|t| self.is_here(t) && self.followed.is_some())
        {
            let wait = match held.said {
                _ if self.memory.is_empty() || held.open.is_some() => held.waits(),
                _ if self.memory.len() < ENOUGH => ASK_LATER_MS,
                Said::Them(_) if self.is_beside() => CHECK_BESIDE_MS,
                Said::Them(_) => CHECK_MS,
                _ => held.waits(),
            };
            return due(held, wait).then_some((held.id, held.face));
        }
        if self.memory.is_empty() {
            return None;
        }
        if let Some(track) = self.guess.and_then(|g| self.track(g.id))
            && self.is_here(track)
        {
            return due(track, ASK_MS).then_some((track.id, track.face));
        }
        let asks = |t: &&Track| {
            self.is_here(t)
                && match t.said {
                    Said::Other(at) => now.saturating_sub(at) >= AGAIN_MS && due(t, AGAIN_MS),
                    _ => due(t, t.waits()),
                }
        };
        // Everybody once, first whoever is near where they were and about as big.
        let away = |t: &Track| t.face.distance(last.x, last.y) * size_ratio(&t.face, &last).powi(2);
        let next = self.tracks.iter().filter(asks).min_by(|a, b| {
            let times = a.times.cmp(&b.times);
            times.then(away(a).total_cmp(&away(b)))
        });
        next.map(|t| (t.id, t.face))
    }

    /// The first look at the held person. One of a turned face counts until there is a better one.
    fn remember_first(&mut self, look: &Portrait) {
        self.memory.add(&look.print);
        self.provisional = !look.good;
        // From now on the looks tell whether it is them.
        (self.may_guess, self.mistaken) = (true, false);
    }

    /// Whether this track is the one who was chosen, whose face nobody knows yet.
    fn is_chosen(&self, id: u32) -> bool {
        let jumped = self.track(id).is_none_or(|t| t.jumped) && self.is_beside();
        let missing = self.tracks.iter().any(|t| t.missing);
        let mistaken = self.mistaken || missing || jumped;
        self.memory.is_empty() && self.held == Some(id) && !mistaken
    }

    /// The face of [`Target::wants`] is looked at now. Tell before what happens next.
    pub fn asked(&mut self, id: u32) {
        let chosen = self.is_chosen(id);
        self.asked = Some(Asked { id, chosen });
    }

    /// What a look at the face of this track has shown. `None`: it could not be looked at.
    pub fn told(&mut self, now: u64, id: u32, portrait: Option<Portrait>) {
        let (is_held, beside) = (self.held == Some(id), self.is_beside());
        let may_learn = self.is_chosen(id);
        let chosen = self.asked.take().is_some_and(|a| a.id == id && a.chosen);
        let Some(track) = self.tracks.iter_mut().find(|t| t.id == id) else {
            // Nobody knows where they are by now, but it is known what they look like.
            if chosen && let Some(look) = portrait.filter(|p| p.good || p.turned) {
                self.remember_first(&look);
            }
            return;
        };
        track.asked = Some(now);
        track.times += 1;
        let Some(look) = portrait else {
            return;
        };
        let Portrait {
            print,
            sharp,
            good,
            turned,
        } = look;
        let mistaken = beside || track.open.is_some();
        if self.memory.is_empty() {
            // Whoever the operator took, as long as nobody else can be there by now.
            if is_held && (good || turned) && (chosen || may_learn) {
                (track.said, track.proven, track.open) = (Said::Them(1.0), now, None);
                self.remember_first(&look);
            }
            return;
        }
        let mut likeness = self.memory.likeness(&print);
        let better = likeness >= KNOWN || !mistaken && likeness >= STRANGE;
        if is_held && good && self.provisional && better {
            // Something better to begin with.
            self.memory.forget();
            self.memory.add(&print);
            (self.provisional, likeness) = (false, 1.0);
        }
        track.blurred = if !sharp && likeness >= STRANGE {
            track.blurred + 1
        } else {
            0
        };
        track.unlike += match likeness {
            ..STRANGE if good => UNLIKE,
            ..STRANGE => u32::from(sharp),
            ..KNOWN => u32::from(good),
            _ => 0,
        };
        if likeness >= KNOWN {
            track.unlike = 0;
        }
        if sharp && likeness < STRANGE && self.guess.is_some_and(|g| g.id == id) {
            self.guess = None;
        }
        if likeness >= KNOWN {
            self.may_guess = true;
            track.said = Said::Them(likeness);
            (track.proven, track.open, track.times) = (now, None, 0);
            track.low.clear();
            if is_held && good && (KEPT..1.0).contains(&likeness) {
                self.memory.add(&print);
            }
        } else if likeness < STRANGE && (good || is_held && mistaken) {
            if good && self.memory.len() >= FEW {
                track.low.push(likeness);
            }
            track.said =
                if track.low.len() >= STRANGE_LOOKS || good && !is_held && likeness < STRANGER {
                    track.low.clear();
                    Said::Other(now)
                } else {
                    Said::Unknown
                };
            // One look against it, and the lens rests until a look knows them.
            if is_held {
                self.lose(now);
            }
        } else if likeness < STRANGE && is_held {
            // Alone and unclear: the next look soon. A second one against it is enough, when the
            // face is only turned far. Out of focus everybody is unlike.
            track.said = Said::Unknown;
            if sharp {
                (track.open, track.times) = (Some(now), 0);
            }
        }
    }

    /// The held face was not theirs, so its place is not measured any more either.
    fn lose(&mut self, now: u64) {
        let open = self.held.and_then(|id| self.track(id)).and_then(|t| t.open);
        // Since then it may have been somebody else.
        self.sight = open.map_or(self.sight, |at| at.min(self.sight));
        (self.held, self.followed) = (None, None);
        let old = now.saturating_sub(self.keep_ms + 1);
        self.last = self.last.map(|(seen, face)| (seen.min(old), face));
    }

    /// Whether this face of the last detection is known to be somebody else's.
    pub fn is_other(&self, face: &Face) -> bool {
        let other = |t: &Track| matches!(t.said, Said::Other(_)) && t.face == *face;
        self.tracks.iter().any(|t| self.is_here(t) && other(t))
    }

    /// Whether at most one face is there, and nobody else was seen lately.
    pub fn is_alone(&self) -> bool {
        let theirs = |t: &Track| self.held == Some(t.id) || self.is_here(t);
        self.seen.len() < 2 && self.tracks.iter().all(theirs)
    }

    /// Where the person was last, however long ago.
    pub fn last_place(&self) -> Option<Face> {
        self.last.map(|(_, face)| face)
    }

    /// The followed person is turned away and has the head here.
    pub fn turned(&mut self, now: u64, head: Face) {
        self.sight = now;
        self.head = Some((now, head));
    }

    /// Whether somebody is held, also while their face is not found. Not when nobody knows any more
    /// who of the people it is.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Whether the followed face was found by the last detection.
    pub fn is_found(&self) -> bool {
        self.followed.is_some()
    }

    /// The operator wants somebody else: go on to the next face on the right, after the last one
    /// to the first. Returns whether there was another one.
    pub fn next(&mut self, now: u64) -> bool {
        let (faces, followed) = self.faces(now);
        let next = match (followed, self.last) {
            (Some(i), _) => (i + 1) % faces.len(),
            // The followed face is not found just now.
            (None, Some((_, old))) => faces.iter().position(|f| f.x > old.x).unwrap_or(0),
            (None, None) => 0,
        };
        let Some(face) = faces.get(next).filter(|_| followed != Some(next)).copied() else {
            if followed.is_some() && self.memory.is_empty() {
                // Nobody else is there, so it is them who were chosen.
                self.forget_face();
            }
            return false;
        };
        // Everybody gets a new number, so that no answer about the one before counts any more.
        self.forget();
        let here = |t: &&Track| self.is_here(t) && t.face == face;
        let Some(id) = self.tracks.iter().find(here).map(|t| t.id) else {
            return false;
        };
        self.hold(now, id);
        true
    }

    /// The faces seen lately from left to right, and which of them is followed.
    pub fn faces(&self, now: u64) -> (&[Face], Option<usize>) {
        if now.saturating_sub(self.seen_at) > self.keep_ms {
            return (&[], None);
        }
        (&self.seen, self.followed)
    }

    /// The region to measure at `now`, while there is a face.
    pub fn region(&self, now: u64) -> Option<Region> {
        let face = self.face(now)?;
        let side = |middle: f64, size: f64, limit: usize| {
            let start = (middle - size / 2.0).clamp(0.0, limit as f64) as usize;
            let end = (middle + size / 2.0).clamp(0.0, limit as f64) as usize;
            (start, end - start)
        };
        let (x, width) = side(face.x, face.width * INNER, self.width);
        let (y, height) = side(face.y, face.height * INNER, self.height);
        Some(Region {
            x,
            y,
            width,
            height,
        })
    }

    /// The followed face, if it was seen lately.
    pub fn face(&self, now: u64) -> Option<Face> {
        let (seen, face) = self.last?;
        (now.saturating_sub(seen) <= self.keep_ms).then_some(face)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f64, y: f64) -> Face {
        Face {
            x,
            y,
            width: 200.0,
            height: 260.0,
        }
    }

    fn target() -> Target {
        Target::new(1920, 1080, 500)
    }

    fn middle(t: &Target, now: u64) -> Option<(usize, usize)> {
        t.region(now)
            .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
    }

    #[test]
    fn it_takes_the_face_nearest_to_the_wish_and_stays_with_it() {
        let mut t = target();
        t.found(0, &[face(400.0, 300.0), face(1000.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&t, 0), Some((1000, 300)));
        // The person walks to the side, another one is nearer to the wish now.
        for (i, x) in [1100.0, 1200.0, 1300.0, 1400.0].into_iter().enumerate() {
            t.found(
                200 * (i as u64 + 1),
                &[face(960.0, 540.0), face(x, 300.0)],
                960.0,
                540.0,
            );
        }
        assert_eq!(middle(&t, 800), Some((1400, 300)));
    }

    /// A sharp look from the front at one of several people.
    fn portrait(who: usize) -> Portrait {
        Portrait {
            print: std::array::from_fn(|i| if i == who { 1.0 } else { 0.0 }),
            sharp: true,
            good: true,
            turned: false,
        }
    }

    /// The face at 1000 is held and known.
    fn known() -> Target {
        let mut t = target();
        for now in (0..4100).step_by(260) {
            t.found(now, &[face(1000.0, 300.0)], 960.0, 540.0);
            if let Some((id, _)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(0)));
            }
        }
        t
    }

    /// The held one is gone after 4000 ms and somebody else, who looks like `who`, is at `x`. Returns
    /// when they were taken.
    fn another_comes(t: &mut Target, may: May, who: usize, x: f64) -> Option<u64> {
        t.may_choose(may);
        // The camera goes on to the next one.
        t.found(4160, &[face(1150.0, 300.0)], 960.0, 540.0);
        (4420..12_000).step_by(260).find(|&now| {
            t.found(now, &[face(x, 320.0)], 960.0, 540.0);
            let taken = t.is_found();
            if !taken && let Some((id, _)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(who)));
            }
            taken
        })
    }

    #[test]
    fn with_the_permission_the_next_singer_is_taken() {
        let mut t = known();
        let taken = another_comes(&mut t, May::Left, 1, 700.0).expect("nobody is taken");
        assert!((5600..6700).contains(&taken), "{taken}");
        assert!(t.has_chosen() && !t.has_chosen(), "told once");
        // From now on this one is held, and the first one is somebody else.
        assert!(!t.knows_them());
        let (id, _) = t.wants(taken).expect("they are learnt");
        t.told(taken + 100, id, Some(portrait(1)));
        assert!(t.knows_them());
    }

    /// cam5, 31.12.2026, 23:03:34: the next singer was a little like the first one, and nobody was
    /// held for 12 s.
    #[test]
    fn with_the_permission_somebody_a_little_like_them_is_taken_after_two_looks() {
        let mut t = known();
        t.may_choose(May::Left);
        let mut looks = 0;
        t.found(4160, &[face(1150.0, 300.0)], 960.0, 540.0);
        let taken = (4420..12_000).step_by(260).find(|&now| {
            t.found(now, &[face(700.0, 320.0)], 960.0, 540.0);
            if !t.is_found()
                && let Some((id, _)) = t.wants(now)
            {
                let mut alike = portrait(1);
                (alike.print[0], alike.print[1]) = (0.45, 0.893);
                t.told(now + 100, id, Some(alike));
                looks += 1;
            }
            t.is_found()
        });
        assert!(taken.is_some_and(|at| at < 6800), "{taken:?}");
        assert!((2..=3).contains(&looks), "{looks}");
    }

    /// Review of pull request 44: the preacher was in plain view, in profile, and not known for a while.
    #[test]
    fn with_the_permission_nobody_is_taken_while_an_unclear_face_may_be_them() {
        let mut t = known();
        t.may_choose(May::Left);
        t.found(4160, &[face(1150.0, 300.0)], 960.0, 540.0);
        for now in (4420..30_000).step_by(260) {
            t.found(
                now,
                &[face(500.0, 300.0), face(1150.0, 300.0)],
                400.0,
                300.0,
            );
            if let Some((id, f)) = t.wants(now) {
                let look = if f.x < 800.0 {
                    portrait(1)
                } else {
                    Portrait {
                        good: false,
                        turned: true,
                        ..portrait(2)
                    }
                };
                t.told(now + 100, id, Some(look));
            }
            assert!(!t.has_chosen(), "{now}");
        }
    }

    /// Third review of pull request 44: one quick step counted as the camera leaving, and the time since
    /// then as the time they were gone.
    #[test]
    fn with_the_permission_a_step_and_one_missed_look_are_no_leaving() {
        let mut t = known();
        t.may_choose(May::Left);
        let there = |t: &mut Target, now: u64, faces: &[Face]| {
            t.found(now, faces, 400.0, 300.0);
            if let Some((id, f)) = t.wants(now) {
                let look = if f.x < 800.0 {
                    portrait(1)
                } else {
                    Portrait {
                        good: false,
                        turned: true,
                        ..portrait(2)
                    }
                };
                t.told(now + 100, id, Some(look));
            }
        };
        let both = [face(500.0, 300.0), face(1150.0, 300.0)];
        for now in (4160..9000).step_by(260) {
            there(&mut t, now, &both);
        }
        // The held one is not found for a second.
        for now in (9100..10_100).step_by(260) {
            there(&mut t, now, &both[..1]);
            assert!(!t.has_chosen(), "{now}");
        }
    }

    #[test]
    fn with_the_permission_somebody_covered_is_waited_for() {
        // They did not leave the picture: a head or a hand is in front of them.
        let mut t = known();
        t.may_choose(May::Left);
        for now in (4160..30_000).step_by(260) {
            t.found(now, &[face(500.0, 300.0)], 960.0, 540.0);
            if let Some((id, _)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(1)));
            }
            assert!(!t.has_chosen(), "{now}");
        }
    }

    /// cam5, 31.12.2026, 23:04:08: with the pan the square went over to the next singer, and only a look
    /// told that it was another one.
    #[test]
    fn with_the_permission_the_time_counts_from_when_it_may_have_been_another_one() {
        let mut t = known();
        t.may_choose(May::Left);
        let taken = (4160..30_000).step_by(260).find(|&now| {
            t.found(now, &[face(1180.0, 300.0)], 960.0, 540.0);
            if let Some((id, _)) = t.wants(now).filter(|_| now > 6000) {
                t.told(now + 100, id, Some(portrait(1)));
            }
            t.has_chosen()
        });
        assert!(taken.is_some_and(|at| at < 7500), "{taken:?}");
    }

    /// cam5, 27.12.2026, 11:10:09: with the new scene the preacher went down from the stage and sat, and
    /// a woman began to speak.
    #[test]
    fn after_a_new_scene_whoever_went_out_of_sight_is_not_waited_for() {
        for (may, somebody_else, taken) in [
            (May::Gone, false, true),
            (May::Left, false, false),
            // With people around they may be covered.
            (May::Gone, true, false),
        ] {
            let mut t = known();
            t.may_choose(may);
            let when = (4160..30_000).step_by(260).find(|&now| {
                let mut faces = vec![face(700.0, 320.0)];
                if somebody_else {
                    faces.push(face(1600.0, 320.0));
                }
                t.found(now, &faces, 960.0, 540.0);
                if let Some((id, f)) = t.wants(now).filter(|_| !t.is_found()) {
                    t.told(
                        now + 100,
                        id,
                        Some(portrait(if f.x < 900.0 { 1 } else { 2 })),
                    );
                }
                t.has_chosen()
            });
            assert_eq!(when.is_some(), taken, "{may:?}, {somebody_else}: {when:?}");
            assert!(
                when.is_none_or(|at| (8900..10_500).contains(&at)),
                "{when:?}"
            );
        }
    }

    /// Review of pull request 45: on air a step of the covered preacher counted as a turn of the camera,
    /// and whoever stood beside was taken after 1.6 s.
    #[test]
    fn after_a_new_scene_a_turn_of_the_camera_takes_nobody_sooner() {
        let mut t = known();
        t.may_choose(May::Gone);
        t.found(4160, &[face(1180.0, 300.0)], 960.0, 540.0);
        for now in (4420..9000).step_by(260) {
            t.found(now, &[face(1400.0, 320.0)], 960.0, 540.0);
            if let Some((id, _)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(1)));
            }
            assert!(!t.has_chosen(), "{now}");
        }
    }

    /// Second review of pull request 44: the camera went on over several people, and the next singer was
    /// taken only after 10 s.
    #[test]
    fn with_the_permission_a_long_pan_is_no_reason_to_wait() {
        let mut t = known();
        t.may_choose(May::Left);
        t.found(4160, &[face(1150.0, 300.0)], 960.0, 540.0);
        for (i, x) in [1700.0, 1500.0, 1300.0, 1100.0, 900.0, 700.0, 700.0]
            .into_iter()
            .enumerate()
        {
            t.found(4420 + 260 * i as u64, &[face(x, 320.0)], 960.0, 540.0);
        }
        let taken = (6240..30_000).step_by(260).find(|&now| {
            t.found(now, &[face(700.0, 320.0)], 960.0, 540.0);
            if !t.is_found()
                && let Some((id, _)) = t.wants(now)
            {
                t.told(now + 100, id, Some(portrait(1)));
            }
            t.has_chosen()
        });
        assert!(taken.is_some_and(|at| at < 7500), "{taken:?}");
    }

    #[test]
    fn with_the_permission_an_unknown_one_who_is_gone_is_not_waited_for() {
        // Taken a moment ago and gone again before a look could show the face.
        for mistaken in [false, true] {
            let mut t = target();
            for now in (0..1100).step_by(260) {
                t.found(now, &[face(1000.0, 300.0)], 960.0, 540.0);
            }
            t.found(1300, &[face(1150.0, 300.0)], 960.0, 540.0);
            // Nobody is looked at then until the operator chooses again.
            t.mistaken = mistaken;
            t.may_choose(May::Left);
            let taken = (1560..9000).step_by(260).find(|&now| {
                t.found(now, &[face(300.0, 400.0)], 960.0, 540.0);
                t.is_found()
            });
            let taken = taken.expect("nobody is taken");
            assert!((4300..5300).contains(&taken), "{taken}");
            assert!(t.has_chosen() && t.wants(taken).is_some());
        }
    }

    #[test]
    fn without_the_permission_nobody_is_taken() {
        let mut t = known();
        assert_eq!(another_comes(&mut t, May::No, 1, 700.0), None);
        assert!(!t.has_chosen());
    }

    #[test]
    fn with_the_permission_the_held_one_is_still_known_when_they_come_back() {
        let mut t = known();
        assert!(another_comes(&mut t, May::Left, 0, 300.0).is_some());
        assert!(!t.has_chosen() && t.knows_them());
    }

    #[test]
    fn with_the_permission_nobody_is_taken_while_the_held_one_is_seen() {
        let mut t = known();
        t.may_choose(May::Left);
        for now in (4160..12_000).step_by(260) {
            t.found(
                now,
                &[face(500.0, 300.0), face(1000.0, 300.0)],
                400.0,
                300.0,
            );
            if let Some((id, f)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(usize::from(f.x < 800.0))));
            }
            assert_eq!(middle(&t, now), Some((1000, 300)), "{now}");
        }
        assert!(!t.has_chosen());
    }

    #[test]
    fn with_the_permission_whoever_is_not_known_to_be_another_one_is_not_taken() {
        // Blurred or from the side: it may be the held one.
        let mut t = known();
        t.may_choose(May::Left);
        for now in (4160..12_000).step_by(260) {
            t.found(now, &[face(700.0, 320.0)], 960.0, 540.0);
            if let Some((id, _)) = t.wants(now) {
                let sharp = Portrait {
                    sharp: false,
                    good: false,
                    ..portrait(1)
                };
                t.told(now + 100, id, Some(sharp));
            }
            assert!(!t.is_found(), "{now}");
        }
    }

    /// Third review of 27.12.2026: the look was from before the jump, and proved whoever was there
    /// afterwards.
    #[test]
    fn an_answer_from_before_a_jump_proves_nobody() {
        let mut t = known();
        t.found(9000, &[face(1000.0, 300.0)], 960.0, 540.0);
        let (before, _) = t.wants(9000).unwrap();
        t.found(9260, &[face(1180.0, 300.0)], 960.0, 540.0);
        t.told(9300, before, Some(portrait(0)));
        t.found(9520, &[face(1180.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(9520).expect("nobody is looked at again");
        assert_ne!(id, before);
        t.told(9800, id, Some(portrait(1)));
        assert!(!t.is_found(), "somebody else is followed");
    }

    /// cam5, 27.12.2026, 11:24:37: somebody stood in front of the held person, half a face aside, and
    /// was held for 5.7 s, because one look against it did not count.
    #[test]
    fn with_somebody_beside_one_look_against_it_is_enough() {
        for good in [true, false] {
            let mut t = known();
            let faces = [face(1000.0, 300.0), face(1350.0, 300.0)];
            for now in [4260, 4520] {
                t.found(now, &faces, 960.0, 540.0);
            }
            // They change places without a jump.
            let (id, _) = t.wants(9000).unwrap();
            let other = Portrait {
                good,
                ..portrait(1)
            };
            t.told(4800, id, Some(other));
            assert!(!t.is_found(), "good {good}");
            t.found(5040, &faces, 960.0, 540.0);
            assert_eq!(t.region(5040), None, "good {good}");
        }
    }

    /// A blurred or dark face resembles nobody, and that is not for the person.
    #[test]
    fn alone_only_sharp_looks_speak_against_it() {
        let turned = Portrait {
            good: false,
            ..portrait(1)
        };
        let blurred = Portrait {
            sharp: false,
            ..turned
        };
        for (look, most) in [(portrait(1), 1), (turned, 2), (blurred, 99)] {
            let mut t = known();
            let mut looks = 0;
            for i in 0..100_u64 {
                let now = 4160 + i * 260;
                t.found(now, &[face(1000.0, 300.0)], 960.0, 540.0);
                if !t.is_found() {
                    break;
                }
                if let Some((id, _)) = t.wants(now) {
                    t.told(now + 100, id, Some(look));
                    looks += 1;
                }
            }
            assert_eq!(t.is_found(), most == 99, "{looks} of {most}");
            assert!(looks <= most || most == 99, "{looks} of {most}");
        }
    }

    /// Nobody can tell by the place which of two it is.
    #[test]
    fn with_somebody_beside_it_has_to_be_proven() {
        for jump in [0.0, 140.0] {
            let mut t = known();
            let mut until = 0;
            for i in 0..40_u64 {
                let now = 4260 + i * 260;
                let x = 1000.0 + jump;
                t.found(now, &[face(x, 300.0), face(x + 380.0, 300.0)], 960.0, 540.0);
                if t.is_found() {
                    until = now - 4260;
                }
            }
            let most = if jump > 0.0 { 2100 } else { 5200 };
            assert!((1000..most).contains(&until), "{jump}: {until}");
        }
    }

    /// Third review: the speaker looks aside when it is switched on, and somebody walks past in front.
    #[test]
    fn whoever_came_before_the_first_look_is_not_learnt() {
        let mut t = target();
        let turned = |who| Portrait {
            good: false,
            turned: true,
            ..portrait(who)
        };
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(0).unwrap();
        t.told(300, id, Some(turned(0)));
        t.found(
            260,
            &[face(1000.0, 300.0), face(1300.0, 300.0)],
            960.0,
            540.0,
        );
        t.found(520, &[face(1130.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(9000).unwrap();
        t.told(800, id, Some(portrait(1)));
        assert!(!t.is_found(), "somebody else is learnt");
    }

    /// 27.12.2026, 10:37 on cam5, replayed: after one look at the speaker the face jumped to somebody
    /// who walked past. Their face was remembered instead, and followed from then on.
    #[test]
    fn after_a_jump_an_unlike_face_is_not_learnt_instead() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(0).unwrap();
        t.told(300, id, Some(portrait(0)));
        // Only somebody beside is found now.
        t.found(260, &[face(1180.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(2000).unwrap();
        t.told(2300, id, Some(portrait(1)));
        assert!(!t.is_found(), "somebody else is followed");
        // The speaker is known as before.
        t.found(6000, &[face(400.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(6000).unwrap();
        t.told(6300, id, Some(portrait(0)));
        t.found(6500, &[face(400.0, 300.0)], 960.0, 540.0);
        assert!(t.is_found(), "the speaker is forgotten");
    }

    /// Fourth review: the camera pans, and the answer to a look finds nobody any more, because the
    /// face that jumped with the picture had got a new number. 33 good answers of 209 were lost so.
    #[test]
    fn a_pan_loses_no_answer_about_a_face_that_is_not_held() {
        let mut t = known();
        for now in (4260..7000).step_by(260) {
            t.found(now, &[], 960.0, 540.0);
        }
        t.found(
            7000,
            &[face(300.0, 300.0), face(800.0, 300.0)],
            960.0,
            540.0,
        );
        t.found(
            7260,
            &[face(300.0, 300.0), face(800.0, 300.0)],
            960.0,
            540.0,
        );
        let (id, them) = t.wants(7260).unwrap();
        let by = 130.0;
        let after = [face(300.0 + by, 300.0), face(800.0 + by, 300.0)];
        t.found(7520, &after, 960.0, 540.0);
        t.told(7600, id, Some(portrait(0)));
        t.found(7780, &after, 960.0, 540.0);
        assert_eq!(t.face(7780).map(|f| f.x), Some(them.x + by));
    }

    /// Fourth review: a face that was near a while ago and is gone says nothing against this one.
    #[test]
    fn an_old_face_loses_no_answer_about_another_one() {
        let mut t = known();
        for now in (4260..7000).step_by(260) {
            t.found(now, &[], 960.0, 540.0);
        }
        let there = face(600.0, 300.0);
        t.found(7000, &[face(520.0, 300.0), there], 960.0, 540.0);
        t.found(7260, &[there], 960.0, 540.0);
        t.found(7520, &[there], 960.0, 540.0);
        let (id, _) = t.wants(7520).unwrap();
        t.found(7780, &[there], 960.0, 540.0);
        t.told(7900, id, Some(portrait(0)));
        t.found(8040, &[there], 960.0, 540.0);
        assert!(t.is_found());
    }

    /// cam5, 27.12.2026, 10:37:39: the camera was turned during a look. The neighbour was then as near
    /// to the old place as the person, got the answer about them and was held for 1.6 s.
    #[test]
    fn an_answer_is_nobodys_when_two_faces_may_be_the_one_looked_at() {
        let mut t = known();
        for now in (4260..7000).step_by(260) {
            t.found(now, &[], 960.0, 540.0);
        }
        let there = [face(831.0, 247.0)];
        t.found(7000, &there, 960.0, 540.0);
        let (id, _) = t.wants(7000).unwrap();
        // The neighbour was not found before.
        let two = [face(790.0, 247.0), face(880.0, 247.0)];
        t.found(7260, &two, 960.0, 540.0);
        t.told(7400, id, Some(portrait(0)));
        t.found(7520, &two, 960.0, 540.0);
        assert!(!t.is_found(), "held without a look at them");
        // One look at each of them tells.
        for now in (7520..9000).step_by(260) {
            t.found(now, &two, 960.0, 540.0);
            if let Some((id, face)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(usize::from(face.x < 850.0))));
            }
        }
        assert_eq!(t.face(8820).map(|f| f.x), Some(880.0));
    }

    /// cam5, 27.12.2026, 10:39:05: the speaker was hidden for 1.3 s, the camera was turned, and the
    /// neighbour, who had been seen all the time, came to the speaker's place and was held for 2 s.
    #[test]
    fn a_neighbour_seen_later_may_be_the_face_that_comes_back() {
        let mut t = known();
        let neighbour = |x: f64| Face {
            width: 155.0,
            height: 200.0,
            ..face(x, 260.0)
        };
        t.somebody_beside(true);
        for now in [4260, 4520] {
            t.found(now, &[neighbour(600.0), face(1000.0, 300.0)], 960.0, 540.0);
        }
        for (now, x) in [(4780, 610.0), (5040, 630.0), (5300, 660.0)] {
            t.found(now, &[neighbour(x)], 960.0, 540.0);
        }
        t.found(5560, &[neighbour(980.0)], 960.0, 540.0);
        assert!(!t.is_found(), "the neighbour is held");
        // The speaker themselves, as big as before, is taken.
        let mut t = known();
        t.found(4260, &[neighbour(660.0), face(1000.0, 300.0)], 960.0, 540.0);
        for now in (4520..5300).step_by(260) {
            t.found(now, &[neighbour(660.0)], 960.0, 540.0);
        }
        t.found(5300, &[face(980.0, 300.0)], 960.0, 540.0);
        assert!(t.is_found());
    }

    /// cam5, 27.12.2026, 10:54:26 (`walks-behind-people`): a head far below the speaker was seen a moment
    /// before they came back, and they were doubted for it.
    #[test]
    fn whoever_is_much_lower_did_not_come_to_the_place() {
        let mut t = known();
        let low = Face {
            width: 220.0,
            height: 220.0,
            ..face(900.0, 560.0)
        };
        t.found(4260, &[low, face(1000.0, 300.0)], 960.0, 540.0);
        t.found(4520, &[low], 960.0, 540.0);
        let back = Face {
            width: 180.0,
            height: 220.0,
            ..face(990.0, 310.0)
        };
        t.found(4780, &[back], 960.0, 540.0);
        assert!(t.is_found());
    }

    /// Follow these faces from `from` for 60 s, with a clear look at everybody who is asked about.
    fn looked_at(t: &mut Target, from: u64, faces: &[Face], who: impl Fn(&Face) -> usize) {
        for now in (from..from + 60_000).step_by(260) {
            t.found(now, faces, 960.0, 540.0);
            if let Some((id, face)) = t.wants(now) {
                t.asked(id);
                t.told(now + 100, id, Some(portrait(who(&face))));
            }
        }
    }

    /// Fifth review: the held face jumped beside a neighbour while autofocus was off. The doubt never
    /// ended, and no look was ever learnt. After the choice a jump is a doubt: see
    /// `whoever_is_found_aside_with_a_third_one_beside_is_not_learnt`.
    #[test]
    fn a_doubt_from_before_the_choice_does_not_count() {
        let faces = |x: f64| [face(800.0, 300.0), face(x, 300.0), face(1330.0, 300.0)];
        let held = |f: &Face| usize::from((f.x - 1000.0).abs() > 1.0);
        for choices in 0..3 {
            let mut t = target();
            for now in [0, 260, 520] {
                t.found(now, &faces(1130.0), 1130.0, 300.0);
            }
            t.found(780, &faces(1000.0), 960.0, 540.0);
            assert_eq!(t.face(780).map(|f| f.x), Some(1000.0));
            for _ in 0..choices {
                t.forget_face();
            }
            looked_at(&mut t, 1040, &faces(1000.0), held);
            assert_eq!(t.knows_them(), choices > 0, "{choices}");
            assert_eq!(t.face(61_000).map(|f| f.x), Some(1000.0));
        }
        // The same with the button: to the next one and round again.
        let mut t = target();
        t.found(0, &faces(1130.0), 1130.0, 300.0);
        t.found(260, &faces(1000.0), 960.0, 540.0);
        for _ in 0..3 {
            assert!(t.next(260));
        }
        looked_at(&mut t, 520, &faces(1000.0), held);
        assert!(t.knows_them());
    }

    /// Fifth review: the camera was turned before the first clear look, and the next singer stood where
    /// the chosen one had been. They were learnt as the chosen one.
    #[test]
    fn before_the_first_look_whoever_may_be_another_one_is_not_learnt() {
        let there = [face(1000.0, 300.0)];
        // The other one is seen for a moment, or until the track of the chosen one has ended.
        for others in [1, 3, 40] {
            let mut t = target();
            t.found(0, &there, 960.0, 540.0);
            let mut now = 0;
            for _ in 0..others {
                now += 260;
                t.found(now, &[face(1600.0, 300.0)], 960.0, 540.0);
            }
            looked_at(&mut t, now + 260, &there, |_| 1);
            assert!(!t.knows_them(), "{others}: the next one is learnt");
            // A press is a new choice, and so is switching on.
            t.forget_face();
            looked_at(&mut t, now + 61_000, &there, |_| 1);
            assert!(t.knows_them(), "{others}: nobody is learnt after a choice");
        }
    }

    /// Sixth review: the speaker looked down and was missed once, while the face of a singer was found far
    /// away. Then both are seen, and the speaker was never learnt.
    #[test]
    fn who_is_back_while_the_new_one_is_seen_elsewhere_is_learnt() {
        let (me, singer) = (face(1000.0, 300.0), face(300.0, 330.0));
        for missed in [1, 3] {
            let mut t = target();
            t.found(0, &[me], 960.0, 540.0);
            for i in 1..=missed {
                t.found(i * 260, &[singer], 960.0, 540.0);
            }
            // The singer is not found every time either.
            let back = (missed + 1) * 260;
            t.found(back, &[me], 960.0, 540.0);
            looked_at(&mut t, back + 260, &[me, singer], |f| {
                usize::from(f.x < 900.0)
            });
            assert!(t.knows_them(), "{missed}");
            assert_eq!(t.face(back + 60_000).map(|f| f.x), Some(1000.0));
        }
    }

    /// Sixth review: the chosen one is not found, and somebody is found a little aside with a third one
    /// beside. They were learnt as the chosen one.
    #[test]
    fn whoever_is_found_aside_with_a_third_one_beside_is_not_learnt() {
        for (aside, third) in [(1120.0, 1400.0), (1150.0, 1420.0), (1240.0, 1540.0)] {
            let mut t = target();
            let faces = |x: f64| [face(x, 300.0), face(third, 300.0)];
            t.found(0, &faces(1000.0), 1000.0, 300.0);
            looked_at(&mut t, 260, &faces(aside), |f| {
                1 + usize::from(f.x == third)
            });
            assert!(!t.knows_them(), "{aside} {third}");
        }
    }

    /// The operator is told after ten seconds in which the held one was seen, and not after a choice.
    #[test]
    fn who_is_not_known_for_long_is_told() {
        let there = [face(1000.0, 300.0)];
        let mut t = target();
        for i in 0..202 {
            let now = i * 260;
            // Half of the time nobody is seen, and that does not count.
            let faces = if i / 2 % 2 == 0 { &there[..] } else { &[] };
            t.found(now, faces, 960.0, 540.0);
            assert!(!t.is_unknown() || now >= 20_000, "{now}");
        }
        assert!(t.is_unknown());
        assert!(!t.next(52_300));
        assert!(!t.is_unknown(), "chosen anew");
        looked_at(&mut t, 52_520, &there, |_| 0);
        assert!(t.knows_them() && !t.is_unknown());
    }

    /// Nobody else is there to go on to, so the press chooses the one who is held.
    #[test]
    fn a_press_ends_the_doubt_about_somebody_alone() {
        let there = [face(1000.0, 300.0)];
        let mut t = target();
        t.found(0, &there, 960.0, 540.0);
        t.found(260, &[face(1600.0, 300.0)], 960.0, 540.0);
        looked_at(&mut t, 520, &there, |_| 0);
        assert!(!t.knows_them());
        assert!(!t.next(60_300));
        looked_at(&mut t, 60_520, &there, |_| 0);
        assert!(t.knows_them());
        // Somebody who is known stays known.
        assert!(!t.next(120_300));
        assert!(t.knows_them());
    }

    /// The camera is turned while the first look at the chosen one is under way. Its picture was from
    /// before, so it is learnt, and tells that the one at the place is somebody else.
    #[test]
    fn a_first_look_from_before_the_doubt_ends_it() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(0).unwrap();
        t.asked(id);
        t.found(260, &[face(1600.0, 300.0)], 960.0, 540.0);
        t.found(520, &[face(1000.0, 300.0)], 960.0, 540.0);
        t.told(530, id, Some(portrait(0)));
        assert!(t.knows_them());
        let both = [face(1000.0, 300.0), face(1600.0, 300.0)];
        looked_at(&mut t, 780, &both, |f| usize::from(f.x < 1300.0));
        assert_eq!(t.face(60_600).map(|f| f.x), Some(1600.0));
    }

    /// Two who stand close and cannot be told apart, and then one of them goes.
    #[test]
    fn before_the_first_look_whoever_of_two_stays_is_not_learnt() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0), face(1240.0, 300.0)], 960.0, 540.0);
        t.found(260, &[face(1120.0, 300.0)], 960.0, 540.0);
        looked_at(&mut t, 5000, &[face(1120.0, 300.0)], |_| 1);
        assert!(!t.knows_them());
    }

    /// Fourth review: only a turned look is known, and somebody else stands there without a jump. Their
    /// look replaced it, and they were followed for good.
    #[test]
    fn a_turned_look_is_not_replaced_by_an_unlike_one() {
        let mut t = target();
        let first = Portrait {
            good: false,
            turned: true,
            ..portrait(0)
        };
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let (id, _) = t.wants(0).unwrap();
        t.told(300, id, Some(first));
        for now in (260..20_000).step_by(260) {
            t.found(now, &[face(1060.0, 300.0)], 960.0, 540.0);
            if let Some((id, _)) = t.wants(now) {
                t.told(now + 100, id, Some(portrait(1)));
            }
            assert!(
                now < 3000 || !t.is_found(),
                "{now}: somebody else is followed"
            );
        }
    }

    #[test]
    fn a_missed_detection_keeps_the_face_for_a_while() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        t.found(200, &[], 960.0, 540.0);
        assert!(t.region(500).is_some());
        assert_eq!(t.region(501), None);
    }

    #[test]
    fn only_the_operator_takes_another_person_when_the_first_is_gone() {
        let mut t = target();
        t.found(0, &[face(400.0, 300.0)], 400.0, 300.0);
        t.found(200, &[face(1500.0, 300.0)], 400.0, 300.0);
        assert_eq!(middle(&t, 200), Some((400, 300)));
        t.found(600, &[face(1500.0, 300.0)], 400.0, 300.0);
        assert_eq!(middle(&t, 600), None);
        for now in (800..60_000).step_by(200) {
            t.found(now, &[face(1500.0, 300.0)], 400.0, 300.0);
            assert_eq!(middle(&t, now), None, "{now}");
        }
        assert!(t.next(60_000));
        assert_eq!(middle(&t, 60_000), Some((1500, 300)));
    }

    #[test]
    fn the_next_face_is_the_one_on_the_right_and_then_the_first() {
        let mut t = target();
        let all = [face(1500.0, 300.0), face(300.0, 500.0), face(900.0, 300.0)];
        t.found(0, &all, 960.0, 540.0);
        assert_eq!(t.faces(0), (&[all[1], all[2], all[0]][..], Some(1)));
        for (i, x) in [(2, 1500), (0, 300), (1, 900)] {
            assert!(t.next(100));
            assert_eq!(t.faces(100).1, Some(i));
            assert_eq!(middle(&t, 100).unwrap().0, x);
        }
        // It stays with the picked one, although another one is nearer to the wish.
        assert!(t.next(100));
        t.found(300, &all, 960.0, 540.0);
        assert_eq!(
            (t.faces(300).1, middle(&t, 300)),
            (Some(2), Some((1500, 300)))
        );
    }

    #[test]
    fn a_picked_face_that_is_gone_is_waited_for() {
        let mut t = target();
        let (left, right) = (face(900.0, 300.0), face(1500.0, 300.0));
        t.found(0, &[left, right], 960.0, 540.0);
        assert!(t.next(0));
        t.found(200, &[left], 960.0, 540.0);
        assert_eq!(t.faces(200), (&[left][..], None));
        t.found(3001, &[left], 960.0, 540.0);
        assert_eq!(t.faces(3001).1, None);
        t.found(6000, &[left, right], 960.0, 540.0);
        assert_eq!(t.faces(6000).1, Some(1));
    }

    #[test]
    fn a_neighbour_does_not_take_over_when_the_picked_face_is_missed_once() {
        for apart in [220.0, 260.0, 290.0] {
            let mut t = target();
            let (left, right) = (face(900.0, 300.0), face(900.0 + apart, 300.0));
            t.found(0, &[left, right], 900.0, 300.0);
            assert!(t.next(0));
            t.found(200, &[left], 960.0, 540.0);
            t.found(400, &[left], 960.0, 540.0);
            assert_eq!(t.faces(400).1, None, "{apart}");
            t.found(600, &[left, right], 960.0, 540.0);
            assert_eq!(t.faces(600).1, Some(1), "{apart}");
        }
    }

    #[test]
    fn after_a_long_turn_nobody_else_is_taken_at_once() {
        let mut t = target();
        t.found(0, &[face(1500.0, 300.0)], 1500.0, 300.0);
        for i in 1..40 {
            t.turned(i * 260, face(1500.0 - 20.0 * i as f64, 300.0));
            t.found_with(i * 260, &[], (960.0, 540.0), None);
        }
        // The body is lost at 720. Somebody else looks at the camera in the middle.
        let now = 40 * 260;
        t.found(now, &[face(1300.0, 300.0)], 960.0, 540.0);
        assert_eq!(t.region(now), None);
        t.found(
            now + 260,
            &[face(700.0, 300.0), face(1300.0, 300.0)],
            960.0,
            540.0,
        );
        assert_eq!(middle(&t, now + 260), Some((700, 300)));
    }

    #[test]
    fn a_lost_face_is_left_for_the_next_one_at_once() {
        let mut t = target();
        t.found(0, &[face(900.0, 300.0)], 960.0, 540.0);
        t.found(
            200,
            &[face(300.0, 300.0), face(1500.0, 300.0)],
            960.0,
            540.0,
        );
        assert_eq!(t.faces(200).1, None);
        assert!(t.next(200));
        assert_eq!(middle(&t, 200), Some((1500, 300)));
    }

    #[test]
    fn without_another_face_nothing_happens() {
        let mut t = target();
        assert!(!t.next(0));
        t.found(0, &[face(900.0, 300.0)], 960.0, 540.0);
        assert!(!t.next(100));
        assert_eq!(middle(&t, 100), Some((900, 300)));
        // An old list is worth nothing.
        t.found(
            200,
            &[face(900.0, 300.0), face(1500.0, 300.0)],
            960.0,
            540.0,
        );
        assert!(!t.next(701));
        assert_eq!(t.faces(701), (&[][..], None));
    }

    #[test]
    fn the_size_follows_slowly() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let big = Face {
            width: 300.0,
            ..face(1000.0, 300.0)
        };
        t.found(200, &[big], 960.0, 540.0);
        assert_eq!(t.region(200).unwrap().width, 165);
    }

    #[test]
    fn the_size_follows_as_slowly_when_the_body_is_known() {
        // cam5, 27.12.2026, 11:26:53: one look at 144 instead of 184 pixels.
        let mut t = target();
        let usual = face(1000.0, 300.0);
        t.found_with(0, &[usual], (960.0, 540.0), Some(usual));
        let odd = Face {
            width: 156.0,
            x: 1100.0,
            ..usual
        };
        t.found_with(260, &[odd], (960.0, 540.0), Some(odd));
        let seen = t.face(260).unwrap();
        assert_eq!((seen.x, seen.width.round()), (1100.0, 185.0));
        assert_eq!(t.faces(260).1, Some(0));
        // After a long time away the old size says nothing.
        t.found_with(4000, &[odd], (960.0, 540.0), Some(odd));
        assert_eq!(t.face(4000).unwrap().width, 156.0);
    }

    #[test]
    fn a_face_at_the_edge_gives_a_region_inside_the_picture() {
        let mut t = target();
        t.found(0, &[face(20.0, 1060.0)], 0.0, 0.0);
        let r = t.region(0).unwrap();
        assert_eq!((r.x, r.x + r.width), (0, 90));
        assert_eq!((r.y, r.y + r.height), (969, 1080));
    }

    #[test]
    fn the_shared_part_is_right() {
        let a = face(100.0, 100.0);
        assert!((a.shared(&a) - 1.0).abs() < 1e-12);
        assert_eq!(a.shared(&face(400.0, 100.0)), 0.0);
        assert!((a.shared(&face(200.0, 100.0)) - 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn somebody_who_walks_past_in_front_is_not_taken() {
        let mut t = target();
        t.found(0, &[face(1000.0, 300.0)], 960.0, 540.0);
        let near = Face {
            width: 420.0,
            height: 560.0,
            ..face(1050.0, 320.0)
        };
        // Beside the person, then in front of them, then gone.
        t.found(200, &[near, face(1000.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&t, 200), Some((1000, 300)));
        for now in (400..2600).step_by(200) {
            t.found(now, &[near], 960.0, 540.0);
        }
        assert_eq!(middle(&t, 2400), None);
        t.found(2600, &[face(1010.0, 300.0)], 960.0, 540.0);
        assert_eq!(middle(&t, 2600), Some((1010, 300)));
    }
}
