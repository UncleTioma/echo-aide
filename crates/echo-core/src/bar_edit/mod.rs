//! Bar editing and gallery: layout placement, edit operations, drag maths.

pub mod catalog;
pub mod drag;
pub mod edit;
pub mod group;
pub mod place;
pub mod release;
pub mod wheel;

#[cfg(test)]
mod group_tests;
#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod release_tests;
#[cfg(test)]
mod tests;
