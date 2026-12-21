//! The camera's focus peaking button as the autofocus switch (owner, 20.12.2026): the cameraman
//! switches peaking off when done focusing by hand, and autofocus takes over.

use crate::api::Service;
use rig_service::PowerState;
use std::convert::Infallible;
use std::time::Duration;

const READ_EVERY: Duration = Duration::from_millis(500);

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

/// Follow the button for good, on a thread of its own. `peaking` reads whether any display of the
/// camera shows peaking.
pub fn watch(service: &Service, mut peaking: impl FnMut() -> Option<bool>) -> Infallible {
    let mut button = Button::default();
    loop {
        if let Some(state) = button.read(peaking())
            && let Err(e) = service.switch(state, "camera peaking button")
        {
            tracing::error!(e, "the camera button did not switch autofocus");
        }
        std::thread::sleep(READ_EVERY);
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
