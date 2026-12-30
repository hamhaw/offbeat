// The buttons on the bar and in the panel. All but two of them control Spotify.

use windows::core::Result;

use crate::canvas::{Canvas, Shape, area};
use crate::colors::{fade, mix};
use crate::media::{Action, NowPlaying, Repeat};

/// The solid block behind a button that's on, or under the mouse.
pub const BLOCK_SIZE: f32 = 28.0;
const ICON_SIZE: f32 = 12.0;

/// How long a button takes to light up or go dark.
pub const FADE_SECONDS: f32 = 0.12;

#[derive(Clone, Copy, PartialEq)] // lets us copy and compare them
pub enum Button {
    Shuffle,
    Previous,
    PlayPause,
    Next,
    Repeat,
    /// Shows the page for updating. It's only there when there's a new version.
    Update,
    /// Slides the panel's playlists out, so it isn't for Spotify.
    Playlists,
}

// Each icon is a list of shapes on a 12 by 12 grid, where 0, 0 is the top left.
// Numbers ending in .5 put a line in the middle of a pixel, which looks sharpest.
const SHUFFLE_ICON: &[Shape] = &[
    &[[0.0, 2.5], [3.0, 2.5], [8.0, 9.5], [11.0, 9.5]],
    &[[0.0, 9.5], [3.0, 9.5], [8.0, 2.5], [11.0, 2.5]],
    &[[9.0, 0.5], [11.0, 2.5], [9.0, 4.5]],
    &[[9.0, 7.5], [11.0, 9.5], [9.0, 11.5]],
];
const PREVIOUS_ICON: &[Shape] = &[
    &[[1.5, 1.5], [1.5, 10.5]],
    &[[10.5, 1.5], [4.0, 6.0], [10.5, 10.5], [10.5, 1.5]],
];
pub const PLAY_ICON: &[Shape] = &[&[[3.0, 1.0], [10.5, 6.0], [3.0, 11.0], [3.0, 1.0]]];
const PAUSE_ICON: &[Shape] = &[&[[3.5, 1.5], [3.5, 10.5]], &[[8.5, 1.5], [8.5, 10.5]]];
const NEXT_ICON: &[Shape] = &[
    &[[1.5, 1.5], [8.0, 6.0], [1.5, 10.5], [1.5, 1.5]],
    &[[10.5, 1.5], [10.5, 10.5]],
];
const REPEAT_ICON: &[Shape] = &[
    &[[0.5, 6.0], [0.5, 2.5], [11.0, 2.5]],
    &[[9.0, 0.5], [11.0, 2.5], [9.0, 4.5]],
    &[[11.5, 6.0], [11.5, 9.5], [1.0, 9.5]],
    &[[3.0, 7.5], [1.0, 9.5], [3.0, 11.5]],
];
// The same, with a small "1" in the middle.
const REPEAT_ONE_ICON: &[Shape] = &[
    &[[0.5, 6.0], [0.5, 2.5], [11.0, 2.5]],
    &[[9.0, 0.5], [11.0, 2.5], [9.0, 4.5]],
    &[[11.5, 6.0], [11.5, 9.5], [1.0, 9.5]],
    &[[3.0, 7.5], [1.0, 9.5], [3.0, 11.5]],
    &[[5.0, 4.5], [6.5, 4.5], [6.5, 8.0]],
];

// The circle for updating. The angles are in degrees, clockwise from the right.
const CIRCLE_RADIUS: f32 = 4.8;
const CIRCLE_START: f32 = 15.0;
const CIRCLE_END: f32 = 315.0;
const CIRCLE_PARTS: usize = 30;
const TIP_LENGTH: f32 = 3.2;

// An arrow pointing the way the panel will slide, next to a list.
pub const OPEN_LIST_ICON: &[Shape] = &[
    &[[3.5, 4.0], [1.0, 6.5], [3.5, 9.0]],
    &[[6.0, 2.5], [11.5, 2.5]],
    &[[6.0, 6.5], [11.5, 6.5]],
    &[[6.0, 10.5], [11.5, 10.5]],
];
pub const CLOSE_LIST_ICON: &[Shape] = &[
    &[[1.0, 4.0], [3.5, 6.5], [1.0, 9.0]],
    &[[6.0, 2.5], [11.5, 2.5]],
    &[[6.0, 6.5], [11.5, 6.5]],
    &[[6.0, 10.5], [11.5, 10.5]],
];

/// The circle with an arrow, for updating. `turn` is how far round it is, from 0
/// to 1. It gives back the circle and the arrow's tip.
pub fn update_icon(turn: f32) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let middle = ICON_SIZE / 2.0;
    let turned = |x: f32, y: f32| {
        let (sin, cos) = (turn * 360.0).to_radians().sin_cos();
        [middle + x * cos - y * sin, middle + x * sin + y * cos]
    };
    // Short straight lines that look like a circle, with a gap at the top right.
    let circle = (0..=CIRCLE_PARTS).map(|part| {
        let share = part as f32 / CIRCLE_PARTS as f32;
        let angle = CIRCLE_START + (CIRCLE_END - CIRCLE_START) * share;
        let (sin, cos) = angle.to_radians().sin_cos();
        turned(CIRCLE_RADIUS * cos, CIRCLE_RADIUS * sin)
    });
    let (sin, cos) = CIRCLE_END.to_radians().sin_cos();
    let (x, y) = (CIRCLE_RADIUS * cos, CIRCLE_RADIUS * sin);
    let tip = vec![
        turned(x, y - TIP_LENGTH),
        turned(x, y),
        turned(x - TIP_LENGTH, y),
    ];
    (circle.collect(), tip)
}

impl Button {
    /// What to ask Spotify for when this is pressed, if anything.
    pub fn action(self) -> Option<Action> {
        let action = match self {
            Button::Shuffle => Action::Shuffle,
            Button::Previous => Action::Previous,
            Button::PlayPause => Action::Toggle,
            Button::Next => Action::Next,
            Button::Repeat => Action::Repeat,
            Button::Update | Button::Playlists => return None,
        };
        Some(action)
    }

    pub fn icon(self, song: &NowPlaying) -> &'static [Shape] {
        match self {
            Button::Shuffle => SHUFFLE_ICON,
            Button::Previous => PREVIOUS_ICON,
            Button::PlayPause if song.is_playing => PAUSE_ICON,
            Button::PlayPause => PLAY_ICON,
            Button::Next => NEXT_ICON,
            Button::Repeat if song.repeat == Repeat::One => REPEAT_ONE_ICON,
            Button::Repeat => REPEAT_ICON,
            Button::Update => &[], // update_icon() makes it, as it turns
            Button::Playlists => OPEN_LIST_ICON,
        }
    }

    /// Whether Spotify has it switched on, so that it stays lit up.
    pub fn is_on(self, song: &NowPlaying) -> bool {
        match self {
            Button::Shuffle => song.shuffle,
            Button::Repeat => song.repeat != Repeat::Off,
            _ => false,
        }
    }
}

/// Moves each button's `glow` one step closer to where it should be: 1 under the
/// mouse, and 0 everywhere else. Says whether they've all arrived.
pub fn fade_buttons(
    glow: &mut [f32],
    buttons: &[Button],
    hovered: Option<Button>,
    step: f32,
) -> bool {
    let mut finished = true;
    for (glow, button) in glow.iter_mut().zip(buttons) {
        if hovered == Some(*button) {
            *glow = (*glow + step).min(1.0);
            finished &= *glow == 1.0;
        } else {
            *glow = (*glow - step).max(0.0);
            finished &= *glow == 0.0;
        }
    }
    finished
}

/// Draws one button, with the top left of its block at `left`, `top`. With a
/// `glow` of 0 it's a plain icon, with 1 it's a solid block with a dark icon,
/// and in between it's partway there.
pub fn draw_button(
    canvas: &Canvas,
    icon: &[&[[f32; 2]]],
    left: f32,
    top: f32,
    glow: f32,
) -> Result<()> {
    let colors = &canvas.colors;
    if glow > 0.0 {
        let block = area(left, top, BLOCK_SIZE, BLOCK_SIZE);
        canvas.fill(block, fade(colors.text, glow))?;
    }
    // The icon goes in the middle of the block.
    let edge = (BLOCK_SIZE - ICON_SIZE) / 2.0;
    let color = mix(colors.text, colors.on_block, glow);
    canvas.draw_icon(icon, left + edge, top + edge, color)
}
