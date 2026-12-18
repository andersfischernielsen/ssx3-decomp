//! The launcher's drawings: its icons and the three-peaked mountain in the header.

use rune::{Color, Icon, Shape, oklch, oklcha};

pub static CHECK: Icon = Icon {
    name: "check",
    view: 16.0,
    body: r#"<path d="M3.5 8.5L6.5 11.5L12.5 4.75" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static ALERT: Icon = Icon {
    name: "alert",
    view: 16.0,
    body: r#"<path d="M8 4.25V9" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/><circle cx="8" cy="11.75" r="1.05" fill="currentColor"/>"#,
};

pub static WRENCH: Icon = Icon {
    name: "wrench",
    view: 16.0,
    body: r#"<path d="M10.2 2.4A3.3 3.3 0 0 0 6.6 6.9L2.6 10.9A1.4 1.4 0 0 0 4.6 12.9L8.6 8.9A3.3 3.3 0 0 0 13.1 5.3L11.1 7.3L9.1 6.9L8.7 4.9Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/>"#,
};

pub static DISC: Icon = Icon {
    name: "disc",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.3" fill="none"/><circle cx="8" cy="8" r="1.6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 3.6A4.4 4.4 0 0 1 12.4 8" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" fill="none" opacity="0.6"/>"#,
};

pub static MOUNTAIN: Icon = Icon {
    name: "mountain",
    view: 16.0,
    body: r#"<path d="M1.5 13L5.6 6.2L7.6 9L10.2 4.5L14.5 13Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M9.1 6.4L10.2 4.5L11.3 6.4L10.2 7.2Z" fill="currentColor"/>"#,
};

pub static PLAY: Icon = Icon {
    name: "play",
    view: 16.0,
    body: r#"<path d="M5 3.2L12.6 8L5 12.8Z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>"#,
};

pub static REFRESH: Icon = Icon {
    name: "refresh",
    view: 16.0,
    body: r#"<path d="M13 8A5 5 0 1 1 11.5 4.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" fill="none"/><path d="M11.9 1.9V4.8H9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static BUILD: Icon = Icon {
    name: "build",
    view: 16.0,
    body: r#"<path d="M8 2.5V10M8 10L4.8 6.8M8 10L11.2 6.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M3 12.5H13" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
};

pub static ROCKET: Icon = Icon {
    name: "sparkle",
    view: 16.0,
    body: r#"<path d="M8 1.8L9.4 6.6L14.2 8L9.4 9.4L8 14.2L6.6 9.4L1.8 8L6.6 6.6Z" fill="currentColor"/>"#,
};

/// The header's view box: the shape stretches to the header, which keeps roughly this aspect.
const VIEW: (f32, f32) = (1000.0, 200.0);

fn star(x: f32, y: f32, r: f32) -> String {
    format!(
        "M{} {y} a{r} {r} 0 1 0 {} 0 a{r} {r} 0 1 0 {} 0Z",
        x - r,
        2.0 * r,
        -2.0 * r
    )
}

/// The colours of the header's scene: dusk or daytime.
pub struct Scenery {
    pub stars: Option<Color>,
    pub far: Color,
    pub mountain: Color,
    pub shade: Color,
    pub ridges: Color,
    pub snow: Color,
    pub snow_low: Color,
    /// The page's colour, which the near ridge runs into.
    pub ground: Color,
}

impl Scenery {
    pub fn new(dark: bool, ground: Color) -> Self {
        if dark {
            Self {
                stars: Some(oklcha(0.97, 0.02, 240.0, 0.55)),
                far: oklcha(0.47, 0.07, 280.0, 0.55),
                mountain: oklch(0.31, 0.055, 262.0),
                shade: oklcha(0.12, 0.04, 262.0, 0.42),
                ridges: oklcha(0.85, 0.12, 60.0, 0.35),
                snow: oklch(0.96, 0.02, 240.0),
                snow_low: oklch(0.93, 0.025, 240.0),
                ground,
            }
        } else {
            Self {
                stars: None,
                far: oklcha(0.8, 0.045, 235.0, 0.75),
                mountain: oklch(0.56, 0.075, 248.0),
                shade: oklcha(0.28, 0.07, 255.0, 0.28),
                ridges: oklcha(1.0, 0.0, 0.0, 0.55),
                snow: oklch(0.995, 0.004, 240.0),
                snow_low: oklch(0.97, 0.01, 240.0),
                ground,
            }
        }
    }
}

/// A mountain range with one three-peaked mountain in front, its peaks capped with snow, ending
/// in the page's colour at the bottom so it runs into the page under it.
pub fn mountains(c: &Scenery) -> Shape {
    let mut shape = Shape::new();
    if let Some(color) = c.stars {
        let stars = [
            (92.0, 22.0, 1.3),
            (188.0, 54.0, 0.9),
            (262.0, 16.0, 1.1),
            (356.0, 38.0, 0.8),
            (432.0, 12.0, 1.2),
            (515.0, 44.0, 0.9),
            (868.0, 20.0, 1.1),
            (936.0, 48.0, 0.8),
            (972.0, 14.0, 1.0),
            (604.0, 18.0, 0.8),
        ]
        .iter()
        .fold(String::new(), |mut d, &(x, y, r)| {
            d.push_str(&star(x, y, r));
            d
        });
        shape = shape.fill_svg(&stars, color);
    }
    shape
        // Distant range, hazy.
        .fill_svg(
            "M0 150L70 126L140 138L230 104L300 128L390 108L452 124L540 98L618 120L700 104L780 128\
             L868 106L940 124L1000 116L1000 200L0 200Z",
            c.far,
        )
        // The mountain and its three peaks.
        .fill_svg(
            "M380 200L540 120L590 86L622 106L680 38L738 96L790 74L840 112L912 150L1000 172L1000 200Z",
            c.mountain,
        )
        // The eastern faces, turned from the light.
        .fill_svg(
            "M590 86L622 106L610 140L596 128ZM680 38L738 96L768 150L700 156ZM790 74L840 112L880 156L806 140Z",
            c.shade,
        )
        // Light on the western ridges.
        .stroke_svg(
            "M540 120L590 86M622 106L680 38M738 96L790 74",
            1.2,
            rune::LineCap::Round,
            c.ridges,
        )
        // Snow caps.
        .fill_svg("M680 38L704 62L695 58L688 66L679 58L670 64L660 62Z", c.snow)
        .fill_svg("M590 86L612 100L604 97L598 102L590 96L582 101L569 100Z", c.snow_low)
        .fill_svg("M790 74L808 88L800 85L793 90L784 84L774 89L757 88Z", c.snow_low)
        // The near ridge.
        .fill_svg(
            "M0 200L0 166L120 150L230 172L330 158L460 180L560 166L700 186L820 170L1000 182L1000 200Z",
            c.ground,
        )
        .view_box(VIEW.0, VIEW.1)
}
