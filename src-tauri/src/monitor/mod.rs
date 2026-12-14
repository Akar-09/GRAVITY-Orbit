#![forbid(unsafe_code)]

pub mod coordinator;
pub mod engine;

pub use crate::domain::monitoring::WindowCloseAction;
pub use coordinator::MonitorCoordinator;
pub use engine::{
    build_status_and_tray_state, run_sampling_pass, SampleSource, SamplingPassContext,
    SamplingPassOutcome,
};
