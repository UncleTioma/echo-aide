//! echo-motion: exact analytic springs, interruptible motions, stagger.
//!
//! No dependencies and no clock: callers pass time in seconds (`f64`). A spring is
//! described by angular frequency `omega` (rad/s) and damping ratio `zeta`; position and
//! velocity at any time come from the closed-form solution, so a running motion can be
//! interrupted without asking the compositor (its answer is a frame old).
//!
//! ```
//! use echo_motion::{Animated, Spring};
//!
//! let mut a = Animated::new(0.0, Spring::SNAPPY);
//! a.retarget(0.0, 100.0);
//! let (p, _v) = a.sample(0.1);
//! assert!(p > 0.0 && p < 100.0 + 20.0);
//! // Interrupt halfway: no jump in position or velocity.
//! let before = a.sample(0.1);
//! a.retarget(0.1, 0.0);
//! let after = a.sample(0.1);
//! assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
//! ```

mod animated;
pub mod bar;
mod spring;
mod stagger;

pub use animated::{linear_fade, Animated, MotionPrefs, REDUCED_FADE_SECS};
pub use spring::{Speed, Spring};
pub use stagger::Stagger;
