//! Who sees this camera, told by vswitcher (zbynekdrlik/autofocus#16).

use crate::api::Service;
use af_core::controller::OnAir;
use std::convert::Infallible;
use std::sync::Arc;

/// What is known about it, for the engine and the status.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub on_air: OnAir,
    /// The name of the strih, once it was heard.
    pub strih: Option<String>,
    /// vswitcher is not there, or was switched off on purpose.
    pub off: bool,
    /// Why a strih that was heard before is silent.
    pub problem: Option<String>,
}

/// Follow vswitcher at `base`, for as long as the service runs.
pub async fn follow(_service: Arc<Service>, _base: &str) -> Infallible {
    std::future::pending().await
}
