//! Procedural orb renderer.
//!
//! Samples a 2D open-simplex noise field to produce an animated grid of
//! characters drawn from an ASCII intensity ramp (`" .:-=+*#%@"`), with a
//! per-cell colour pulled from [`crate::palette`]. The animation advances
//! along the y-axis of the noise, giving a continuous "flowing" appearance
//! without a repeating cycle.

use noise::{NoiseFn, OpenSimplex};

use crate::palette::{self, Rgb};

/// Intensity ramp matching the Amp agent's orb. Index 0 is "empty", the last
/// index is the brightest core. Ten levels maps cleanly to the `[0.0, 1.0]`
/// intensity range without aliasing gaps.
pub const RAMP: [char; 10] = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];

/// A single rendered cell. Empty cells still carry a colour; the UI layer
/// decides whether to emit the escape sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub color: Rgb,
}

/// Configuration parameters for the orb renderer.
///
/// * `width`/`height` — grid dimensions in character cells.
/// * `scale` — noise scale; larger values produce bigger, smoother blobs.
/// * `speed` — time multiplier on the y-axis noise offset. The Amp reference
///   uses `1.0` by default and `2.5` in `rush` mode.
/// * `seed` — deterministic seed for the simplex field.
#[derive(Debug, Clone, Copy)]
pub struct OrbConfig {
    pub width: u16,
    pub height: u16,
    pub scale: f32,
    pub speed: f32,
    pub seed: u32,
}

impl Default for OrbConfig {
    fn default() -> Self {
        Self {
            width: 30,
            height: 15,
            scale: 12.0,
            speed: 0.5,
            seed: 1337,
        }
    }
}

/// Immutable renderer. [`Orb::render`] is pure given construction parameters
/// and time `t`.
pub struct Orb {
    noise: OpenSimplex,
    config: OrbConfig,
}

impl Orb {
    #[must_use]
    pub fn new(config: OrbConfig) -> Self {
        Self {
            noise: OpenSimplex::new(config.seed),
            config,
        }
    }

    #[must_use]
    pub const fn config(&self) -> &OrbConfig {
        &self.config
    }

    /// Render a single frame at continuous time `t` (seconds).
    ///
    /// Returns a `height × width` grid of cells. The intensity at each cell
    /// is `(noise(x/scale, y/scale + t·speed) + 1) / 2`, mapped to an ASCII
    /// ramp character and a colour from [`palette::sample`].
    #[must_use]
    pub fn render(&self, t: f32) -> Vec<Vec<Cell>> {
        let OrbConfig {
            width,
            height,
            scale,
            speed,
            ..
        } = self.config;

        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| {
                        let nx = f64::from(x) / f64::from(scale);
                        let ny = f64::from(t)
                            .mul_add(f64::from(speed), f64::from(y) / f64::from(scale));
                        let raw = self.noise.get([nx, ny]);
                        // OpenSimplex returns a value in roughly [-1, 1];
                        // remap to [0, 1] and clamp defensively.
                        #[allow(clippy::cast_possible_truncation)]
                        let intensity = ((raw + 1.0) * 0.5).clamp(0.0, 1.0) as f32;
                        Cell {
                            ch: char_for_intensity(intensity),
                            color: palette::sample(intensity),
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

fn char_for_intensity(intensity: f32) -> char {
    // RAMP has a fixed, tiny length so the f32 cast loses no precision.
    #[allow(clippy::cast_precision_loss)]
    let scaled = intensity * RAMP.len() as f32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let idx = (scaled as usize).min(RAMP.len() - 1);
    RAMP[idx]
}

#[cfg(test)]
mod tests {
    use super::{char_for_intensity, Orb, OrbConfig, RAMP};
    use proptest::prelude::*;

    fn tiny_config() -> OrbConfig {
        OrbConfig {
            width: 8,
            height: 4,
            scale: 5.0,
            speed: 1.0,
            seed: 42,
        }
    }

    #[test]
    fn render_produces_grid_with_configured_dimensions() {
        let orb = Orb::new(tiny_config());
        let frame = orb.render(0.0);
        assert_eq!(frame.len(), 4, "row count");
        for row in &frame {
            assert_eq!(row.len(), 8, "column count");
        }
    }

    #[test]
    fn render_is_deterministic_for_fixed_seed_and_time() {
        let orb = Orb::new(tiny_config());
        assert_eq!(orb.render(1.5), orb.render(1.5));
    }

    #[test]
    fn different_seeds_produce_different_frames() {
        let a = Orb::new(OrbConfig {
            seed: 1,
            ..tiny_config()
        });
        let b = Orb::new(OrbConfig {
            seed: 2,
            ..tiny_config()
        });
        assert_ne!(a.render(0.0), b.render(0.0));
    }

    #[test]
    fn char_for_zero_intensity_is_first_ramp_char() {
        assert_eq!(char_for_intensity(0.0), RAMP[0]);
    }

    #[test]
    fn char_for_one_intensity_is_last_ramp_char() {
        assert_eq!(char_for_intensity(1.0), RAMP[RAMP.len() - 1]);
    }

    #[test]
    fn intensity_above_one_clamps_to_last_ramp_char() {
        assert_eq!(char_for_intensity(2.0), RAMP[RAMP.len() - 1]);
    }

    proptest! {
        #[test]
        fn rendered_characters_are_always_from_ramp(t in -100.0f32..100.0f32) {
            let orb = Orb::new(tiny_config());
            let frame = orb.render(t);
            for row in frame {
                for cell in row {
                    prop_assert!(RAMP.contains(&cell.ch));
                }
            }
        }

        #[test]
        fn character_mapping_covers_ramp_surjectively(i in 0usize..RAMP.len()) {
            // Each ramp index is reachable via some intensity. The cast is
            // safe because RAMP.len() is a compile-time small constant.
            #[allow(clippy::cast_precision_loss)]
            let intensity = i as f32 / RAMP.len() as f32 + 1e-4;
            prop_assert_eq!(char_for_intensity(intensity), RAMP[i]);
        }
    }
}
