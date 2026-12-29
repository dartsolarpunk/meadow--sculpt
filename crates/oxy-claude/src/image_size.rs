//! The size Claude reads an image at.
//!
//! Claude downscales an image that is over its limits, and coordinates it
//! reports are then in the smaller image. The app sends viewport snapshots
//! already at the size Claude would use and says how its pixels map to the
//! viewport's, so a screen-space stroke Claude asks for lands where it means.
//! Limits for current models (high-resolution tier): long edge 2576 px,
//! 4784 visual tokens, one token per started 28×28 tile.

pub const MAX_EDGE: u32 = 2576;
pub const MAX_TOKENS: u32 = 4784;
const TILE: u32 = 28;

fn fits(w: u32, h: u32, max_edge: u32, max_tokens: u32) -> bool {
    w.div_ceil(TILE) * TILE <= max_edge
        && h.div_ceil(TILE) * TILE <= max_edge
        && w.div_ceil(TILE) * h.div_ceil(TILE) <= max_tokens
}

/// Round half to even, as the API does.
fn round_even(x: f64) -> u32 {
    let r = x.round();
    let r = if (x - x.trunc()).abs() == 0.5 && r % 2.0 != 0.0 { r - x.signum() } else { r };
    r.max(0.0) as u32
}

/// The largest aspect-preserving size that fits the limits (the size the
/// API resizes to). Unchanged when the image already fits.
pub fn resized_size(width: u32, height: u32, max_edge: u32, max_tokens: u32) -> (u32, u32) {
    let (width, height) = (width.max(1), height.max(1));
    if fits(width, height, max_edge, max_tokens) {
        return (width, height);
    }
    if height > width {
        let (h, w) = resized_size(height, width, max_edge, max_tokens);
        return (w, h);
    }
    let aspect = f64::from(width) / f64::from(height);
    let (mut lo, mut hi) = (1u32, width);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if fits(mid, round_even(f64::from(mid) / aspect).max(1), max_edge, max_tokens) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo, round_even(f64::from(lo) / aspect).max(1))
}

/// [`resized_size`] with the current models' limits.
pub fn snapshot_size(width: u32, height: u32) -> (u32, u32) {
    resized_size(width, height, MAX_EDGE, MAX_TOKENS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_documented_examples() {
        // Standard tier examples from the vision docs.
        assert_eq!(resized_size(1920, 1080, 1568, 1568), (1456, 819));
        assert_eq!(resized_size(1075, 1520, 1568, 1568), (924, 1307));
        assert_eq!(resized_size(800, 600, 1568, 1568), (800, 600));
        let (w, h) = snapshot_size(2560, 1600);
        assert!(fits(w, h, MAX_EDGE, MAX_TOKENS) && w <= 2560 && h <= 1600);
    }
}
