//! Looks closely at faces on a thread of its own: one look takes a third of a second on an N100, and
//! the engine must not wait that long for a picture. Like the whole service it only gets the time
//! that the capture leaves.

use af_core::memory::Portrait;
use af_face::known::{Cut, Recogniser};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread;

/// The number of a face, and what it looks like, if that could be told.
type Answer = (u32, Option<Portrait>);

/// Dropped, the thread ends and its 100 MB are free.
pub struct Asker {
    faces: SyncSender<(u32, Cut)>,
    answers: Receiver<Answer>,
    busy: bool,
}

impl Asker {
    pub fn new() -> Result<Self, String> {
        let (faces, asked) = sync_channel::<(u32, Cut)>(1);
        let (told, answers) = sync_channel(1);
        thread::Builder::new()
            .name("recogniser".into())
            .spawn(move || {
                let recogniser = match Recogniser::new() {
                    Ok(recogniser) => recogniser,
                    Err(why) => {
                        tracing::error!(why, "nobody can be known by the face");
                        return;
                    }
                };
                for (id, cut) in asked {
                    let portrait = recogniser
                        .look(&cut)
                        .inspect_err(|why| tracing::warn!(why, "a face was not looked at"));
                    if told.send((id, portrait.ok())).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("the thread of the recogniser: {e}"))?;
        Ok(Self {
            faces,
            answers,
            busy: false,
        })
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Look at this face. Only when it is not busy.
    pub fn ask(&mut self, id: u32, cut: Cut) {
        // Without the thread it stays busy for ever: nobody is known, and the log says why.
        self.busy = true;
        let _ = self.faces.try_send((id, cut));
    }

    /// The answer, once it is there.
    pub fn answer(&mut self) -> Option<Answer> {
        match self.answers.try_recv() {
            Ok(answer) => {
                self.busy = false;
                Some(answer)
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
        }
    }
}
