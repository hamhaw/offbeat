// The little sound wave on the playlist that's playing. It's tall on the left and
// trails off into dots, and it stops while the music is paused.
//
// It doesn't follow the real sound. It only shows that something is playing.

use std::f32::consts::TAU;
use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::core::Result;

use crate::canvas::{Canvas, area};

// Sizes at 100% display scaling.
const BARS: usize = 7;
const BAR_WIDTH: f32 = 2.0;
const BAR_STEP: f32 = 4.0;
const TALLEST: f32 = 14.0;
/// How wide the whole wave is.
pub const WAVE_WIDTH: f32 = BAR_STEP * (BARS - 1) as f32 + BAR_WIDTH;

/// How many seconds each bar is behind the one on its left.
const DELAY: f32 = 0.11;
/// How long it takes to come to a stop, or get going again.
const STOP_SECONDS: f32 = 0.4;
/// The most time one step can take, so that it never jumps after a break.
const LONGEST_STEP: f32 = 0.05;

pub struct Wave {
    // How far into the movement we are, in seconds.
    time: f32,
    // How fast it's going, from 0 (stopped) to 1.
    pace: f32,
    last_step: Instant,
}

impl Default for Wave {
    fn default() -> Wave {
        Wave {
            time: 0.0,
            pace: 0.0,
            last_step: Instant::now(),
        }
    }
}

impl Wave {
    /// Whether there's anything left to move.
    pub fn is_moving(&self, is_playing: bool) -> bool {
        is_playing || self.pace > 0.0
    }

    /// Moves on by the time since the last step.
    pub fn step(&mut self, is_playing: bool) {
        let seconds = self.last_step.elapsed().as_secs_f32();
        self.last_step = Instant::now();
        self.advance(seconds.min(LONGEST_STEP), is_playing);
    }

    fn advance(&mut self, seconds: f32, is_playing: bool) {
        // Slow down gently instead of freezing at once.
        let change = seconds / STOP_SECONDS;
        self.pace = if is_playing {
            (self.pace + change).min(1.0)
        } else {
            (self.pace - change).max(0.0)
        };
        self.time += seconds * self.pace;
    }

    /// How tall a bar is now. The first one is on the left.
    fn height(&self, bar: usize) -> f32 {
        let time = self.time - bar as f32 * DELAY;
        // Two waves at different speeds, so that it doesn't look like a loop.
        let swing = 0.6 * (TAU * 0.7 * time).sin() + 0.4 * (TAU * 1.15 * time + 1.0).sin();
        let level = 0.62 + 0.38 * swing; // from 0.24 to 1
        // Each bar can be less tall than the one before it.
        let room = (1.0 - bar as f32 / BARS as f32).powf(1.6);
        // The smallest is a square dot.
        BAR_WIDTH + (TALLEST - BAR_WIDTH) * room * level
    }

    /// Draws it with its left edge and its middle here.
    pub fn draw(&self, canvas: &Canvas, left: f32, middle: f32, color: D2D1_COLOR_F) -> Result<()> {
        for bar in 0..BARS {
            let height = self.height(bar);
            let x = left + BAR_STEP * bar as f32;
            // These aren't whole pixels. The edges get blended instead, which is
            // what makes such small movements look smooth.
            canvas.fill(area(x, middle - height / 2.0, BAR_WIDTH, height), color)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_smoothly_and_stays_in_its_row() {
        let mut wave = Wave::default();
        for _ in 0..5000 {
            let before: Vec<f32> = (0..BARS).map(|bar| wave.height(bar)).collect();
            wave.advance(0.016, true);
            for (bar, before) in before.iter().enumerate() {
                let height = wave.height(bar);
                assert!((BAR_WIDTH..=TALLEST).contains(&height));
                assert!((height - before).abs() < 1.0);
            }
        }
    }

    #[test]
    fn stops_when_the_music_does() {
        let mut wave = Wave::default();
        wave.advance(0.4, true);
        assert!(wave.is_moving(false));
        for _ in 0..30 {
            wave.advance(0.016, false);
        }
        assert!(!wave.is_moving(false) && wave.is_moving(true));
        let stopped = wave.height(0);
        wave.advance(0.016, false);
        assert_eq!(wave.height(0), stopped);
    }
}
