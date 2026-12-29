//! Real services as tests (issue #31). A [`clip`] is a piece of a recording with the list of who is
//! where, made by looking at the pictures. [`pictures`] plays its pictures through the real eye;
//! they show people and stay on our machine. [`numbers`] plays what was taken out of them: places,
//! sizes and how much a face is like the held one. [`judge`] says who had the square.
//!
//! A recorded picture does not get sharper when the lens moves, so this says nothing about the
//! lens: for that there are the simulated ones in af-service. [`trace`] makes a course of the
//! sharpness for those out of what the service recorded (`GET /api/recording`).

pub mod clip;
pub mod judge;
pub mod numbers;
pub mod pictures;
pub mod trace;

/// Every fourth picture of a recording with 30 a second.
pub const PICTURES_PER_SECOND: f64 = 7.5;

/// The time of picture `i` for the program, in milliseconds. It never starts at 0.
pub fn time(i: usize) -> u64 {
    10_000 + (i as f64 / PICTURES_PER_SECOND * 1000.0) as u64
}
