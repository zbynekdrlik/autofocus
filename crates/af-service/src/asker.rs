//! Looks closely at faces on a thread of its own: one look takes a third of a second on an N100, and
//! the engine must not wait that long for a picture. Like the whole service it only gets the time
//! that the capture leaves.

use af_core::memory::Portrait;
use af_face::known::{Cut, Recogniser};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// A look that is not back after this time is a fault: also on a busy box it takes a few seconds.
const HANGS: Duration = Duration::from_secs(20);

/// Held by the thread that has a recogniser: two of them do not fit into the memory. After off and on
/// again during a look the new thread waits until the old one has ended.
static ONLY_ONE: Mutex<()> = Mutex::new(());

/// What came of a look.
pub struct Answer {
    /// The number of the face.
    pub id: u32,
    /// What it looks like, if that could be told.
    pub portrait: Option<Portrait>,
    pub took: Duration,
}

/// Dropped, the thread ends and its 100 MB are free.
pub struct Asker {
    faces: SyncSender<(u32, Cut)>,
    answers: Receiver<Answer>,
    /// Since when it looks at a face.
    busy: Option<Instant>,
    dead: bool,
}

impl Asker {
    pub fn new() -> Result<Self, String> {
        Self::with(|| {
            let recogniser = Recogniser::new()?;
            Ok(move |cut: &Cut| recogniser.look(cut))
        })
    }

    /// `make` runs on the thread.
    fn with<L>(make: impl FnOnce() -> Result<L, String> + Send + 'static) -> Result<Self, String>
    where
        L: FnMut(&Cut) -> Result<Portrait, String>,
    {
        let (faces, asked) = sync_channel::<(u32, Cut)>(1);
        let (told, answers) = sync_channel(1);
        thread::Builder::new()
            .name("recogniser".into())
            .spawn(move || {
                // Let go after the recogniser, which is made later.
                let _only = ONLY_ONE.lock().unwrap_or_else(PoisonError::into_inner);
                let mut look = match make() {
                    Ok(look) => look,
                    Err(why) => {
                        tracing::error!(why, "nobody can be known by the face");
                        return;
                    }
                };
                for (id, cut) in asked {
                    let began = Instant::now();
                    let portrait = look(&cut)
                        .inspect_err(|why| tracing::warn!(why, "a face was not looked at"))
                        .ok();
                    let answer = Answer {
                        id,
                        portrait,
                        took: began.elapsed(),
                    };
                    if told.send(answer).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("the thread of the recogniser: {e}"))?;
        Ok(Self {
            faces,
            answers,
            busy: None,
            dead: false,
        })
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// The thread has ended, so there will be no answer any more.
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// A look does not come back.
    pub fn hangs(&self) -> bool {
        self.busy.is_some_and(|since| since.elapsed() > HANGS)
    }

    /// Look at this face. Only when it is not busy.
    pub fn ask(&mut self, id: u32, cut: Cut) {
        self.busy = Some(Instant::now());
        self.dead |= self.faces.try_send((id, cut)).is_err();
    }

    /// The answer, once it is there.
    pub fn answer(&mut self) -> Option<Answer> {
        match self.answers.try_recv() {
            Ok(answer) => {
                self.busy = None;
                Some(answer)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.dead = true;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::target::Face;
    use af_face::Found;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

    fn cut() -> Cut {
        let face = Face {
            x: 500.0,
            y: 500.0,
            width: 100.0,
            height: 120.0,
        };
        let points = [
            [480.0, 480.0],
            [520.0, 480.0],
            [500.0, 500.0],
            [485.0, 520.0],
            [515.0, 520.0],
        ];
        let found = Found {
            face,
            score: 0.9,
            points,
        };
        Cut::new(found, 1920, 1080).unwrap()
    }

    /// Ask until there is an answer or the thread is dead.
    fn wait(asker: &mut Asker) -> Option<Answer> {
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(10) {
            let answer = asker.answer();
            if answer.is_some() || asker.is_dead() {
                return answer;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("neither an answer nor dead");
    }

    #[test]
    fn a_thread_that_could_not_start_is_dead() {
        type Look = fn(&Cut) -> Result<Portrait, String>;
        let mut asker = Asker::with(|| Err::<Look, _>("no memory".to_owned())).unwrap();
        assert!(wait(&mut asker).is_none() && asker.is_dead());
    }

    #[test]
    fn a_look_that_breaks_the_thread_is_noticed_and_a_failed_one_is_an_answer() {
        let mut looks = 0;
        let look = move |_: &Cut| {
            looks += 1;
            assert!(looks < 2, "it breaks");
            Err("not this one".to_owned())
        };
        let mut asker = Asker::with(move || Ok(look)).unwrap();
        asker.ask(7, cut());
        assert!(asker.is_busy() && !asker.hangs());
        let answer = wait(&mut asker).unwrap();
        assert!(answer.id == 7 && answer.portrait.is_none() && !asker.is_busy());
        asker.ask(8, cut());
        assert!(wait(&mut asker).is_none() && asker.is_dead());
    }

    /// Fourth review: off and on again during a look. The old recogniser was still there when the new
    /// one was loaded, 194 MB together.
    #[test]
    fn only_one_recogniser_is_loaded_at_a_time() {
        static LOADED: AtomicU32 = AtomicU32::new(0);
        static MOST: AtomicU32 = AtomicU32::new(0);
        struct Weights;
        impl Drop for Weights {
            fn drop(&mut self) {
                LOADED.fetch_sub(1, SeqCst);
            }
        }
        let make = || {
            MOST.fetch_max(LOADED.fetch_add(1, SeqCst) + 1, SeqCst);
            let weights = Weights;
            Ok(move |_: &Cut| {
                let _used = &weights;
                thread::sleep(Duration::from_millis(100));
                Err("no face".to_owned())
            })
        };
        let mut first = Asker::with(make).unwrap();
        first.ask(1, cut());
        thread::sleep(Duration::from_millis(30));
        drop(first);
        let mut second = Asker::with(make).unwrap();
        second.ask(2, cut());
        assert_eq!(wait(&mut second).map(|answer| answer.id), Some(2));
        assert_eq!(MOST.load(SeqCst), 1);
    }
}
