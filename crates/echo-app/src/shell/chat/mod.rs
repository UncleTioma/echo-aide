//! The native chat window and its streaming answers.

pub(crate) mod brain;
mod capture;
mod documents;
pub mod drawer;
mod history;
mod icons;
pub(in crate::shell) mod models;
mod news;
pub(crate) mod screen_tab;
mod tabs;
#[cfg(test)]
mod brain_tests;
pub(crate) mod conversation;
pub(crate) mod measure;
pub(crate) mod provider;
pub(crate) mod storage;
pub mod view;
mod card;
mod feed;
mod feeds;
pub(crate) mod style;
mod top;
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
