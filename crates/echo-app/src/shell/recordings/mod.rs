//! The recordings panel of the chat window: list, stereo player, transcript, summary and spec.

mod backend;
pub(super) use backend::transcript_of;
#[cfg(test)]
pub(super) use backend::make_with;
pub mod calls;
mod detail;
mod edit;
mod frame;
mod icons;
mod menu;
mod options;
pub(super) mod sample;
mod state;
#[cfg(test)]
mod tests;
mod transcript;

pub use backend::{EngineBackend, SummaryHub, CHANGES};
pub use sample::render;
pub use state::{Painted, RecordingsPage};

use state::{Confirm, Do, Menu, Tab};
