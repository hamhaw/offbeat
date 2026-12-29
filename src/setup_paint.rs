// Draws the setup steps and the settings. What they say is in setup.rs.
//
// Working out where text goes is the slow part, so that only happens when the
// page changes. After that, drawing it is quick.

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::core::Result;

use crate::account::ADDRESS;
use crate::canvas::{
    BACKGROUND, Canvas, DANGER, DIVIDER, LINE_HEIGHT, MUTED, OUTLINE, Paragraph, RED, Shape, TEXT,
    area, fade, mix,
};
use crate::setup::{self, Part, Press};

// Sizes at 100% display scaling.
const LEFT: f32 = 16.0;
const ROOM: f32 = 168.0;
const HEADING_TOP: f32 = 21.0;
const CONTENT_TOP: f32 = 56.0;
const FOOTER_TOP: f32 = 360.0;
const BUTTON_HEIGHT: f32 = 28.0;
/// The quit button stays here, a little above the footer.
const QUIT_TOP: f32 = FOOTER_TOP - 12.0 - BUTTON_HEIGHT;
/// The space between a box and the text inside it.
const BOX_GAP: f32 = 7.0;
/// How far a step's text is from its number.
const STEP_INDENT: f32 = 16.0;
/// The box of something you can turn on, the block inside it when it's on, and how
/// far the text is from its left side.
const TICK_BOX: f32 = 11.0;
const TICK_EDGE: f32 = 3.0;
const TICK_INDENT: f32 = 20.0;
const STEPS: usize = 4;
const STEP_BAR_GAP: f32 = 4.0;

const ICON_SIZE: f32 = 12.0;
/// Two sheets of paper, one behind the other.
const COPY_ICON: &[Shape] = &[
    &[
        [4.5, 4.5],
        [10.5, 4.5],
        [10.5, 10.5],
        [4.5, 10.5],
        [4.5, 4.5],
    ],
    &[[2.5, 7.5], [1.5, 7.5], [1.5, 1.5], [7.5, 1.5], [7.5, 2.5]],
];
/// A circle that's open at the top, with a line in the opening.
const POWER_ICON: &[Shape] = &[
    &[
        [8.89, 3.1],
        [9.88, 4.15],
        [10.51, 5.47],
        [10.7, 6.9],
        [10.44, 8.33],
        [9.77, 9.61],
        [8.73, 10.63],
        [7.43, 11.28],
        [6.0, 11.5],
        [4.57, 11.28],
        [3.27, 10.63],
        [2.23, 9.61],
        [1.56, 8.33],
        [1.3, 6.9],
        [1.49, 5.47],
        [2.12, 4.15],
        [3.11, 3.1],
    ],
    &[[6.0, 0.8], [6.0, 6.2]],
];
/// From the start of that icon to the words next to it.
const POWER_ROOM: f32 = ICON_SIZE + 7.0;
const TICK_ICON: &[Shape] = &[&[[1.5, 6.5], [4.5, 9.5], [10.5, 2.5]]];

struct PlacedText {
    text: Paragraph,
    left: f32,
    top: f32,
    color: D2D1_COLOR_F,
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// A solid block, for the main thing to do.
    Main,
    Outlined,
    /// Only text, with a line underneath.
    Link,
    /// Only text.
    Plain,
    /// Text with a box in front, and whether it's on.
    Tick(bool),
    /// Red, with an icon in front.
    Quit,
}

struct PlacedButton {
    press: Press,
    style: Style,
    space: D2D_RECT_F,
    label: PlacedText,
    /// Goes at the right end, if there is one.
    icon: Option<&'static [Shape]>,
}

/// One page, ready to draw.
#[derive(Default)]
pub struct SetupPainter {
    version: Option<u32>,
    texts: Vec<PlacedText>,
    blocks: Vec<(D2D_RECT_F, D2D1_COLOR_F)>,
    outlines: Vec<D2D_RECT_F>,
    buttons: Vec<PlacedButton>,
    /// How lit up the quit button is by the mouse, from 0 to 1.
    pub quit_light: f32,
}

impl SetupPainter {
    /// Gets the current page ready, if it has changed since last time.
    pub fn prepare(&mut self, canvas: &Canvas) -> Result<()> {
        let version = setup::version();
        if self.version == Some(version) {
            return Ok(());
        }
        *self = SetupPainter {
            quit_light: self.quit_light,
            ..Default::default()
        };
        let mut top = CONTENT_TOP;
        for part in setup::parts() {
            top += self.place(canvas, part, top)?;
        }
        self.version = Some(version);
        Ok(())
    }

    /// Puts one part of the page at `top`, and says how much height it took.
    fn place(&mut self, canvas: &Canvas, part: Part, top: f32) -> Result<f32> {
        match part {
            Part::Heading(left, right) => {
                self.write(canvas, left, LEFT, HEADING_TOP, ROOM, MUTED)?;
                let right = canvas.prepare_paragraph(right, ROOM, true)?;
                self.texts.push(PlacedText {
                    left: LEFT + ROOM - right.width,
                    text: right,
                    top: HEADING_TOP,
                    color: MUTED,
                });
                Ok(0.0)
            }
            Part::Progress(reached) => {
                let width = (ROOM + STEP_BAR_GAP) / STEPS as f32;
                for step in 0..STEPS {
                    let left = (LEFT + width * step as f32).round();
                    let bar = area(left, top, (width - STEP_BAR_GAP).round(), 2.0);
                    self.blocks
                        .push((bar, if step < reached { TEXT } else { DIVIDER }));
                }
                Ok(14.0)
            }
            Part::Title(text) => self.write(canvas, &text, LEFT, top, ROOM, TEXT),
            Part::Text(text) => self.write(canvas, &text, LEFT, top, ROOM, MUTED),
            Part::Step(mark, text) => {
                self.write(canvas, mark, LEFT, top, STEP_INDENT, TEXT)?;
                let (left, room) = (LEFT + STEP_INDENT, ROOM - STEP_INDENT);
                self.write(canvas, text, left, top, room, MUTED)
            }
            Part::Address => {
                // Not in capitals, because it's something you copy.
                let text = canvas.prepare_paragraph(ADDRESS, ROOM - BOX_GAP * 2.0, false)?;
                let height = text.height + BOX_GAP * 2.0;
                self.outlines.push(area(LEFT, top, ROOM, height));
                self.texts.push(PlacedText {
                    text,
                    left: LEFT + BOX_GAP,
                    top: top + BOX_GAP,
                    color: TEXT,
                });
                Ok(height)
            }
            Part::Warning(text) => {
                let room = ROOM - BOX_GAP * 2.0;
                let (left, text_top) = (LEFT + BOX_GAP, top + BOX_GAP);
                let height = self.write(canvas, text, left, text_top, room, TEXT)?;
                let height = height + BOX_GAP * 2.0;
                self.blocks.push((area(LEFT, top, ROOM, height), DANGER));
                Ok(height)
            }
            Part::MainButton(text, press) => {
                self.place_block(canvas, text, press, Style::Main, top)
            }
            Part::Button(text, press) => {
                self.place_block(canvas, text, press, Style::Outlined, top)
            }
            Part::Copy(text, is_copied, press) => {
                let height = self.place_block(canvas, text, press, Style::Outlined, top)?;
                if let Some(button) = self.buttons.last_mut() {
                    button.label.left = LEFT + BOX_GAP;
                    button.icon = Some(if is_copied { TICK_ICON } else { COPY_ICON });
                }
                Ok(height)
            }
            Part::Tick(text, is_on, press) => {
                let text = canvas.prepare_paragraph(text, ROOM - TICK_INDENT, true)?;
                let height = text.height;
                self.buttons.push(PlacedButton {
                    press,
                    style: Style::Tick(is_on),
                    space: area(LEFT, top, ROOM, height),
                    label: PlacedText {
                        text,
                        left: LEFT + TICK_INDENT,
                        top,
                        color: MUTED,
                    },
                    icon: None,
                });
                Ok(height)
            }
            Part::Link(text, press) => {
                self.place_words(canvas, text, press, Style::Link, LEFT, top)?;
                Ok(LINE_HEIGHT)
            }
            Part::Quit(text, press) => {
                // A long message can take up its space, and that matters more. You can
                // also quit from the icon by the clock.
                if top <= QUIT_TOP {
                    self.place_block(canvas, text, press, Style::Quit, QUIT_TOP)?;
                    if let Some(button) = self.buttons.last_mut() {
                        // Keep the icon and the words in the middle together.
                        button.label.left += (POWER_ROOM / 2.0).round();
                    }
                }
                Ok(0.0)
            }
            Part::Footer(left, right) => {
                if let Some((text, press)) = left {
                    self.place_words(canvas, text, press, Style::Plain, LEFT, FOOTER_TOP)?;
                }
                if let Some((text, press)) = right {
                    let width = canvas.prepare_paragraph(text, ROOM, true)?.width;
                    let left = LEFT + ROOM - width;
                    self.place_words(canvas, text, press, Style::Plain, left, FOOTER_TOP)?;
                    // This one moves you forwards, so it stands out more.
                    if let Some(button) = self.buttons.last_mut() {
                        button.label.color = TEXT;
                    }
                }
                Ok(0.0)
            }
            Part::Space(height) => Ok(height),
        }
    }

    /// Adds some text, and says how much height it took.
    fn write(
        &mut self,
        canvas: &Canvas,
        text: &str,
        left: f32,
        top: f32,
        room: f32,
        color: D2D1_COLOR_F,
    ) -> Result<f32> {
        let text = canvas.prepare_paragraph(text, room, true)?;
        let height = text.height;
        self.texts.push(PlacedText {
            text,
            left,
            top,
            color,
        });
        Ok(height)
    }

    /// Adds a button as wide as the page, with its text in the middle.
    fn place_block(
        &mut self,
        canvas: &Canvas,
        text: &str,
        press: Press,
        style: Style,
        top: f32,
    ) -> Result<f32> {
        let text = canvas.prepare_paragraph(text, ROOM, true)?;
        self.buttons.push(PlacedButton {
            press,
            style,
            space: area(LEFT, top, ROOM, BUTTON_HEIGHT),
            label: PlacedText {
                left: (LEFT + (ROOM - text.width) / 2.0).round(),
                top: top + (BUTTON_HEIGHT - LINE_HEIGHT) / 2.0,
                text,
                color: if style == Style::Main {
                    BACKGROUND
                } else {
                    TEXT
                },
            },
            icon: None,
        });
        Ok(BUTTON_HEIGHT)
    }

    /// Adds a button that's only text.
    fn place_words(
        &mut self,
        canvas: &Canvas,
        text: &str,
        press: Press,
        style: Style,
        left: f32,
        top: f32,
    ) -> Result<()> {
        let text = canvas.prepare_paragraph(text, ROOM, true)?;
        self.buttons.push(PlacedButton {
            press,
            style,
            space: area(left, top, text.width, LINE_HEIGHT),
            label: PlacedText {
                text,
                left,
                top,
                color: MUTED,
            },
            icon: None,
        });
        Ok(())
    }

    /// Works out which button is at this place on the picture, if any.
    pub fn press_at(&self, x: f32, y: f32) -> Option<Press> {
        let button = self.buttons.iter().find(|button| {
            let space = &button.space;
            // Text on its own is small, so let it reach a little further.
            let extra = match button.style {
                Style::Main | Style::Outlined | Style::Quit => 0.0,
                Style::Tick(_) => 3.0,
                Style::Link | Style::Plain => 5.0,
            };
            (space.left - extra..space.right + extra).contains(&x)
                && (space.top - extra..space.bottom + extra).contains(&y)
        });
        button.map(|button| button.press)
    }

    /// Draws the page. `pointed` is the button under the mouse, and `solid` fades
    /// everything, from 0 (invisible) to 1.
    pub fn draw(&self, canvas: &Canvas, pointed: Option<Press>, solid: f32) -> Result<()> {
        for (space, color) in &self.blocks {
            canvas.fill(*space, fade(*color, solid))?;
        }
        for space in &self.outlines {
            canvas.draw_outline(*space, fade(OUTLINE, solid))?;
        }
        for text in &self.texts {
            draw_text(canvas, text, text.color, solid)?;
        }
        for button in &self.buttons {
            self.draw_button(canvas, button, pointed == Some(button.press), solid)?;
        }
        Ok(())
    }

    fn draw_button(
        &self,
        canvas: &Canvas,
        button: &PlacedButton,
        is_pointed: bool,
        solid: f32,
    ) -> Result<()> {
        let space = button.space;
        let mut color = button.label.color;
        match button.style {
            // It's already lit up, so it dims a little instead.
            Style::Main => {
                let block = if is_pointed { MUTED } else { TEXT };
                canvas.fill(space, fade(block, solid))?;
            }
            Style::Outlined if is_pointed => {
                canvas.fill(space, fade(TEXT, solid))?;
                color = BACKGROUND;
            }
            Style::Outlined => canvas.draw_outline(space, fade(OUTLINE, solid))?,
            Style::Quit => {
                // It fades to solid red, and its words from red to white.
                let light = self.quit_light;
                canvas.fill(space, fade(mix(BACKGROUND, DANGER, light), solid))?;
                canvas.draw_outline(space, fade(mix(RED, DANGER, light), solid))?;
                color = mix(RED, TEXT, light);
                let left = button.label.left - POWER_ROOM;
                let top = space.top + (BUTTON_HEIGHT - ICON_SIZE) / 2.0;
                canvas.draw_icon(POWER_ICON, left, top, fade(color, solid))?;
            }
            Style::Tick(is_on) => {
                if is_on || is_pointed {
                    color = TEXT;
                }
                // In the middle of the first line.
                let top = space.top + ((LINE_HEIGHT - TICK_BOX) / 2.0).round();
                let line = if is_pointed { TEXT } else { OUTLINE };
                let square = area(space.left, top, TICK_BOX, TICK_BOX);
                canvas.draw_outline(square, fade(line, solid))?;
                if is_on {
                    let size = TICK_BOX - TICK_EDGE * 2.0;
                    let block = area(space.left + TICK_EDGE, top + TICK_EDGE, size, size);
                    canvas.fill(block, fade(TEXT, solid))?;
                }
            }
            Style::Link | Style::Plain => {
                if is_pointed {
                    color = TEXT;
                }
                if is_pointed || button.style == Style::Link {
                    let width = space.right - space.left;
                    let line = area(space.left, space.bottom - 1.0, width, 1.0);
                    canvas.fill(line, fade(color, solid))?;
                }
            }
        }
        if let Some(icon) = button.icon {
            let left = space.right - BOX_GAP - ICON_SIZE;
            let top = space.top + (BUTTON_HEIGHT - ICON_SIZE) / 2.0;
            canvas.draw_icon(icon, left, top, fade(color, solid))?;
        }
        draw_text(canvas, &button.label, color, solid)
    }
}

fn draw_text(canvas: &Canvas, placed: &PlacedText, color: D2D1_COLOR_F, solid: f32) -> Result<()> {
    canvas.draw_paragraph(&placed.text, placed.left, placed.top, fade(color, solid))
}
