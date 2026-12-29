//! The autofocus service: [`engine`] joins the controller with the lens, [`relay`] reaches the lens
//! through the shading relay, [`eye`] measures the face in a picture, [`who`] decides whose,
//! [`asker`] looks closely at faces on a thread of its own,
//! [`runner`] feeds the engine with frames, [`tap`] is where the frames come from,
//! [`recorder`] keeps the last half hour as numbers, [`store`] keeps the settings, [`button`] follows the camera's
//! buttons, [`faces`] shows the found faces,
//! [`load`] counts the processor time, [`tally`] knows from vswitcher who sees this camera,
//! [`companion`] the scene and [`fohmixer`] the microphones, for what goes on in the [`hall`],
//! [`web`] is their client,
//! [`panels`] draws the cameraman's panels, [`api`] is the HTTP side.

pub mod api;
pub mod asker;
pub mod button;
pub mod companion;
pub mod engine;
pub mod eye;
pub mod faces;
pub mod fohmixer;
pub mod hall;
pub mod load;
pub mod meter;
pub mod panels;
pub mod pilot;
pub mod recorder;
pub mod relay;
pub mod runner;
pub mod store;
pub mod tally;
pub mod tap;
pub mod web;
pub mod who;
