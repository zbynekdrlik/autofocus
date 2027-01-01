//! Autofocus logic without input or output.
//!
//! [`sharpness`] measures one region of a luma frame, [`peak`] finds the best focus position from
//! three measurements, [`controller`] decides when to move the lens and where, [`target`] keeps
//! the region on one face, [`body`] knows which body belongs to it, [`budget`] how much time there is
//! for all of this, [`across`] how fast a face goes sideways.

pub mod across;
pub mod body;
pub mod budget;
pub mod controller;
pub mod guide;
pub mod lens;
pub mod memory;
pub mod peak;
pub mod sharpness;
pub mod target;
