//! A sky for the patch view (no GPU needed): wherever the renderer left a pixel empty (alpha 0) the
//! host fills it with a vertical gradient that matches the distance fog, so the far edge of the
//! surface melts into the sky and no rim or sagging horizon shows.

use glam::Vec3;

/// The camera as the renderer sees it (the same numbers as `PatchProjection::from_screen`).
#[derive(Clone, Copy, Debug)]
pub struct SkyView {
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub focal_px: f32,
    /// Principal point in pixels from the top-left of the image.
    pub center_px: [f32; 2],
    /// Which way is up in the world (`Vec3::Z` for Forge).
    pub world_up: Vec3,
}

/// Sky colours (linear 0..1, written straight into the 8-bit image like the surface shader does).
#[derive(Clone, Copy, Debug)]
pub struct SkyColors {
    /// At and below the horizon. This is also the fog colour, so they must be the same.
    pub horizon: [f32; 3],
    /// Straight up.
    pub zenith: [f32; 3],
}

impl Default for SkyColors {
    fn default() -> Self {
        Self { horizon: HORIZON, zenith: ZENITH }
    }
}

/// Hazy pale blue at the horizon (also the world's fog colour).
pub const HORIZON: [f32; 3] = [0.70, 0.78, 0.86];
/// Deeper blue overhead.
pub const ZENITH: [f32; 3] = [0.20, 0.38, 0.68];

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Sky colour for a ray elevation (`sin` of the angle above the horizon, -1..1).
pub fn sky_color(elevation_sin: f32, c: &SkyColors) -> [f32; 3] {
    // Rises quickly from the haze: about 60% of the way to the zenith colour at 30 degrees up.
    let t = smooth(elevation_sin.max(0.0).powf(0.6));
    [0, 1, 2].map(|k| c.horizon[k] + (c.zenith[k] - c.horizon[k]) * t)
}

/// Fills every empty pixel (alpha 0) of an RGBA8 image with the sky.
pub fn fill_sky(rgba: &mut [u8], width: u32, height: u32, view: &SkyView, colors: &SkyColors) {
    if width == 0 || height == 0 || rgba.len() < (width * height * 4) as usize || view.focal_px <= 0.0 {
        return;
    }
    let (fx, fz) = (view.forward.dot(view.world_up), view.up.dot(view.world_up));
    let rz = view.right.dot(view.world_up);
    let inv_f = 1.0 / view.focal_px;
    let mut row_cache = [0u8; 3];
    let mut last_key = u32::MAX;
    for y in 0..height {
        let dy = (view.center_px[1] - (y as f32 + 0.5)) * inv_f; // up is positive
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            if rgba[i + 3] != 0 {
                continue;
            }
            let dx = ((x as f32 + 0.5) - view.center_px[0]) * inv_f;
            let len = (1.0 + dx * dx + dy * dy).sqrt();
            let s = (fx + fz * dy + rz * dx) / len;
            // Sky colour changes slowly: reuse the last colour while the elevation sits in the same 1/512 step.
            let key = ((s.clamp(-1.0, 1.0) + 1.0) * 256.0) as u32;
            if key != last_key {
                let c = sky_color(s, colors);
                row_cache = [0, 1, 2].map(|k| (c[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                last_key = key;
            }
            rgba[i..i + 3].copy_from_slice(&row_cache);
            rgba[i + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level_view() -> SkyView {
        SkyView { right: Vec3::X, up: Vec3::Z, forward: Vec3::Y, focal_px: 100.0, center_px: [50.0, 50.0], world_up: Vec3::Z }
    }

    fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    #[test]
    fn horizon_is_the_fog_colour_and_the_zenith_is_deeper() {
        let c = SkyColors::default();
        assert_eq!(sky_color(0.0, &c), c.horizon);
        assert_eq!(sky_color(-0.7, &c), c.horizon, "below the horizon stays haze");
        let up = sky_color(1.0, &c);
        for k in 0..3 {
            assert!((up[k] - c.zenith[k]).abs() < 1e-5);
        }
        assert!(sky_color(0.5, &c)[0] < sky_color(0.1, &c)[0], "red falls as the sky gets bluer");
    }

    #[test]
    fn only_empty_pixels_are_filled_and_the_sky_gets_darker_upwards() {
        let (w, h) = (100u32, 100u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        // A solid pixel that must stay as it is.
        let i = ((60 * w + 10) * 4) as usize;
        img[i..i + 4].copy_from_slice(&[9, 8, 7, 255]);
        fill_sky(&mut img, w, h, &level_view(), &SkyColors::default());
        assert_eq!(px(&img, w, 10, 60), [9, 8, 7, 255]);
        let top = px(&img, w, 50, 0);
        let mid = px(&img, w, 50, 50);
        assert_eq!(top[3], 255);
        assert!(top[0] < mid[0] && top[2] <= 255, "top {top:?} mid {mid:?}");
        // The horizon row (the principal point row) is the fog colour.
        let want = HORIZON.map(|v| (v * 255.0 + 0.5) as u8);
        assert_eq!(&mid[..3], &want[..]);
    }

    #[test]
    fn looking_up_shows_more_sky_colour_than_looking_down() {
        let (w, h) = (64u32, 64u32);
        let mut up_view = level_view();
        up_view.center_px = [32.0, 32.0];
        // Pitched 45 degrees up.
        let (s, c) = (0.5f32.sqrt(), 0.5f32.sqrt());
        up_view.forward = Vec3::new(0.0, c, s);
        up_view.up = Vec3::new(0.0, -s, c);
        let mut img = vec![0u8; (w * h * 4) as usize];
        fill_sky(&mut img, w, h, &up_view, &SkyColors::default());
        let centre = px(&img, w, 32, 32);
        assert!(centre[0] < HORIZON[0].mul_add(255.0, 0.5) as u8 - 20, "{centre:?}");
    }

    #[test]
    fn bad_input_is_left_alone() {
        let mut img = vec![0u8; 16];
        fill_sky(&mut img, 2, 2, &SkyView { focal_px: 0.0, ..level_view() }, &SkyColors::default());
        assert!(img.iter().all(|b| *b == 0));
        fill_sky(&mut img, 100, 100, &level_view(), &SkyColors::default()); // buffer too small
        assert!(img.iter().all(|b| *b == 0));
    }
}
