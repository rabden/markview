//! A damped spring for values markview animates by hand (toasts, menus,
//! steppers), stepped by wall-clock time on each render. A caller asks for
//! another frame while [`Spring::moving`] says so.

use std::time::Instant;

/// A damped spring toward a target, stepped by wall-clock time on each
/// render: a quick, slightly lively settle (damping ratio 0.72, about
/// 350 ms), interrupted from wherever it is when the target changes.
pub struct Spring {
    value: f32,
    stiffness: f32,
    damping_ratio: f32,
    velocity: f32,
    target: f32,
    last: Option<Instant>,
}

impl Spring {

    pub fn new(value: f32) -> Self {
        Self { value, stiffness: 340.0, damping_ratio: 0.72, velocity: 0.0, target: value, last: None }
    }

    /// A spring with its own feel: `stiffness` sets the speed, and a
    /// `damping_ratio` of 1 settles without overshoot (below 1 bounces).
    pub fn with(value: f32, stiffness: f32, damping_ratio: f32) -> Self {
        Self { stiffness, damping_ratio, ..Self::new(value) }
    }

    /// Jump to `value` and stop.
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
        self.last = None;
    }

    /// The value as last stepped.
    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn moving(&self) -> bool {
        self.last.is_some()
    }

    /// Advance to now and return the value.
    pub fn step(&mut self, target: f32, reduced_motion: bool) -> f32 {
        if reduced_motion {
            self.snap(target);
            return target;
        }
        let now = Instant::now();
        if target != self.target {
            self.target = target;
            self.last.get_or_insert(now);
        }
        let Some(last) = self.last else { return self.value };
        // A long frame (or the first) moves at most a 30th of a second.
        let mut dt = now.duration_since(last).as_secs_f32().min(1.0 / 30.0);
        self.last = Some(now);
        let damping = 2.0 * self.stiffness.sqrt() * self.damping_ratio;
        while dt > 0.0 {
            let h = dt.min(1.0 / 240.0);
            let accel = self.stiffness * (self.target - self.value) - damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            dt -= h;
        }
        if (self.target - self.value).abs() < 0.008 && self.velocity.abs() < 0.03 {
            self.snap(self.target);
        }
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::Spring as SpringValue;

    #[test]
    fn spring_settles_on_its_target() {
        let mut s = SpringValue::new(0.0);
        s.step(1.0, false);
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.step(1.0, false);
        }
        assert!(!s.moving());
        assert_eq!(s.value, 1.0);
    }

    #[test]
    fn reduced_motion_snaps() {
        let mut s = SpringValue::new(0.0);
        assert_eq!(s.step(1.0, true), 1.0);
        assert!(!s.moving());
    }
}
