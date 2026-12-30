// The app's colours, and what each theme does with them.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

pub const BACKGROUND: D2D1_COLOR_F = color(0x121316);
pub const TEXT: D2D1_COLOR_F = color(0xf2f1ee);
pub const MUTED: D2D1_COLOR_F = color(0xa3a29f);
/// For something you really shouldn't do, and behind the quit button.
pub const DANGER: D2D1_COLOR_F = color(0xb3261e);
/// Brighter, so that thin lines and words in it are easy to read. These two are the
/// only colours in the app.
pub const RED: D2D1_COLOR_F = color(0xe5484d);
/// A little lighter than the background. Shown in place of a missing cover, and
/// behind the playlist under the mouse.
pub const RAISED: D2D1_COLOR_F = color(0x1d1e22);
/// Lighter again, behind the playlist that's playing.
pub const PLAYING: D2D1_COLOR_F = color(0x2c2d32);
pub const OUTLINE: D2D1_COLOR_F = color(0x6d6c69);
/// The part of the progress line that hasn't played yet.
pub const DIVIDER: D2D1_COLOR_F = color(0x44454b);

/// Too faint to see. But where there's nothing at all, Windows gives the clicks to
/// whatever is behind us, and then you could only click the letters themselves.
const ALMOST_NOTHING: D2D1_COLOR_F = D2D1_COLOR_F {
    a: 1.0 / 255.0,
    ..color(0x000000)
};

/// The colours for one window. Most themes bring their own background, but the
/// Acrylic bar has to go with whatever colour the taskbar is.
#[derive(Clone, Copy, PartialEq)]
pub struct Colors {
    /// What every new picture starts with.
    pub behind: D2D1_COLOR_F,
    pub text: D2D1_COLOR_F,
    pub muted: D2D1_COLOR_F,
    /// The icon on a button that's lit up.
    pub on_block: D2D1_COLOR_F,
    /// The part of the progress line that hasn't played yet.
    pub line: D2D1_COLOR_F,
    /// Shown in place of a missing cover.
    pub no_cover: D2D1_COLOR_F,
    /// Goes over the background of a row that's lit up, and of the one that's
    /// playing.
    pub lit_row: D2D1_COLOR_F,
    pub playing_row: D2D1_COLOR_F,
}

/// For the Classic theme: both the bar and the panel are solid.
pub const CLASSIC: Colors = Colors {
    behind: BACKGROUND,
    text: TEXT,
    muted: MUTED,
    on_block: BACKGROUND,
    line: DIVIDER,
    no_cover: RAISED,
    lit_row: RAISED,
    playing_row: PLAYING,
};

/// For the Acrylic theme's panel. Some of the blur behind it shines through.
pub const ACRYLIC: Colors = Colors {
    behind: fade(BACKGROUND, 0.72),
    no_cover: fade(TEXT, 0.1),
    lit_row: fade(TEXT, 0.07),
    playing_row: fade(TEXT, 0.13),
    ..CLASSIC
};

/// For the Acrylic theme's bar on a dark taskbar. The see-through
/// colours let some of the taskbar's own colour in.
pub const ON_DARK: Colors = Colors {
    behind: ALMOST_NOTHING,
    text: TEXT,
    muted: MUTED,
    on_block: BACKGROUND,
    line: fade(TEXT, 0.25),
    no_cover: fade(TEXT, 0.1),
    ..ACRYLIC
};

/// And on a light one.
pub const ON_LIGHT: Colors = Colors {
    behind: ALMOST_NOTHING,
    text: BACKGROUND,
    muted: color(0x5a5a5e),
    on_block: TEXT,
    line: fade(BACKGROUND, 0.25),
    no_cover: fade(BACKGROUND, 0.1),
    ..ACRYLIC
};

/// Turns a web colour like 0xf2f1ee into what Direct2D wants: red, green and
/// blue as numbers from 0 to 1.
pub const fn color(hex: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// Mixes two colours. An `amount` of 0 gives the first, and 1 gives the second.
pub fn mix(first: D2D1_COLOR_F, second: D2D1_COLOR_F, amount: f32) -> D2D1_COLOR_F {
    let between = |a: f32, b: f32| a + (b - a) * amount;
    D2D1_COLOR_F {
        r: between(first.r, second.r),
        g: between(first.g, second.g),
        b: between(first.b, second.b),
        a: between(first.a, second.a),
    }
}

/// The same colour, but faded. A `solid` of 0 is invisible, and 1 is unchanged.
pub const fn fade(color: D2D1_COLOR_F, solid: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { a: solid, ..color }
}
