//! Windows side of the clipboard history and the shelf: listening, the encrypted store, pasting.
//! What is kept and for how long is decided in `echo_core::clip`. Only counts may be logged.

pub mod drag;
pub mod drop;
pub mod formats;
pub mod listen;
pub mod paste;
pub mod service;
pub mod store;

pub use formats::{Content, Payload, Rich};
pub use service::{spots, Lists, Reply, Service, Spot, Which};
