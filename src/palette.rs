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

    // Если передан один цвет, строим монохромный градиент от тени к свету.
    pub fn from_hex_list(items: &[String]) -> Result<Self, String> {
        if items.is_empty() {
            return Err("градиент не может быть пустым".to_string());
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
    format!("неверный hex-цвет '{input}', нужен формат #rrggbb или #rgb")
}
