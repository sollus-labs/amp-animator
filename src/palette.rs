//! Temperature-mapped orange gradient.
//!
//! Maps a normalized intensity in `[0.0, 1.0]` to an RGB triple that follows
//! a six-stop ember → orange → yellow-white curve, thematically matching the
//! Amp agent orb colouring.

/// 24-bit RGB colour. `Copy` because cells store colours inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// Six-stop orange gradient: ember → dark red-orange → orange → bright
/// orange → yellow → near-white. Stop positions are monotonically increasing
/// over `[0.0, 1.0]`.
const STOPS: [(f32, Rgb); 6] = [
    (0.00, Rgb::new(15, 8, 4)),
    (0.30, Rgb::new(90, 35, 10)),
    (0.55, Rgb::new(200, 95, 25)),
    (0.75, Rgb::new(255, 145, 40)),
    (0.90, Rgb::new(255, 210, 110)),
    (1.00, Rgb::new(255, 245, 210)),
];

/// Sample the gradient at `t`. Values outside `[0.0, 1.0]` are clamped.
#[must_use]
pub fn sample(t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);

    for window in STOPS.windows(2) {
        let (t0, c0) = window[0];
        let (t1, c1) = window[1];
        if t <= t1 {
            let span = t1 - t0;
            // Safe because STOPS positions are strictly increasing.
            let f = if span > 0.0 { (t - t0) / span } else { 0.0 };
            return lerp(c0, c1, f);
        }
    }
    STOPS[STOPS.len() - 1].1
}

fn lerp(a: Rgb, b: Rgb, f: f32) -> Rgb {
    let mix = |x: u8, y: u8| -> u8 {
        let xf = f32::from(x);
        let yf = f32::from(y);
        let v = (yf - xf).mul_add(f, xf).round().clamp(0.0, 255.0);
        // v is bounded to [0, 255] and finite, so `as u8` truncation is safe.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            v as u8
        }
    };
    Rgb::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
}

#[cfg(test)]
mod tests {
    use super::{sample, Rgb, STOPS};
    use proptest::prelude::*;

    #[test]
    fn endpoints_return_exact_stop_colours() {
        assert_eq!(sample(0.0), STOPS[0].1);
        assert_eq!(sample(1.0), STOPS[STOPS.len() - 1].1);
    }

    #[test]
    fn stop_positions_are_hit_exactly() {
        for (t, expected) in STOPS {
            assert_eq!(sample(t), expected, "stop at t={t}");
        }
    }

    #[test]
    fn values_below_zero_clamp_to_first_stop() {
        assert_eq!(sample(-1.0), STOPS[0].1);
        assert_eq!(sample(f32::NEG_INFINITY), STOPS[0].1);
    }

    #[test]
    fn values_above_one_clamp_to_last_stop() {
        assert_eq!(sample(1.5), STOPS[STOPS.len() - 1].1);
        assert_eq!(sample(f32::INFINITY), STOPS[STOPS.len() - 1].1);
    }

    #[test]
    fn midpoint_between_stops_interpolates_linearly() {
        // Midway between stop 0 (t=0.0, rgb 15,8,4) and stop 1 (t=0.30, rgb 90,35,10)
        let mid = sample(0.15);
        assert_eq!(mid, Rgb::new(53, 22, 7));
    }

    proptest! {
        #[test]
        fn sampling_is_deterministic(t in 0.0f32..1.0f32) {
            prop_assert_eq!(sample(t), sample(t));
        }

        #[test]
        fn non_finite_inputs_do_not_panic(t in prop_oneof![
            Just(f32::NAN),
            Just(f32::INFINITY),
            Just(f32::NEG_INFINITY),
            -1e6f32..1e6f32,
        ]) {
            let _ = sample(t);
        }

        #[test]
        fn between_stops_stays_within_bounding_box(t in 0.0f32..1.0f32) {
            let c = sample(t);
            // Every stop component is ≤ 255 and the gradient only interpolates
            // between adjacent stops, so bounds hold by construction. This
            // regresses any future palette rewrite that breaks that invariant.
            let r_range = STOPS.iter().map(|(_, c)| c.r);
            let g_range = STOPS.iter().map(|(_, c)| c.g);
            let b_range = STOPS.iter().map(|(_, c)| c.b);
            prop_assert!(c.r >= r_range.clone().min().unwrap());
            prop_assert!(c.r <= r_range.max().unwrap());
            prop_assert!(c.g >= g_range.clone().min().unwrap());
            prop_assert!(c.g <= g_range.max().unwrap());
            prop_assert!(c.b >= b_range.clone().min().unwrap());
            prop_assert!(c.b <= b_range.max().unwrap());
        }
    }
}
