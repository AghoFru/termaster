//! Speculative input prediction: render the likely next states ahead of time and present
//! the matching frame when the real input arrives. See docs/input-prediction.md.

pub mod bench;
pub mod cache;
pub mod clock;
pub mod keys;
pub mod metrics;
pub mod plain;
pub mod plan;
pub mod pool;
pub mod predictor;
pub mod present;
pub mod render;
pub mod rng;
pub mod spec;
pub mod state;
pub mod trace;
pub mod workload;
