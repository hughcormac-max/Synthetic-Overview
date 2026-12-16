use bevy_ecs::prelude::Resource;

use crate::types::SimError;

/// Minimum time-dilation scale: `1 ms` simulated per `1 s` real time.
pub const MIN_TIME_SCALE: f64 = 0.001;

/// Maximum time-dilation scale: `1 day` (`86,400 s`) simulated per `1 s` real time.
pub const MAX_TIME_SCALE: f64 = 86_400.0;

/// Seconds elapsed between J2000 (`2000-01-01T12:00:00Z`) and simulation start (`2030-01-01T00:00:00Z`).
/// 30 years including 8 leap days (2000, 2004, 2008, 2012, 2016, 2020, 2024, 2028) minus 12 hours.
pub const J2000_TO_2030_SEC: f64 = (30.0 * 365.0 + 8.0) * 86_400.0 - 43_200.0;

/// Continuous double-precision simulation clock supporting `1 ms/s .. 1 d/s` time dilation.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct SimClock {
    /// Elapsed simulation seconds since `2030-01-01T00:00:00Z`.
    pub sim_time_sec: f64,
    /// Simulated seconds advanced per real-time second.
    pub time_scale: f64,
    /// Whether simulation time progression is paused.
    pub paused: bool,
}

impl Default for SimClock {
    fn default() -> Self {
        Self {
            sim_time_sec: 0.0,
            time_scale: 1.0,
            paused: false,
        }
    }
}

impl SimClock {
    /// Advances `sim_time_sec` by `real_dt_sec * time_scale` when unpaused.
    pub fn advance(&mut self, real_dt_sec: f64) {
        if !self.paused && real_dt_sec.is_finite() && real_dt_sec > 0.0 {
            self.sim_time_sec += real_dt_sec * self.time_scale;
        }
    }

    /// Sets `time_scale`, validating against `[MIN_TIME_SCALE, MAX_TIME_SCALE]`.
    pub fn set_time_scale(&mut self, scale: f64) -> Result<(), SimError> {
        if !scale.is_finite() || !(MIN_TIME_SCALE..=MAX_TIME_SCALE).contains(&scale) {
            return Err(SimError::InvalidTimeScale(scale));
        }
        self.time_scale = scale;
        Ok(())
    }

    /// Toggles pause state.
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// Returns total seconds elapsed since J2000 (`2000-01-01T12:00:00Z`).
    pub fn seconds_since_j2000(&self) -> f64 {
        J2000_TO_2030_SEC + self.sim_time_sec
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_scale_enforces_min_max_and_finiteness() {
        let mut clock = SimClock::default();
        assert_eq!(clock.set_time_scale(MIN_TIME_SCALE), Ok(()));
        assert!((clock.time_scale - MIN_TIME_SCALE).abs() < f64::EPSILON);

        assert_eq!(clock.set_time_scale(MAX_TIME_SCALE), Ok(()));
        assert!((clock.time_scale - MAX_TIME_SCALE).abs() < f64::EPSILON);

        for invalid in [
            0.0,
            -1.0,
            MIN_TIME_SCALE * 0.5,
            MAX_TIME_SCALE + 1.0,
            f64::INFINITY,
        ] {
            assert_eq!(
                clock.set_time_scale(invalid),
                Err(SimError::InvalidTimeScale(invalid))
            );
        }
        assert!(matches!(
            clock.set_time_scale(f64::NAN),
            Err(SimError::InvalidTimeScale(v)) if v.is_nan()
        ));
        assert!((clock.time_scale - MAX_TIME_SCALE).abs() < f64::EPSILON);
    }

    #[test]
    fn advance_respects_pause_scale_and_valid_dt() {
        let mut clock = SimClock::default();
        assert!((clock.seconds_since_j2000() - J2000_TO_2030_SEC).abs() < f64::EPSILON);

        clock.set_time_scale(100.0).expect("valid scale");
        clock.advance(2.5);
        assert!((clock.sim_time_sec - 250.0).abs() < 1.0e-12);
        assert!((clock.seconds_since_j2000() - (J2000_TO_2030_SEC + 250.0)).abs() < 1.0e-9);

        clock.advance(0.0);
        clock.advance(-5.0);
        clock.advance(f64::NAN);
        clock.advance(f64::INFINITY);
        assert!((clock.sim_time_sec - 250.0).abs() < 1.0e-12);

        clock.toggle_pause();
        assert!(clock.paused);
        clock.advance(10.0);
        assert!((clock.sim_time_sec - 250.0).abs() < 1.0e-12);

        clock.toggle_pause();
        assert!(!clock.paused);
        clock.advance(1.0);
        assert!((clock.sim_time_sec - 350.0).abs() < 1.0e-12);
    }
}
