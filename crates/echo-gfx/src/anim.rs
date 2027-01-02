//! Scalars on a `CompositionPropertySet`, moved by compositor springs.
//!
//! The app keeps an exact analytic model (`echo_motion::Animated`) of every scalar, so a
//! spring that interrupts another starts from the model's position and velocity, not from
//! the compositor's (a frame old). The compositor runs the same spring on its own thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use echo_motion::{Animated, MotionPrefs, Spring};
use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::UI::Composition::{CompositionPropertySet, Compositor};

/// Windows "animation effects" off. Process wide: every spring obeys it.
static REDUCED_MOTION: AtomicBool = AtomicBool::new(false);

pub fn set_reduced_motion(reduced: bool) {
    REDUCED_MOTION.store(reduced, Ordering::Relaxed);
}

pub fn motion_prefs() -> MotionPrefs {
    MotionPrefs { reduced: REDUCED_MOTION.load(Ordering::Relaxed), ..MotionPrefs::default() }
}

/// Compositor `(DampingRatio, Period)` for a spring.
///
/// Verified on Windows 11 26300 by `examples/glass_probe.rs`: the compositor's `Period`
/// behaves as `1/ω`, which is what `echo_motion` assumes.
pub fn compositor_params(spring: Spring) -> (f32, TimeSpan) {
    let (zeta, period_s) = spring.to_compositor();
    (zeta, TimeSpan { Duration: (period_s as f64 * 1e7).round().max(1.0) as i64 })
}

fn boxed(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}

/// A bag of named scalars animated by springs, plus the property set that holds them.
pub struct Scalars {
    compositor: Compositor,
    set: CompositionPropertySet,
    names: Vec<HSTRING>,
    axes: Vec<Animated>,
    epoch: Instant,
}

impl Scalars {
    pub fn new(compositor: &Compositor, init: &[(&str, f32)]) -> Result<Scalars> {
        let set = compositor.CreatePropertySet()?;
        let mut names = Vec::new();
        let mut axes = Vec::new();
        for (n, v) in init {
            set.InsertScalar(&HSTRING::from(*n), *v)?;
            names.push(HSTRING::from(*n));
            axes.push(Animated::new(*v as f64, Spring::SNAPPY));
        }
        Ok(Scalars { compositor: compositor.clone(), set, names, axes, epoch: Instant::now() })
    }

    pub fn set(&self) -> &CompositionPropertySet {
        &self.set
    }

    /// Seconds on the model's clock.
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Model value of scalar `i` now.
    pub fn value(&self, i: usize) -> f32 {
        self.axes[i].value(self.now()) as f32
    }

    /// Where scalar `i` is heading.
    pub fn target(&self, i: usize) -> f32 {
        self.axes[i].target() as f32
    }

    /// True while any scalar is still moving.
    pub fn is_moving(&self) -> bool {
        let now = self.now();
        self.axes.iter().any(|a| !a.is_settled(now, 0.05))
    }

    /// Springs scalar `i` to `to`. A spring that would start at its target (same value, no
    /// speed) is replaced by nothing, or by `put` when the compositor may hold another value.
    pub fn animate(&mut self, i: usize, to: f32, spring: Spring) -> Result<()> {
        let Some(spring) = motion_prefs().movement(spring) else { return self.put(i, to) };
        let now = self.now();
        let (p, v) = self.axes[i].sample(now);
        let to64 = to as f64;
        if (p - to64).abs() < 0.01 && v.abs() < 0.5 {
            // Already there: never start a spring from a value to the same value.
            if (self.axes[i].target() - to64).abs() > 1e-6 {
                return self.put(i, to);
            }
            return Ok(());
        }
        self.axes[i].retarget_with(now, to64, spring, MotionPrefs::default());
        let (zeta, period) = compositor_params(spring);
        let a = self.compositor.CreateSpringScalarAnimation()?;
        a.SetInitialValue(&boxed(p as f32)?)?;
        a.SetFinalValue(&boxed(to)?)?;
        a.SetInitialVelocity(v as f32)?;
        a.SetDampingRatio(zeta)?;
        a.SetPeriod(period)?;
        self.set.StartAnimation(&self.names[i], &a)
    }

    pub fn animate_from(&mut self, i: usize, from: f32, to: f32, spring: Spring) -> Result<()> {
        let Some(spring) = motion_prefs().movement(spring) else { return self.put(i, to) };
        let now = self.now();
        self.axes[i].jump(now, from as f64);
        self.axes[i].retarget_with(now, to as f64, spring, MotionPrefs::default());
        let (zeta, period) = compositor_params(spring);
        let a = self.compositor.CreateSpringScalarAnimation()?;
        a.SetInitialValue(&boxed(from)?)?;
        a.SetFinalValue(&boxed(to)?)?;
        a.SetInitialVelocity(0.0)?;
        a.SetDampingRatio(zeta)?;
        a.SetPeriod(period)?;
        self.set.StartAnimation(&self.names[i], &a)
    }

    /// Sets scalar `i` at once with a 1 ms animation (stop+set can be skipped by the compositor).
    pub fn put(&mut self, i: usize, to: f32) -> Result<()> {
        let now = self.now();
        let (p, v) = self.axes[i].sample(now);
        if (p - to as f64).abs() < 1e-6 && v == 0.0 && (self.axes[i].target() - to as f64).abs() < 1e-6 {
            return Ok(());
        }
        self.axes[i].jump(now, to as f64);
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(1.0, to)?;
        a.SetDuration(TimeSpan { Duration: 10_000 })?;
        self.set.StartAnimation(&self.names[i], &a)
    }
}
