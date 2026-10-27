//! What the crosshair looks like, its per-game looks, and drawing it into pixels.

use std::collections::BTreeMap;
use std::path::Path;

pub const SHAPES: &[&str] = &["Cross", "Dot", "Circle", "T", "Cross and dot"];
pub const COLOURS: &[&str] = &["Green", "Red", "Cyan", "Yellow", "White", "Magenta"];
const RGB: [[u8; 3]; 6] = [[0, 255, 96], [255, 48, 48], [0, 230, 255], [255, 230, 0], [255, 255, 255], [255, 64, 255]];
pub const SHOW: &[&str] = &["Always", "In full screen", "Games with their own look"];

pub const SIZE: (i32, i32) = (2, 40);
pub const GAP: (i32, i32) = (0, 20);
pub const THICK: (i32, i32) = (1, 6);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub shape: usize,
    pub colour: usize,
    /// Arm length, pixels.
    pub size: i32,
    /// Space between the centre and each arm, pixels.
    pub gap: i32,
    pub thick: i32,
    /// A one-pixel dark edge, so it reads on bright scenes.
    pub outline: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look { shape: 0, colour: 0, size: 8, gap: 4, thick: 2, outline: true }
    }
}

impl Look {
    fn set(&mut self, k: &str, v: &str) {
        let n: i32 = v.parse().unwrap_or(0);
        match k {
            "shape" => self.shape = (n.max(0) as usize).min(SHAPES.len() - 1),
            "colour" => self.colour = (n.max(0) as usize).min(COLOURS.len() - 1),
            "size" => self.size = n.clamp(SIZE.0, SIZE.1),
            "gap" => self.gap = n.clamp(GAP.0, GAP.1),
            "thick" => self.thick = n.clamp(THICK.0, THICK.1),
            "outline" => self.outline = v == "1",
            _ => {}
        }
    }

    fn write(&self, out: &mut String) {
        out.push_str(&format!(
            "shape={}\ncolour={}\nsize={}\ngap={}\nthick={}\noutline={}\n",
            self.shape, self.colour, self.size, self.gap, self.thick, self.outline as u8
        ));
    }

    /// Half the side of the square that holds it, pixels.
    pub fn reach(&self) -> i32 {
        self.gap + self.size + self.thick + 3
    }

    /// Premultiplied BGRA pixels, `2 * reach() + 1` square, the crosshair's centre in the middle.
    pub fn pixels(&self) -> (Vec<u32>, i32) {
        let r = self.reach();
        let side = 2 * r + 1;
        // Odd widths centre on a pixel, even ones on a pixel edge, so lines stay crisp.
        let c = r as f32 + if self.thick % 2 == 1 { 0.5 } else { 0.0 };
        let [cr, cg, cb] = RGB[self.colour];
        let mut px = vec![0u32; (side * side) as usize];
        for y in 0..side {
            for x in 0..side {
                let d = self.distance(x as f32 + 0.5 - c, y as f32 + 0.5 - c);
                let a = (0.5 - d).clamp(0.0, 1.0);
                let edge = if self.outline { (1.5 - d).clamp(0.0, 1.0) } else { 0.0 };
                let alpha = a + (1.0 - a) * edge;
                if alpha <= 0.0 {
                    continue;
                }
                let ch = |v: u8| (v as f32 * a) as u32;
                px[(y * side + x) as usize] = ((alpha * 255.0) as u32) << 24 | ch(cr) << 16 | ch(cg) << 8 | ch(cb);
            }
        }
        (px, side)
    }

    /// Signed distance from (x, y), relative to the centre, to the shape's edge.
    fn distance(&self, x: f32, y: f32) -> f32 {
        let t = self.thick as f32 / 2.0;
        let (g, s) = (self.gap as f32, self.size as f32);
        let arm = |cx: f32, cy: f32, hw: f32, hh: f32| boxed(x - cx, y - cy, hw, hh);
        let mid = g + s / 2.0;
        let right = arm(mid, 0.0, s / 2.0, t);
        let left = arm(-mid, 0.0, s / 2.0, t);
        let down = arm(0.0, mid, t, s / 2.0);
        let up = arm(0.0, -mid, t, s / 2.0);
        let dot = |r: f32| (x * x + y * y).sqrt() - r;
        match self.shape {
            0 => right.min(left).min(down).min(up),
            1 => dot((s / 4.0).max(1.5)),
            2 => ((x * x + y * y).sqrt() - (g + s / 2.0 + 2.0)).abs() - t,
            3 => right.min(left).min(down),
            _ => right.min(left).min(down).min(up).min(dot(t.max(1.0))),
        }
    }

    pub fn rgb_hex(&self) -> String {
        let [r, g, b] = RGB[self.colour];
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// Signed distance to a box of half-size (hw, hh) at the origin.
fn boxed(x: f32, y: f32, hw: f32, hh: f32) -> f32 {
    let (dx, dy) = (x.abs() - hw, y.abs() - hh);
    (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0)
}

/// The usual look, each game's own look keyed by its exe (lower case), and when to show.
#[derive(Default, PartialEq, Debug)]
pub struct Looks {
    pub default: Look,
    pub games: BTreeMap<String, Look>,
    pub show: usize,
}

impl Looks {
    pub fn parse(text: &str) -> Self {
        let mut l = Looks::default();
        let mut game: Option<String> = None;
        for line in text.lines() {
            let line = line.trim();
            if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let name = name.to_lowercase();
                l.games.insert(name.clone(), l.default);
                game = Some(name);
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match &game {
                Some(g) => l.games.get_mut(g).map(|look| look.set(k, v)).unwrap_or(()),
                None if k == "show" => l.show = v.parse::<usize>().unwrap_or(0).min(SHOW.len() - 1),
                None => l.default.set(k, v),
            }
        }
        l
    }

    pub fn text(&self) -> String {
        let mut out = format!("show={}\n", self.show);
        self.default.write(&mut out);
        for (name, look) in &self.games {
            out.push_str(&format!("[{name}]\n"));
            look.write(&mut out);
        }
        out
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map(|t| Looks::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, self.text()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    /// The look for `game` (its own, or the usual one).
    pub fn for_game(&self, game: Option<&str>) -> Look {
        game.and_then(|g| self.games.get(g)).copied().unwrap_or(self.default)
    }

    /// The look edits apply to while `game` is in front.
    pub fn editing(&mut self, game: Option<&str>) -> &mut Look {
        match game.filter(|g| self.games.contains_key(*g)) {
            Some(g) => self.games.get_mut(g).unwrap(),
            None => &mut self.default,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_round_trip() {
        let mut l = Looks { show: 2, ..Default::default() };
        l.default.size = 12;
        l.games.insert("valorant.exe".into(), Look { shape: 1, colour: 2, ..Default::default() });
        let back = Looks::parse(&l.text());
        assert_eq!(back, l);
        assert_eq!(back.for_game(Some("valorant.exe")).shape, 1);
        assert_eq!(back.for_game(Some("other.exe")).size, 12);
        assert_eq!(back.for_game(None).size, 12);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let l = Looks::parse("size=999\nthick=-3\nshape=42\nshow=9\n");
        assert_eq!((l.default.size, l.default.thick, l.default.shape, l.show), (SIZE.1, THICK.0, SHAPES.len() - 1, SHOW.len() - 1));
    }

    #[test]
    fn draws_a_solid_centre_for_a_dot_and_a_hollow_one_for_a_cross() {
        let dot = Look { shape: 1, outline: false, ..Default::default() };
        let (px, side) = dot.pixels();
        let mid = (side / 2 * side + side / 2) as usize;
        assert_eq!(px[mid] >> 24, 255);
        let cross = Look { outline: false, ..Default::default() };
        let (px, side) = cross.pixels();
        assert_eq!(px[(side / 2 * side + side / 2) as usize], 0);
        // Something is drawn on the right arm.
        let r = cross.reach();
        let arm = (r * side + r + cross.gap + cross.size / 2) as usize;
        assert!(px[arm] >> 24 > 200);
    }
}
