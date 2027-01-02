//! The native chat window and its streaming answers.

pub(crate) mod brain;
#[cfg(test)]
mod brain_tests;
mod capture;
mod card;
pub(crate) mod conversation;
mod documents;
pub mod drawer;
mod feed;
mod feeds;
mod history;
pub(crate) mod hub;
mod hub_layers;
mod icons;
pub(crate) mod measure;
pub(in crate::shell) mod models;
mod news;
pub(crate) mod provider;
pub(crate) mod screen_tab;
pub(crate) mod storage;
pub(crate) mod style;
mod tabs;
mod top;
pub mod view;
mod window;

pub use brain::one_shot_client;
pub use measure::{MeasureCanvas, Widths};
pub use provider::{system_factory, Factory};
pub use style::chat_theme;
pub use window::Chat;

/// The offline provider, for tests of other windows.
#[cfg(test)]
pub fn fake_provider(chunks: Vec<String>, delay: std::time::Duration) -> provider::fake::FakeProvider {
    provider::fake::FakeProvider { chunks, delay, fail: None }
}
