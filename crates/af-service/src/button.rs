//! The camera's focus peaking button as the autofocus switch (owner, 20.12.2026): the cameraman
//! switches peaking off when done focusing by hand, and autofocus takes over. HFR picks the next
//! person. A Pocket 6K does not tell its peaking, so there HFR does both (owner, 23.12.2026), and HFR
//! off always means autofocus off (owner, 30.12.2026).

use crate::api::Service;
use crate::relay::{Assist, Relay};
use crate::tap::FocalLength;
use af_api::config::Lens;
use rig_service::PowerState;
use std::convert::Infallible;
use std::time::{Duration, Instant};

const READ_EVERY: Duration = Duration::from_millis(500);
/// Pressed twice between two readings is not noticed.
const READ_HFR_EVERY: Duration = Duration::from_millis(200);

/// Turns readings of the peaking state into switches. Only a change counts, so the switch on the
/// web page keeps working.
#[derive(Debug, Default)]
pub struct Button {
    last: Option<bool>,
}

impl Button {
    /// Take one reading, `None` when it failed. A failed reading changes nothing: it must never
    /// look like peaking switched off.
    pub fn read(&mut self, peaking: Option<bool>) -> Option<PowerState> {
        let peaking = peaking?;
        let before = self.last.replace(peaking)?;
        match (before, peaking) {
            (true, false) => Some(PowerState::On),
            (false, true) => Some(PowerState::Off),
            _ => None,
        }
    }
}

/// The HFR button switches off-speed recording. Only that it was pressed counts.
#[derive(Debug, Default)]
pub struct Presses {
    last: Option<bool>,
    failed: u32,
}

/// After so many failed readings (2 s) a change says nothing about when it was pressed.
const TOO_OLD: u32 = 4;

impl Presses {
    /// Take one reading, `None` when it failed. Returns whether the button was pressed since the
    /// last one.
    pub fn read(&mut self, off_speed: Option<bool>) -> bool {
        let Some(new) = off_speed else {
            self.failed += 1;
            if self.failed >= TOO_OLD {
                *self = Self::default();
            }
            return false;
        };
        self.failed = 0;
        self.last.replace(new).is_some_and(|old| old != new)
    }
}

/// Without a reading for longer than this, a press may be from any time.
const LONG_SILENCE: Duration = Duration::from_secs(2);
/// Pressed again within this time means the next person.
const TWICE: Duration = Duration::from_secs(2);

/// What the buttons of the camera do. Its peaking switches autofocus, and HFR goes on to the next
/// person. A camera that hides its displays (Pocket 6K) has only HFR for both.
#[derive(Debug, Default)]
pub struct Buttons {
    only_hfr: bool,
    switch: Button,
    presses: Presses,
    /// HFR at the last reading, where it is the switch.
    hfr: Option<bool>,
    /// Since when no reading came.
    silent: Option<Instant>,
    /// When HFR was switched off while autofocus was on.
    pressed: Option<Instant>,
}

impl Buttons {
    /// Take one reading of the camera, `None` when it failed.
    pub fn read(&mut self, service: &Service, camera: Option<&Assist>, now: Instant) {
        let Some(camera) = camera else {
            self.presses.read(None);
            self.silent.get_or_insert(now);
            return;
        };
        let silent = self.silent.take();
        let long = silent.is_some_and(|at| now.saturating_duration_since(at) > LONG_SILENCE);
        if camera.no_displays != self.only_hfr {
            // The switch is another button now, and its state is no press.
            *self = Self {
                only_hfr: camera.no_displays,
                ..Self::default()
            };
        }
        service.hfr_switches(self.only_hfr);
        if self.only_hfr {
            self.read_hfr(service, camera.off_speed, now, long);
            return;
        }
        // Off, the cameraman focuses by hand and picks nobody.
        if self.presses.read(camera.off_speed) && service.is_on() {
            service.faces().press();
        }
        if let Some(state) = self.switch.read(camera.peaking) {
            switch(service, state, "camera peaking button");
        }
    }

    /// HFR off means autofocus off, whoever switched it on and whenever HFR was pressed (owner,
    /// 30.12.2026, #5). Going on switches on, but on alone promises nothing: the page may have
    /// switched off since. Off and on at once is the next person.
    fn read_hfr(&mut self, service: &Service, off_speed: Option<bool>, now: Instant, long: bool) {
        let Some(hfr) = off_speed else {
            return;
        };
        let before = self.hfr.replace(hfr);
        let changed = before.is_some_and(|before| before != hfr);
        if changed {
            // Switched off and on, it has to know who was followed.
            service.watch_faces();
        }
        if !hfr {
            if service.is_on() {
                // After a long silence nobody knows when it was pressed.
                self.pressed = (changed && !long).then_some(now);
                let why = if changed {
                    "camera HFR button"
                } else {
                    "HFR is off on the camera"
                };
                switch(service, PowerState::Off, why);
            }
            return;
        }
        if !changed {
            return;
        }
        let pressed = self.pressed.take();
        if pressed.is_some_and(|at| now.saturating_duration_since(at) <= TWICE) {
            if switch(service, PowerState::On, "camera HFR button, twice") {
                service.faces().press();
            }
        } else {
            switch(service, PowerState::On, "camera HFR button");
        }
    }
}

fn switch(service: &Service, state: PowerState, button: &str) -> bool {
    let switched = service.switch(state, button);
    if let Err(e) = &switched {
        tracing::error!(e, "the camera button did not switch autofocus");
    }
    switched.is_ok()
}

/// Follow the buttons for good, on a thread of its own, and read the focal length with them.
pub fn watch(service: &Service, relay: &Relay, focal_length: &FocalLength) -> Infallible {
    let mut buttons = Buttons::default();
    let mut changed = Changed::default();
    loop {
        let read = relay.assist();
        let problem = match &read {
            Ok(camera) => {
                focal_length.set(camera.focal_length);
                if let Some(lens) =
                    changed.read(service.lens(), camera.focal_length, Instant::now())
                {
                    service.set_lens(lens);
                }
                camera.problem().map(str::to_owned)
            }
            Err(e) => Some(e.clone()),
        };
        service.note("camera", problem);
        buttons.read(service, read.as_ref().ok(), Instant::now());
        let only_hfr = read.is_ok_and(|camera| camera.no_displays);
        std::thread::sleep(if only_hfr { READ_HFR_EVERY } else { READ_EVERY });
    }
}

/// Sees which lens is on the camera: two of them are changed between the cameras (#29).
#[derive(Debug, Default)]
pub struct Changed {
    /// The other lens that the focal length tells, since when, and when it was told last.
    other: Option<(Lens, Instant, Instant)>,
}

/// It has to be told for so long, without a longer break than this.
const LENS_SURE: Duration = Duration::from_secs(1);
const LENS_BREAK: Duration = Duration::from_secs(2);

impl Changed {
    /// Take one reading of the focal length. `set` is the lens that autofocus counts with. Returns
    /// another one when it is sure.
    pub fn read(&mut self, set: Lens, focal_length: Option<f64>, now: Instant) -> Option<Lens> {
        let lens = set.at(focal_length?);
        if lens == set {
            self.other = None;
            return None;
        }
        let since = match self.other {
            Some((other, since, last)) if other == lens && now - last <= LENS_BREAK => since,
            _ => now,
        };
        self.other = Some((lens, since, now));
        (now - since >= LENS_SURE).then_some(lens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig_service::PowerState::{Off, On};

    fn switches(readings: &[Option<bool>]) -> Vec<Option<PowerState>> {
        let mut button = Button::default();
        readings.iter().map(|&r| button.read(r)).collect()
    }

    #[test]
    fn peaking_off_switches_on_and_peaking_on_switches_off() {
        assert_eq!(
            switches(&[Some(true), Some(true), Some(false), Some(false), Some(true)]),
            [None, None, Some(On), None, Some(Off)]
        );
    }

    #[test]
    fn a_changed_lens_is_seen_after_a_second() {
        let (wide, long) = (Lens::Canon16To35, Lens::Canon24To105);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut changed = Changed::default();
        assert_eq!(changed.read(long, Some(16.0), at(0)), None);
        assert_eq!(changed.read(long, Some(17.0), at(500)), None);
        // A reading that failed says nothing.
        assert_eq!(changed.read(long, None, at(800)), None);
        assert_eq!(changed.read(long, Some(16.0), at(1000)), Some(wide));
        assert_eq!(changed.read(wide, Some(16.0), at(1500)), None);
    }

    #[test]
    fn one_odd_focal_length_is_no_other_lens() {
        let long = Lens::Canon24To105;
        let start = Instant::now();
        let mut changed = Changed::default();
        for (i, mm) in [50.0, 1.0, 50.0, 50.0, 1.0, 50.0].into_iter().enumerate() {
            let now = start + Duration::from_millis(600 * i as u64);
            assert_eq!(changed.read(long, Some(mm), now), None);
        }
        // Nor one before a long silence and one after it: the camera was switched off.
        assert_eq!(
            changed.read(long, Some(16.0), start + READ_EVERY * 20),
            None
        );
        assert_eq!(
            changed.read(long, Some(16.0), start + READ_EVERY * 90),
            None
        );
    }

    #[test]
    fn every_change_of_off_speed_is_one_press() {
        let mut presses = Presses::default();
        let pressed = [
            None,
            Some(true),
            Some(true),
            Some(false),
            None,
            Some(false),
            Some(true),
        ]
        .map(|r| presses.read(r));
        assert_eq!(pressed, [false, false, false, true, false, false, true]);
    }

    #[test]
    fn a_press_from_long_ago_is_not_made_up_for() {
        let mut presses = Presses::default();
        presses.read(Some(false));
        for _ in 0..5 {
            assert!(!presses.read(None));
        }
        assert!(!presses.read(Some(true)));
        assert!(presses.read(Some(false)));
    }

    #[test]
    fn the_first_reading_switches_nothing() {
        assert_eq!(switches(&[Some(false)]), [None]);
        assert_eq!(switches(&[None, Some(true)]), [None, None]);
    }

    #[test]
    fn a_failed_reading_switches_nothing_and_hides_nothing() {
        assert_eq!(
            switches(&[Some(true), None, Some(true), None, Some(false)]),
            [None, None, None, None, Some(On)]
        );
    }
}
