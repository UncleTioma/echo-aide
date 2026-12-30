//! Original app icons and an album cover for the offline pictures, drawn from distances to simple
//! shapes: sharp at any render scale, no files, nobody's logo.

use echo_platform::icons::IconBitmap;

/// Side of an icon in pixels: four times its size on the bar.
const SIDE: u32 = 96;
/// Icons are described on a 24-unit square.
const UNITS: f32 = 24.0;
const WHITE: [f32; 3] = [255.0, 255.0, 255.0];

type P = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Folder,
    Terminal,
    Globe,
    Code,
    Note,
    Mail,
}

/// Distance to a line with round ends; below zero inside, as in every shape here.
fn line(p: P, a: P, b: P, width: f32) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy) - width / 2.0
}

fn block(p: P, center: P, half: P, radius: f32) -> f32 {
    let (x, y) = ((p.0 - center.0).abs() - half.0 + radius, (p.1 - center.1).abs() - half.1 + radius);
    x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - radius
}

fn disc(p: P, center: P, radius: f32) -> f32 {
    (p.0 - center.0).hypot(p.1 - center.1) - radius
}

/// The outline of an ellipse around the icon's centre.
fn oval(p: P, half: P, width: f32) -> f32 {
    let (x, y) = (p.0 - 12.0, p.1 - 12.0);
    let at = (x / half.0).hypot(y / half.1);
    let slope = (x / (half.0 * half.0)).hypot(y / (half.1 * half.1)).max(1e-4);
    (at * (at - 1.0) / slope).abs() - width / 2.0
}

impl Glyph {
    /// The tile's colour at its top and bottom.
    fn tile(self) -> [[f32; 3]; 2] {
        match self {
            Glyph::Folder => [[250.0, 190.0, 72.0], [236.0, 146.0, 32.0]],
            Glyph::Terminal => [[84.0, 94.0, 112.0], [48.0, 55.0, 70.0]],
            Glyph::Globe => [[74.0, 164.0, 250.0], [36.0, 108.0, 226.0]],
            Glyph::Code => [[152.0, 122.0, 250.0], [106.0, 74.0, 222.0]],
            Glyph::Note => [[250.0, 116.0, 154.0], [222.0, 62.0, 116.0]],
            Glyph::Mail => [[58.0, 200.0, 168.0], [22.0, 152.0, 132.0]],
        }
    }

    /// Distance to the white mark on the tile.
    fn mark(self, p: P) -> f32 {
        match self {
            Glyph::Folder => {
                let back = block(p, (9.0, 9.0), (3.0, 2.2), 1.0);
                back.min(block(p, (12.0, 13.0), (6.0, 4.3), 1.2))
            }
            Glyph::Terminal => {
                let arrow = line(p, (7.0, 8.4), (10.6, 12.0), 1.8).min(line(p, (10.6, 12.0), (7.0, 15.6), 1.8));
                arrow.min(line(p, (12.6, 15.6), (17.0, 15.6), 1.8))
            }
            Glyph::Globe => {
                let rings = oval(p, (6.2, 6.2), 1.4).min(oval(p, (2.7, 6.2), 1.3));
                rings.min(line(p, (6.2, 12.0), (17.8, 12.0), 1.3))
            }
            Glyph::Code => {
                let left = line(p, (8.6, 8.6), (5.4, 12.0), 1.7).min(line(p, (5.4, 12.0), (8.6, 15.4), 1.7));
                let right = line(p, (15.4, 8.6), (18.6, 12.0), 1.7).min(line(p, (18.6, 12.0), (15.4, 15.4), 1.7));
                left.min(right).min(line(p, (13.2, 7.6), (10.8, 16.4), 1.6))
            }
            Glyph::Note => {
                let heads = disc(p, (8.6, 16.2), 2.1).min(disc(p, (15.0, 14.8), 2.1));
                let stems = line(p, (10.0, 16.2), (10.0, 8.2), 1.4).min(line(p, (16.4, 14.8), (16.4, 6.8), 1.4));
                heads.min(stems).min(line(p, (10.2, 8.4), (16.2, 7.0), 2.2))
            }
            Glyph::Mail => {
                let flap = line(p, (6.4, 8.6), (12.0, 13.0), 1.2).min(line(p, (12.0, 13.0), (17.6, 8.6), 1.2));
                block(p, (12.0, 12.0), (6.4, 4.7), 1.3).max(-flap)
            }
        }
    }

    pub fn image(self) -> echo_gfx::Image {
        let b = self.bitmap();
        echo_gfx::Image::from_pbgra(b.width, b.height, b.bgra)
    }

    pub fn bitmap(self) -> IconBitmap {
        let step = UNITS / SIDE as f32;
        let covered = |distance: f32| (0.5 - distance / step).clamp(0.0, 1.0);
        let [top, bottom] = self.tile();
        let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let p = ((x as f32 + 0.5) * step, (y as f32 + 0.5) * step);
                let tile = covered(block(p, (12.0, 12.0), (10.75, 10.75), 5.2));
                push(&mut pixels, mix(mix(top, bottom, p.1 / UNITS), WHITE, covered(self.mark(p))), tile);
            }
        }
        IconBitmap { width: SIDE, height: SIDE, bgra: pixels }
    }
}

/// One drawn from `pixel`: the colour and the cover of a point, given what a distance covers.
fn drawn(pixel: impl Fn(P, &dyn Fn(f32) -> f32) -> ([f32; 3], f32)) -> IconBitmap {
    let step = UNITS / SIDE as f32;
    let covered = |distance: f32| (0.5 - distance / step).clamp(0.0, 1.0);
    let mut bgra = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for i in 0..SIDE * SIDE {
        let (color, alpha) = pixel((((i % SIDE) as f32 + 0.5) * step, ((i / SIDE) as f32 + 0.5) * step), &covered);
        push(&mut bgra, color, alpha);
    }
    IconBitmap { width: SIDE, height: SIDE, bgra }
}

/// A sheet of paper with a coloured band: a document of some type.
pub fn sheet(band: [f32; 3]) -> IconBitmap {
    drawn(|p, covered| {
        let page = block(p, (12.0, 12.0), (7.6, 10.2), 1.6);
        // The upper right corner is folded.
        let fold = (p.0 - p.1 - 9.6) * std::f32::consts::FRAC_1_SQRT_2;
        let mut color = mix([158.0, 166.0, 182.0], [250.0, 251.0, 253.0], covered(page.max(fold) + 0.8));
        color = mix(color, [196.0, 203.0, 216.0], covered(block(p, (17.4, 4.0), (2.4, 2.4), 0.8)));
        for (y, half) in [(9.6, 4.6), (12.2, 3.4)] {
            color = mix(color, [198.0, 204.0, 214.0], covered(block(p, (7.4 + half, y), (half, 0.5), 0.5)));
        }
        color = mix(color, band, covered(block(p, (12.0, 17.4), (4.8, 1.9), 0.9)));
        (color, covered(page.max(fold)))
    })
}

pub fn folder() -> IconBitmap {
    drawn(|p, covered| {
        let back = block(p, (7.4, 6.6), (5.2, 2.4), 1.4).min(block(p, (12.0, 12.0), (9.8, 6.8), 1.6));
        let front = block(p, (12.0, 13.4), (9.8, 6.4), 1.6);
        let color = mix([228.0, 156.0, 30.0], [252.0, 200.0, 84.0], covered(front));
        (color, covered(back.min(front)))
    })
}

/// A plain round icon.
pub fn dot(color: [u8; 3]) -> echo_gfx::Image {
    let step = UNITS / SIDE as f32;
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for i in 0..SIDE * SIDE {
        let p = (((i % SIDE) as f32 + 0.5) * step, ((i / SIDE) as f32 + 0.5) * step);
        push(&mut pixels, color.map(f32::from), (0.5 - disc(p, (12.0, 12.0), 11.4) / step).clamp(0.0, 1.0));
    }
    echo_gfx::Image::from_pbgra(SIDE, SIDE, pixels)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// One premultiplied BGRA pixel.
fn push(pixels: &mut Vec<u8>, [r, g, b]: [f32; 3], alpha: f32) {
    pixels.extend([b, g, r, 255.0].map(|v| (v * alpha).round() as u8));
}

/// A lighthouse at dusk: the cover of the made-up track.
pub fn cover() -> echo_gfx::Image {
    const SIZE: u32 = 256;
    let step = UNITS / SIZE as f32;
    let covered = |distance: f32| (0.5 - distance / step).clamp(0.0, 1.0);
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = ((x as f32 + 0.5) * step, (y as f32 + 0.5) * step);
            let mut color = mix([60.0, 52.0, 120.0], [250.0, 142.0, 110.0], (p.1 / 18.0).min(1.0));
            color = mix(color, [255.0, 214.0, 150.0], covered(disc(p, (6.8, 13.6), 3.2)));
            // The tower narrows upwards: two leaning edges and a flat top.
            let half = 1.3 + (p.1 - 7.0) * 0.09;
            let tower = ((p.0 - 16.0).abs() - half).max(7.0 - p.1);
            color = mix(color, [250.0, 244.0, 236.0], covered(tower));
            color = mix(color, [214.0, 74.0, 84.0], covered(tower.max((p.1 - 11.6).abs() - 1.1)));
            color = mix(color, [255.0, 226.0, 128.0], covered(block(p, (16.0, 5.9), (1.0, 1.1), 0.3)));
            color = mix(color, [44.0, 40.0, 84.0], covered(block(p, (16.0, 4.5), (1.5, 0.5), 0.4)));
            color = mix(color, [44.0, 40.0, 84.0], covered(block(p, (16.0, 7.1), (1.9, 0.35), 0.3)));
            for (level, height, shade) in [(18.0, 0.5, [70.0, 74.0, 150.0]), (20.2, 0.6, [48.0, 50.0, 112.0])] {
                let wave = level + height * (p.0 * 0.9 + level).sin();
                color = mix(color, shade, covered(wave - p.1));
            }
            push(&mut pixels, color, 1.0);
        }
    }
    echo_gfx::Image::from_pbgra(SIZE, SIZE, pixels)
}
