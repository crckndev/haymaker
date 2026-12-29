//! Ready-made looks for titles and captions.

use edit::model::*;

pub struct Title {
    pub name: &'static str,
    pub text: &'static str,
    pub style: TextStyle,
    pub enter: Option<MotionKind>,
    pub leave: Option<MotionKind>,
    pub always: Option<MotionKind>,
}

fn color(hex: u32) -> Fill {
    Fill::Color(Color::hex(hex))
}

fn outline(hex: u32, width: f32) -> Option<Outline> {
    Some(Outline {
        color: Color::hex(hex),
        width,
    })
}

fn soft_shadow(strength: u8) -> Option<Shadow> {
    Some(Shadow {
        color: Color::rgba(0, 0, 0, strength),
        blur: 0.22,
        x: 0.,
        y: 0.06,
    })
}

/// A shadow with hard edges, like in old posters.
fn block_shadow(hex: u32, by: f32) -> Option<Shadow> {
    Some(Shadow {
        color: Color::hex(hex),
        blur: 0.,
        x: by,
        y: by,
    })
}

fn style(font: &str, weight: u16, size: f32, fill: Fill) -> TextStyle {
    TextStyle {
        font: font.into(),
        weight,
        size,
        fill,
        ..Default::default()
    }
}

pub fn titles() -> Vec<Title> {
    let title = |name, text, style| Title {
        name,
        text,
        style,
        enter: Some(MotionKind::Fade),
        leave: Some(MotionKind::Fade),
        always: None,
    };
    vec![
        title(
            "Plain",
            "Your text",
            style("Segoe UI", 700, 0.09, color(0xffffff)),
        ),
        Title {
            enter: Some(MotionKind::Pop),
            ..title(
                "Ace",
                "ACE",
                TextStyle {
                    italic: true,
                    outline: outline(0x140a02, 0.07),
                    shadow: soft_shadow(170),
                    ..style(
                        "Segoe UI Black",
                        900,
                        0.2,
                        Fill::Gradient(Color::hex(0xffe14a), Color::hex(0xff5a1f), 90.),
                    )
                },
            )
        },
        Title {
            enter: Some(MotionKind::Drop),
            ..title(
                "Headline",
                "NO WAY",
                TextStyle {
                    caps: true,
                    outline: outline(0x000000, 0.09),
                    ..style("Impact", 400, 0.17, color(0xffffff))
                },
            )
        },
        Title {
            enter: Some(MotionKind::SlideRight),
            ..title(
                "Label",
                "ROUND 14",
                TextStyle {
                    caps: true,
                    shadow: None,
                    plate: Some(Plate {
                        color: Color::hex(0xffd21f),
                        padding: 0.32,
                        corner: 0.18,
                    }),
                    spacing: 0.04,
                    ..style("Bahnschrift", 700, 0.07, color(0x15130a))
                },
            )
        },
        Title {
            always: Some(MotionKind::Blink),
            ..title(
                "Neon",
                "clutch",
                TextStyle {
                    glow: Some(Glow {
                        color: Color::hex(0xff2bd6),
                        size: 0.5,
                    }),
                    shadow: None,
                    ..style("Segoe UI", 600, 0.13, color(0xffe3fa))
                },
            )
        },
        Title {
            enter: Some(MotionKind::Blur),
            ..title(
                "Ice",
                "1 v 4",
                TextStyle {
                    glow: Some(Glow {
                        color: Color::hex(0x2aa8ff),
                        size: 0.42,
                    }),
                    shadow: None,
                    ..style(
                        "Segoe UI Black",
                        900,
                        0.14,
                        Fill::Gradient(Color::hex(0xffffff), Color::hex(0x7fd0ff), 90.),
                    )
                },
            )
        },
        Title {
            enter: Some(MotionKind::Stretch),
            ..title(
                "Cinema",
                "THE COMEBACK",
                TextStyle {
                    caps: true,
                    spacing: 0.34,
                    shadow: soft_shadow(140),
                    ..style("Segoe UI", 300, 0.075, color(0xf4efe6))
                },
            )
        },
        Title {
            enter: Some(MotionKind::Type),
            leave: None,
            ..title(
                "Terminal",
                "> mission start",
                TextStyle {
                    align: Align::Left,
                    shadow: None,
                    plate: Some(Plate {
                        color: Color::rgba(4, 10, 6, 205),
                        padding: 0.4,
                        corner: 0.08,
                    }),
                    ..style("Consolas", 400, 0.055, color(0x52f08a))
                },
            )
        },
        Title {
            enter: Some(MotionKind::Pop),
            always: Some(MotionKind::Wiggle),
            ..title(
                "Comic",
                "BRO WHAT",
                TextStyle {
                    outline: outline(0xffffff, 0.12),
                    shadow: soft_shadow(120),
                    ..style("Comic Sans MS", 700, 0.13, color(0x1a1a1a))
                },
            )
        },
        Title {
            enter: Some(MotionKind::SlideUp),
            ..title(
                "Poster",
                "TOP PLAY",
                TextStyle {
                    caps: true,
                    shadow: block_shadow(0xe5243b, 0.07),
                    ..style("Arial Black", 900, 0.13, color(0xffffff))
                },
            )
        },
        Title {
            enter: Some(MotionKind::Words),
            ..title(
                "Quote",
                "“I had him one shot”",
                TextStyle {
                    italic: true,
                    shadow: soft_shadow(150),
                    ..style("Georgia", 400, 0.075, color(0xfff6de))
                },
            )
        },
        Title {
            enter: Some(MotionKind::Zoom),
            always: Some(MotionKind::Beat),
            ..title(
                "Gold",
                "WINNER",
                TextStyle {
                    caps: true,
                    outline: outline(0x3b2503, 0.05),
                    shadow: soft_shadow(190),
                    spacing: 0.06,
                    ..style(
                        "Bahnschrift",
                        700,
                        0.15,
                        Fill::Gradient(Color::hex(0xfff3b0), Color::hex(0xc98a12), 90.),
                    )
                },
            )
        },
        Title {
            enter: Some(MotionKind::SlideLeft),
            ..title(
                "Lower third",
                "Player name\nTeam or rank",
                TextStyle {
                    align: Align::Left,
                    line: 1.3,
                    shadow: None,
                    plate: Some(Plate {
                        color: Color::rgba(15, 16, 20, 220),
                        padding: 0.5,
                        corner: 0.2,
                    }),
                    ..style("Segoe UI", 600, 0.05, color(0xffffff))
                },
            )
        },
        Title {
            always: Some(MotionKind::Float),
            ..title(
                "Handwritten",
                "good times",
                TextStyle {
                    shadow: soft_shadow(130),
                    ..style("Segoe Print", 400, 0.1, color(0xffffff))
                },
            )
        },
        Title {
            enter: Some(MotionKind::Fade),
            ..title(
                "Outline",
                "OVERTIME",
                TextStyle {
                    caps: true,
                    outline: outline(0xffffff, 0.035),
                    shadow: None,
                    spacing: 0.05,
                    ..style(
                        "Segoe UI Black",
                        900,
                        0.15,
                        Fill::Color(Color::rgba(255, 255, 255, 0)),
                    )
                },
            )
        },
        Title {
            enter: Some(MotionKind::Spin),
            ..title(
                "Sticker text",
                "GG",
                TextStyle {
                    outline: outline(0xffffff, 0.14),
                    shadow: soft_shadow(150),
                    ..style(
                        "Segoe UI Black",
                        900,
                        0.2,
                        Fill::Gradient(Color::hex(0x7a5cff), Color::hex(0xff5ab4), 45.),
                    )
                },
            )
        },
    ]
}

/// Looks for captions. In most of them the word that is being spoken stands out.
pub fn captions() -> Vec<(&'static str, TextStyle)> {
    let bold = |size: f32| TextStyle {
        width: 0.72,
        shadow: soft_shadow(170),
        ..style("Segoe UI Black", 900, size, color(0xffffff))
    };
    let spoken = |hex: u32, plate: Option<u32>, grow: f32| {
        Some(Spoken {
            color: Color::hex(hex),
            plate: plate.map(Color::hex),
            grow,
        })
    };
    vec![
        (
            "Word box",
            TextStyle {
                spoken: spoken(0x15130a, Some(0xffd21f), 1.),
                ..bold(0.062)
            },
        ),
        (
            "Highlight",
            TextStyle {
                outline: outline(0x000000, 0.08),
                spoken: spoken(0x57f06d, None, 1.08),
                caps: true,
                ..bold(0.066)
            },
        ),
        (
            "Plain",
            TextStyle {
                weight: 600,
                font: "Segoe UI".into(),
                ..bold(0.05)
            },
        ),
        (
            "Dark box",
            TextStyle {
                weight: 600,
                font: "Segoe UI".into(),
                shadow: None,
                plate: Some(Plate {
                    color: Color::rgba(0, 0, 0, 175),
                    padding: 0.34,
                    corner: 0.2,
                }),
                spoken: spoken(0xffd21f, None, 1.),
                ..bold(0.05)
            },
        ),
        (
            "Loud",
            TextStyle {
                font: "Impact".into(),
                weight: 400,
                caps: true,
                outline: outline(0x000000, 0.1),
                spoken: spoken(0xff4a3d, None, 1.18),
                ..bold(0.085)
            },
        ),
        (
            "Soft glow",
            TextStyle {
                glow: Some(Glow {
                    color: Color::hex(0x6d5cff),
                    size: 0.4,
                }),
                shadow: None,
                spoken: spoken(0xc9c2ff, None, 1.05),
                ..bold(0.06)
            },
        ),
    ]
}
