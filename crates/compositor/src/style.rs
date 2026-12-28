//! Backgrounds and canvas shapes offered in the editor.

/// Gradient backgrounds.
pub const GRADIENTS: &[(&str, [u32; 2])] = &[
    ("Ocean", [0x2C67FF, 0x9E62FF]),
    ("Dusk", [0xF727C3, 0x4870FF]),
    ("Mint", [0x17EAD9, 0x6078EA]),
    ("Sunrise", [0xFF8A00, 0xFD4060]),
    ("Lagoon", [0x77E7FD, 0x58FFC1]),
    ("Lemon", [0xFCF792, 0x5CFDC3]),
    ("Candy", [0xF7CDE1, 0x97F7F5]),
    ("Night", [0x102762, 0x16171A]),
    ("Violet", [0xBB28FF, 0x0148FF]),
    ("Ember", [0xFF110D, 0xFF6A00]),
];

/// Solid background colours.
pub const SOLIDS: &[u32] = &[
    0xFFFFFF, 0xF2EFE9, 0xFFD166, 0x06D6A0, 0x118AB2, 0x7B61FF, 0xEF476F, 0x1F2430, 0x0B0C10,
];

/// Canvas ratios: plain ratios, then social-network presets.
pub const RATIOS: &[(&str, Option<(f32, f32)>)] = &[
    ("Auto", None),
    ("16:9", Some((16.0, 9.0))),
    ("1:1", Some((1.0, 1.0))),
    ("4:3", Some((4.0, 3.0))),
    ("9:16", Some((9.0, 16.0))),
    ("YouTube (16:9)", Some((16.0, 9.0))),
    ("YouTube (9:16)", Some((9.0, 16.0))),
    ("TikTok (9:16)", Some((9.0, 16.0))),
    ("X Landscape (16:9)", Some((16.0, 9.0))),
    ("X Square (1:1)", Some((1.0, 1.0))),
    ("LinkedIn Landscape Wide (16:9)", Some((16.0, 9.0))),
    ("LinkedIn Landscape (4:3)", Some((4.0, 3.0))),
    ("LinkedIn Square (1:1)", Some((1.0, 1.0))),
    ("Facebook Horizontal (16:9)", Some((16.0, 9.0))),
    ("Facebook Vertical (4:5)", Some((4.0, 5.0))),
    ("Facebook Square (1:1)", Some((1.0, 1.0))),
    ("Instagram Landscape (16:9)", Some((16.0, 9.0))),
    ("Instagram Story (9:16)", Some((9.0, 16.0))),
    ("Instagram Square (1:1)", Some((1.0, 1.0))),
];

/// Red, green and blue of a 0xRRGGBB colour.
pub fn canvas_rgb(c: u32) -> (u8, u8, u8) {
    ((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
