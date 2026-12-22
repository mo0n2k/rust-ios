/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Profile pictures: one of the presets built in (res/avatars), one from
//! the player's [FOLDER], or one of the player's
//! own, cropped to a square. The chosen one is saved as [FILE] (a SIZE x SIZE
//! PNG) in the launcher folder and handed to the game (`TOUCHHLE_AVATAR`),
//! which shows it in the watermark.

use std::path::Path;

pub const FILE: &str = "profile_avatar.png";
pub const SIZE: u32 = 128;

/// A straight-alpha RGBA picture.
pub struct Pic {
    pub w: u32,
    pub h: u32,
    pub px: Vec<[u8; 4]>,
}

/// The preset pictures (made for this launcher), built into it.
const PRESET_PNGS: [&[u8]; 36] = [
    include_bytes!("../../res/avatars/bandit-01.png"),
    include_bytes!("../../res/avatars/bandit-02.png"),
    include_bytes!("../../res/avatars/bandit-03.png"),
    include_bytes!("../../res/avatars/bandit-04.png"),
    include_bytes!("../../res/avatars/bandit-05.png"),
    include_bytes!("../../res/avatars/bandit-06.png"),
    include_bytes!("../../res/avatars/bandit-07.png"),
    include_bytes!("../../res/avatars/bandit-08.png"),
    include_bytes!("../../res/avatars/bandit-09.png"),
    include_bytes!("../../res/avatars/bandit-10.png"),
    include_bytes!("../../res/avatars/bandit-11.png"),
    include_bytes!("../../res/avatars/bandit-12.png"),
    include_bytes!("../../res/avatars/bandit-13.png"),
    include_bytes!("../../res/avatars/bandit-14.png"),
    include_bytes!("../../res/avatars/bandit-15.png"),
    include_bytes!("../../res/avatars/bandit-16.png"),
    include_bytes!("../../res/avatars/bandit-17.png"),
    include_bytes!("../../res/avatars/bandit-18.png"),
    include_bytes!("../../res/avatars/bandit-19.png"),
    include_bytes!("../../res/avatars/bandit-20.png"),
    include_bytes!("../../res/avatars/bandit-21.png"),
    include_bytes!("../../res/avatars/bandit-22.png"),
    include_bytes!("../../res/avatars/bandit-23.png"),
    include_bytes!("../../res/avatars/bandit-24.png"),
    include_bytes!("../../res/avatars/bandit-25.png"),
    include_bytes!("../../res/avatars/bandit-26.png"),
    include_bytes!("../../res/avatars/bandit-27.png"),
    include_bytes!("../../res/avatars/bandit-28.png"),
    include_bytes!("../../res/avatars/bandit-29.png"),
    include_bytes!("../../res/avatars/bandit-30.png"),
    include_bytes!("../../res/avatars/bandit-31.png"),
    include_bytes!("../../res/avatars/bandit-32.png"),
    include_bytes!("../../res/avatars/bandit-33.png"),
    include_bytes!("../../res/avatars/bandit-34.png"),
    include_bytes!("../../res/avatars/bandit-35.png"),
    include_bytes!("../../res/avatars/bandit-36.png"),
];

/// The folder in the launcher folder with the player's own set of pictures.
/// Every PNG or JPG in it is offered after the presets.
pub const FOLDER: &str = "profile_pictures";
const MOST: usize = 120;

/// The pictures to choose from, as SIZE x SIZE squares, each with the name
/// kept in the settings.
pub fn choices(base: &Path) -> Vec<(String, Pic)> {
    let square = |p: Pic| {
        let mut c = Crop::new(shrink(p, 1024));
        c.clamp();
        c.render(SIZE)
    };
    let mut out: Vec<(String, Pic)> = PRESET_PNGS
        .iter()
        .enumerate()
        .filter_map(|(i, png)| Some((format!("p{i}"), square(decode(png).ok()?))))
        .collect();
    let mut files: Vec<_> = std::fs::read_dir(base.join(FOLDER))
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|f| {
            f.extension().is_some_and(|e| {
                ["png", "jpg", "jpeg"].contains(&e.to_string_lossy().to_lowercase().as_str())
            })
        })
        .collect();
    files.sort();
    for f in files.into_iter().take(MOST) {
        if let Ok(p) = load(&f) {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            out.push((format!("file:{name}"), square(p)));
        }
    }
    out
}

/// Reads a PNG or JPEG.
pub fn load(path: &Path) -> Result<Pic, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read it: {e}"))?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<Pic, String> {
    let img = touchHLE::image::Image::from_bytes(bytes)
        .map_err(|_| "Not a picture this can read (use PNG or JPG).".to_string())?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("The picture is empty.".into());
    }
    let px = img
        .pixels()
        .chunks_exact(4)
        .map(|p| {
            let a = p[3];
            if a == 0 {
                [0, 0, 0, 0]
            } else {
                let un = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                [un(p[0]), un(p[1]), un(p[2]), a]
            }
        })
        .collect();
    Ok(Pic { w, h, px })
}

/// Shrinks a big picture so its short side is at most `max`, so cropping it
/// stays quick.
pub fn shrink(p: Pic, max: u32) -> Pic {
    let short = p.w.min(p.h);
    if short <= max {
        return p;
    }
    let f = max as f32 / short as f32;
    let (w, h) = (
        ((p.w as f32 * f) as u32).max(1),
        ((p.h as f32 * f) as u32).max(1),
    );
    // A crop of the whole picture, rendered at the new size.
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let (sx0, sy0) = ((x as f32 / f) as u32, (y as f32 / f) as u32);
            let sx1 = (((x + 1) as f32 / f).ceil() as u32).clamp(sx0 + 1, p.w);
            let sy1 = (((y + 1) as f32 / f).ceil() as u32).clamp(sy0 + 1, p.h);
            let mut sum = [0u32; 4];
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let q = p.px[(sy * p.w + sx) as usize];
                    for k in 0..4 {
                        sum[k] += q[k] as u32;
                    }
                }
            }
            let n = (sx1 - sx0) * (sy1 - sy0);
            out.push(sum.map(|s| (s / n) as u8));
        }
    }
    Pic { w, h, px: out }
}

/// Saves a SIZE x SIZE picture as the profile picture.
pub fn save(base: &Path, pic: &Pic) -> Result<(), String> {
    // touchHLE's images are premultiplied.
    let bytes: Vec<u8> = pic
        .px
        .iter()
        .flat_map(|p| {
            let a = p[3] as u32;
            let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
            [m(p[0]), m(p[1]), m(p[2]), p[3]]
        })
        .collect();
    let png = touchHLE::image::Image::from_pixel_vec(bytes, (pic.w, pic.h)).to_png();
    std::fs::write(base.join(FILE), png).map_err(|e| e.to_string())
}

/// A picture being cropped to a square: which part is kept.
pub struct Crop {
    pub src: Pic,
    /// 1 = the whole short side; up to 4 = a quarter of it.
    pub zoom: f32,
    /// Centre of the kept square, in source pixels.
    pub cx: f32,
    pub cy: f32,
}

impl Crop {
    pub fn new(src: Pic) -> Crop {
        let (cx, cy) = (src.w as f32 / 2.0, src.h as f32 / 2.0);
        Crop {
            src,
            zoom: 1.0,
            cx,
            cy,
        }
    }

    /// Side of the kept square, in source pixels.
    pub fn side(&self) -> f32 {
        self.src.w.min(self.src.h) as f32 / self.zoom
    }

    /// Keeps the square inside the picture.
    pub fn clamp(&mut self) {
        let half = self.side() / 2.0;
        self.cx = self.cx.clamp(half, self.src.w as f32 - half);
        self.cy = self.cy.clamp(half, self.src.h as f32 - half);
    }

    /// The kept square at `n` x `n` (box filtered).
    pub fn render(&self, n: u32) -> Pic {
        let side = self.side();
        let (x0, y0) = (self.cx - side / 2.0, self.cy - side / 2.0);
        let step = side / n as f32;
        let mut px = Vec::with_capacity((n * n) as usize);
        for y in 0..n {
            for x in 0..n {
                let sx0 = (x0 + x as f32 * step) as u32;
                let sy0 = (y0 + y as f32 * step) as u32;
                let sx1 = ((x0 + (x + 1) as f32 * step).ceil() as u32).clamp(sx0 + 1, self.src.w);
                let sy1 = ((y0 + (y + 1) as f32 * step).ceil() as u32).clamp(sy0 + 1, self.src.h);
                let (sx0, sy0) = (sx0.min(self.src.w - 1), sy0.min(self.src.h - 1));
                let mut sum = [0u32; 4];
                let mut cnt = 0u32;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let p = self.src.px[(sy * self.src.w + sx) as usize];
                        let a = p[3] as u32;
                        for k in 0..3 {
                            sum[k] += p[k] as u32 * a;
                        }
                        sum[3] += a;
                        cnt += 1;
                    }
                }
                px.push(if sum[3] == 0 {
                    [0, 0, 0, 0]
                } else {
                    [
                        (sum[0] / sum[3]) as u8,
                        (sum[1] / sum[3]) as u8,
                        (sum[2] / sum[3]) as u8,
                        (sum[3] / cnt.max(1)) as u8,
                    ]
                });
            }
        }
        Pic { w: n, h: n, px }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_square_and_differ() {
        let dir = std::env::temp_dir().join(format!("thle-pics-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(FOLDER)).unwrap();
        std::fs::write(dir.join(FOLDER).join("Mine.PNG"), PRESET_PNGS[3]).unwrap();
        std::fs::write(dir.join(FOLDER).join("notes.txt"), "no").unwrap();
        std::fs::write(dir.join(FOLDER).join("broken.png"), "no").unwrap();
        let all = choices(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(all.len(), PRESET_PNGS.len() + 1);
        assert_eq!(all.last().unwrap().0, "file:Mine.PNG");
        for (i, (name, p)) in all.iter().enumerate() {
            assert_eq!((p.w, p.h), (SIZE, SIZE), "{name}");
            if i > 0 {
                assert_ne!(p.px, all[0].1.px, "{name}");
            }
        }
    }

    #[test]
    fn crop_stays_inside() {
        let src = Pic {
            w: 300,
            h: 100,
            px: vec![[10, 20, 30, 255]; 300 * 100],
        };
        let mut c = Crop::new(src);
        c.cx = -50.0;
        c.zoom = 2.0;
        c.clamp();
        assert_eq!((c.side(), c.cx), (50.0, 25.0));
        let out = c.render(SIZE);
        assert_eq!(out.px.len(), (SIZE * SIZE) as usize);
        assert_eq!(out.px[0], [10, 20, 30, 255]);
    }
}
