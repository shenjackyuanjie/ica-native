//! Durations and easing curves for [`Ui::animate_with`](crate::Ui::animate_with).

/// How a value moves toward its target: the seconds a change across the whole range takes, and
/// the curve it follows.
///
/// # Examples
///
/// ```
/// use cpui::{Easing, Motion};
///
/// let page = Motion::new(0.18).cubic_bezier(0.2, 0.0, 0.0, 1.0);
/// assert_eq!(page.easing, Easing::CubicBezier(0.2, 0.0, 0.0, 1.0));
/// assert_eq!(Motion::new(0.12).easing, Easing::EaseOut);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Motion {
    /// Seconds for a change across the whole range, 0 to 1. 0 jumps to the target.
    pub seconds: f32,
    /// Curve.
    pub easing: Easing,
}

impl Motion {
    /// Takes `seconds` for a change across the whole range, easing out.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::Motion;
    ///
    /// assert_eq!(Motion::new(0.18).seconds, 0.18);
    /// ```
    #[must_use]
    pub fn new(seconds: f32) -> Motion {
        Motion {
            seconds,
            easing: Easing::EaseOut,
        }
    }

    /// Moves at a constant speed.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::{Easing, Motion};
    ///
    /// assert_eq!(Motion::new(1.0).linear().easing, Easing::Linear);
    /// ```
    #[must_use]
    pub fn linear(self) -> Motion {
        self.easing(Easing::Linear)
    }

    /// Starts slowly and ends fast.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::{Easing, Motion};
    ///
    /// assert_eq!(Motion::new(0.12).ease_in().easing, Easing::EaseIn);
    /// ```
    #[must_use]
    pub fn ease_in(self) -> Motion {
        self.easing(Easing::EaseIn)
    }

    /// Starts fast and settles slowly, as the built-in transitions do. The default.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::{Easing, Motion};
    ///
    /// assert_eq!(Motion::new(0.12).ease_out().easing, Easing::EaseOut);
    /// ```
    #[must_use]
    pub fn ease_out(self) -> Motion {
        self.easing(Easing::EaseOut)
    }

    /// Starts and ends slowly.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::{Easing, Motion};
    ///
    /// assert_eq!(Motion::new(0.2).ease_in_out().easing, Easing::EaseInOut);
    /// ```
    #[must_use]
    pub fn ease_in_out(self) -> Motion {
        self.easing(Easing::EaseInOut)
    }

    /// Follows the cubic Bézier curve from (0, 0) to (1, 1) through the control points
    /// (`x1`, `y1`) and (`x2`, `y2`). See [`Easing::CubicBezier`].
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::{Easing, Motion};
    ///
    /// let motion = Motion::new(0.18).cubic_bezier(0.4, 0.0, 0.2, 1.0);
    /// assert_eq!(motion.easing, Easing::CubicBezier(0.4, 0.0, 0.2, 1.0));
    /// ```
    #[must_use]
    pub fn cubic_bezier(self, x1: f32, y1: f32, x2: f32, y2: f32) -> Motion {
        self.easing(Easing::CubicBezier(x1, y1, x2, y2))
    }

    /// Sets the curve.
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::{Easing, Motion};
    ///
    /// let curve = Easing::CubicBezier(0.2, 0.0, 0.0, 1.0);
    /// assert_eq!(Motion::new(0.18).easing(curve).easing, curve);
    /// ```
    #[must_use]
    pub fn easing(mut self, easing: Easing) -> Motion {
        self.easing = easing;
        self
    }
}

/// The curve a transition follows: the share of the way covered at each share of its time.
///
/// The presets are quadratic. [`Easing::EaseOut`] is the curve of the built-in transitions.
///
/// # Examples
///
/// ```
/// use cpui::Easing;
///
/// assert_eq!(Easing::Linear.at(0.25), 0.25);
/// assert_eq!(Easing::EaseOut.at(0.5), 0.75);
/// assert_eq!(Easing::EaseIn.at(0.5), 0.25);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// Starts slowly: `t²`.
    EaseIn,
    /// Settles slowly: `1 - (1 - t)²`.
    EaseOut,
    /// Starts and settles slowly: `EaseIn` for the first half, `EaseOut` for the second.
    EaseInOut,
    /// The cubic Bézier curve from (0, 0) to (1, 1) through the control points (`x1`, `y1`) and
    /// (`x2`, `y2`). The x values are kept within 0 to 1; a y outside that range overshoots.
    CubicBezier(f32, f32, f32, f32),
}

impl Easing {
    /// Returns the share of the way covered at `t`, the share of the time (0–1).
    ///
    /// # Examples
    ///
    /// ```
    /// use cpui::Easing;
    ///
    /// let standard = Easing::CubicBezier(0.4, 0.0, 0.2, 1.0);
    /// assert_eq!(standard.at(0.0), 0.0);
    /// assert!(standard.at(0.5) > 0.5);
    /// assert_eq!(standard.at(1.0), 1.0);
    /// ```
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseIn => t * t,
            Easing::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::EaseInOut if t < 0.5 => 2.0 * t * t,
            Easing::EaseInOut => 1.0 - 2.0 * (1.0 - t) * (1.0 - t),
            Easing::CubicBezier(x1, y1, x2, y2) => {
                let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
                bezier(y1, y2, bezier_param(x1, x2, t))
            }
        }
    }
}

/// One coordinate of the curve at parameter `s`, with end points 0 and 1.
fn bezier(c1: f32, c2: f32, s: f32) -> f32 {
    let r = 1.0 - s;
    3.0 * r * r * s * c1 + 3.0 * r * s * s * c2 + s * s * s
}

/// The parameter where the curve's x is `x`. The x coordinate never decreases with x1 and x2
/// within 0 to 1, so bisection always finds it; Newton's method gets there first when the slope
/// allows.
fn bezier_param(x1: f32, x2: f32, x: f32) -> f32 {
    let mut s = x;
    for _ in 0..8 {
        let error = bezier(x1, x2, s) - x;
        if error.abs() < 1e-6 {
            return s;
        }
        let r = 1.0 - s;
        let slope = 3.0 * r * r * x1 + 6.0 * r * s * (x2 - x1) + 3.0 * s * s * (1.0 - x2);
        if slope.abs() < 1e-6 {
            break;
        }
        s -= error / slope;
        if !(0.0..=1.0).contains(&s) {
            break;
        }
    }
    let (mut low, mut high) = (0.0, 1.0);
    s = x;
    for _ in 0..32 {
        let found = bezier(x1, x2, s);
        if (found - x).abs() < 1e-6 {
            break;
        }
        if found < x {
            low = s;
        } else {
            high = s;
        }
        s = (low + high) / 2.0;
    }
    s
}

#[cfg(test)]
mod tests;
