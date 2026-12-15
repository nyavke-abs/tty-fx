#[derive(Clone)]
pub struct Palette {
    pub stops: Vec<(u8, u8, u8)>,
}

pub const THEME_NAMES: &[&str] = &[
    "gruvbox",
    "catppuccin",
    "nord",
    "amber",
    "phosphor",
    "fire",
    "ocean",
];

impl Palette {
    pub fn from_theme(name: &str) -> Option<Self> {
        let stops = match name.to_ascii_lowercase().as_str() {
            "gruvbox" => vec![
                (40, 40, 40),
                (204, 36, 29),
                (215, 153, 33),
                (250, 189, 47),
                (251, 241, 199),
            ],
            "catppuccin" => vec![
                (30, 30, 46),
                (137, 180, 250),
                (203, 166, 247),
                (245, 194, 231),
                (205, 214, 244),
            ],
            "nord" => vec![
                (46, 52, 64),
                (94, 129, 172),
                (129, 161, 193),
                (136, 192, 208),
                (236, 239, 244),
            ],
            "amber" => vec![
                (24, 10, 0),
                (122, 56, 0),
                (217, 119, 6),
                (251, 191, 36),
                (254, 243, 199),
            ],
            "phosphor" => vec![
                (0, 18, 0),
                (0, 92, 26),
                (0, 179, 54),
                (51, 255, 102),
                (204, 255, 221),
            ],
            "fire" => vec![
                (0, 0, 0),
                (122, 12, 0),
                (217, 56, 0),
                (255, 140, 0),
                (255, 221, 85),
                (255, 255, 255),
            ],
            "ocean" => vec![
                (5, 19, 36),
                (10, 61, 98),
                (30, 136, 229),
                (77, 208, 225),
                (224, 247, 250),
            ],
            _ => return None,
        };
        Some(Self { stops })
    }

    // Build a monochrome dark-to-bright ramp when a single color is given.
    pub fn from_hex_list(items: &[String]) -> Result<Self, String> {
        if items.is_empty() {
            return Err("gradient cannot be empty".to_string());
        }
        let mut parsed = Vec::with_capacity(items.len());
        for raw in items {
            parsed.push(parse_hex(raw)?);
        }
        if parsed.len() == 1 {
            let (r, g, b) = parsed[0];
            let dark = (r / 8, g / 8, b / 8);
            let bright = (
                r.saturating_add((255 - r) / 2),
                g.saturating_add((255 - g) / 2),
                b.saturating_add((255 - b) / 2),
            );
            return Ok(Self {
                stops: vec![dark, (r, g, b), bright],
            });
        }
        Ok(Self { stops: parsed })
    }

    /// Warm-neutral dark-ink ramp designed for light terminal backgrounds.
    pub fn light_neutral() -> Self {
        Self {
            stops: vec![
                (112, 102, 108),
                (82, 72, 78),
                (52, 44, 50),
                (24, 18, 22),
            ],
        }
    }

    /// Rich dark-ink ramp for built-in scenes on light terminal backgrounds.
    pub fn for_light_scene() -> Self {
        Self {
            stops: vec![
                (118, 104, 110),
                (92, 62, 86),
                (48, 60, 104),
                (26, 38, 70),
                (20, 16, 24),
            ],
        }
    }

    pub fn sample(&self, t: f32) -> (u8, u8, u8) {
        let t = t.clamp(0.0, 1.0);
        let n = self.stops.len();
        if n == 1 {
            return self.stops[0];
        }
        let scaled = t * (n - 1) as f32;
        let i = (scaled.floor() as usize).min(n - 2);
        let frac = scaled - i as f32;
        let (r0, g0, b0) = self.stops[i];
        let (r1, g1, b1) = self.stops[i + 1];
        (
            lerp_u8(r0, r1, frac),
            lerp_u8(g0, g1, frac),
            lerp_u8(b0, b1, frac),
        )
    }

    /// Sample the palette, ensuring bright stops remain readable on light backgrounds.
    pub fn sample_for_bg(&self, t: f32, light_bg: bool) -> (u8, u8, u8) {
        let rgb = self.sample(t);
        if light_bg {
            adapt_for_light_bg(rgb)
        } else {
            rgb
        }
    }
}

/// Smoothly darken overly bright colors so explicit dark-oriented themes stay readable on light backgrounds.
pub fn adapt_for_light_bg(rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    let (r, g, b) = (rgb.0 as f32, rgb.1 as f32, rgb.2 as f32);
    let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
    const KNEE: f32 = 0.35;
    const CAP: f32 = 0.44;
    if luma <= KNEE {
        return rgb;
    }
    let target = KNEE + (CAP - KNEE) * ((luma - KNEE) / (1.0 - KNEE)).clamp(0.0, 1.0);
    let scale = target / luma;
    (
        (r * scale).round().clamp(0.0, 255.0) as u8,
        (g * scale).round().clamp(0.0, 255.0) as u8,
        (b * scale).round().clamp(0.0, 255.0) as u8,
    )
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round() as u8
}

pub fn parse_hex(input: &str) -> Result<(u8, u8, u8), String> {
    let s = input.trim().trim_start_matches('#');
    if s.len() == 3 {
        let r = u8::from_str_radix(&s[0..1], 16).map_err(|_| bad_hex(input))?;
        let g = u8::from_str_radix(&s[1..2], 16).map_err(|_| bad_hex(input))?;
        let b = u8::from_str_radix(&s[2..3], 16).map_err(|_| bad_hex(input))?;
        return Ok((r * 17, g * 17, b * 17));
    }
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).map_err(|_| bad_hex(input))?;
        let g = u8::from_str_radix(&s[2..4], 16).map_err(|_| bad_hex(input))?;
        let b = u8::from_str_radix(&s[4..6], 16).map_err(|_| bad_hex(input))?;
        return Ok((r, g, b));
    }
    Err(bad_hex(input))
}

fn bad_hex(input: &str) -> String {
    format!("invalid hex color '{input}', expected #rrggbb or #rgb")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perceived_luma((r, g, b): (u8, u8, u8)) -> f32 {
        (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
    }

    #[test]
    fn light_palettes_stay_high_contrast_across_range() {
        for pal in [Palette::light_neutral(), Palette::for_light_scene()] {
            for step in 0..=20 {
                let t = step as f32 / 20.0;
                let luma = perceived_luma(pal.sample(t));
                assert!(
                    luma <= 0.45,
                    "expected dark-ink luma <= 0.45 at t={t}, got {luma:.3}"
                );
            }
            assert!(perceived_luma(pal.sample(1.0)) < 0.12);
        }
    }

    #[test]
    fn adapt_for_light_bg_preserves_dark_and_darkens_bright() {
        let dark = (40, 40, 40);
        assert_eq!(adapt_for_light_bg(dark), dark);

        let white = adapt_for_light_bg((255, 255, 255));
        assert!(perceived_luma(white) <= 0.45);

        let mid = adapt_for_light_bg((160, 160, 160));
        assert!(perceived_luma(mid) <= perceived_luma(white));
    }

    #[test]
    fn all_themes_stay_readable_on_light_bg() {
        for name in THEME_NAMES {
            let pal = Palette::from_theme(name).expect("known theme");
            for step in 0..=10 {
                let t = step as f32 / 10.0;
                let rgb = pal.sample_for_bg(t, true);
                let luma = perceived_luma(rgb);
                assert!(
                    luma <= 0.45,
                    "theme {name} at t={t} had too high luma {luma:.3} ({rgb:?}) on light bg"
                );
            }
        }
    }
}
