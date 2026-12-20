//! The autofocus service: [`engine`] joins the controller with the lens, [`relay`] reaches the lens
//! through the shading relay, [`runner`] feeds it with frames, [`store`] keeps the settings, [`api`] is the HTTP side.

pub mod api;
pub mod engine;
pub mod relay;
pub mod runner;
pub mod store;
