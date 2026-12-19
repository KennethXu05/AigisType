//! AT2 codec and optional headless session engine.
#[cfg(feature = "native")]
mod peer;
pub mod wire;
#[cfg(feature = "native")]
pub use peer::*;
pub const MAX_FRAME: usize = 65_536;
pub const MAX_TEXT: usize = 1_500;
pub const MAX_BODY: usize = 32_768;

pub fn text_length(frame_bytes: usize) -> Option<usize> {
    (5..=MAX_FRAME)
        .contains(&frame_bytes)
        .then(|| 4 + (4 * frame_bytes).div_ceil(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_at1_spec_11_1() {
        for (overhead, limit, short) in [(62, 1060, 127), (242, 880, 367)] {
            assert_eq!(text_length(overhead + 30), Some(short));
            assert_eq!(text_length(overhead + limit), Some(MAX_TEXT));
            assert_eq!(text_length(overhead + limit + 1), Some(1502));
        }
        assert_eq!(text_length(53), Some(75));
        assert_eq!(text_length(usize::MAX), None);
    }
}
