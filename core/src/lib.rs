//! The page's processing, on RGBA pixels (4 bytes per pixel, as a canvas `ImageData` holds them).
//! Nothing here knows about the web: the same code runs natively under relax and in the browser.

pub mod activity;
pub mod gource;
pub mod timeline;

/// Luma (Rec. 601) into R, G and B; alpha kept.
pub fn grayscale(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let y = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114 + 500) / 1000;
        p[0] = y as u8;
        p[1] = y as u8;
        p[2] = y as u8;
    }
}

/// 255 - each colour channel; alpha kept.
pub fn invert(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        p[0] = 255 - p[0];
        p[1] = 255 - p[1];
        p[2] = 255 - p[2];
    }
}

/// Adds `delta` (-255..=255) to each colour channel, clamped; alpha kept.
pub fn brightness(px: &mut [u8], delta: i32) {
    let delta = delta.clamp(-255, 255);
    for p in px.chunks_exact_mut(4) {
        for c in &mut p[..3] {
            *c = (*c as i32 + delta).clamp(0, 255) as u8;
        }
    }
}

/// The filters the page offers, by the number the JS passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Grayscale,
    Invert,
    Brightness(i32),
}

impl Filter {
    pub fn from_code(code: u32, amount: i32) -> Option<Filter> {
        match code {
            0 => Some(Filter::Grayscale),
            1 => Some(Filter::Invert),
            2 => Some(Filter::Brightness(amount)),
            _ => None,
        }
    }

    pub fn apply(self, px: &mut [u8]) {
        match self {
            Filter::Grayscale => grayscale(px),
            Filter::Invert => invert(px),
            Filter::Brightness(d) => brightness(px, d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grayscale_keeps_alpha_and_equalises_channels() {
        let mut px = [255, 0, 0, 7, 0, 255, 0, 9];
        grayscale(&mut px);
        assert_eq!(px, [76, 76, 76, 7, 150, 150, 150, 9]);
    }

    #[test]
    fn invert_twice_is_identity() {
        let orig = [1, 2, 3, 4, 200, 100, 50, 255];
        let mut px = orig;
        invert(&mut px);
        assert_eq!(px, [254, 253, 252, 4, 55, 155, 205, 255]);
        invert(&mut px);
        assert_eq!(px, orig);
    }

    #[test]
    fn brightness_clamps() {
        let mut px = [250, 10, 128, 0];
        brightness(&mut px, 20);
        assert_eq!(px, [255, 30, 148, 0]);
        brightness(&mut px, -1000);
        assert_eq!(px, [0, 0, 0, 0]);
    }

    #[test]
    fn unknown_filter_code_is_none() {
        assert_eq!(Filter::from_code(9, 0), None);
        assert_eq!(Filter::from_code(2, -5), Some(Filter::Brightness(-5)));
    }
}
