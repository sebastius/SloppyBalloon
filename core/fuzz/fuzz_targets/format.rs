//! IRC formatting codes (colours, bold, ...) in a message: split into spans, stripped,
//! and cut into pieces that fit a line. Nothing may panic or hang.
#![no_main]

use balloon_core::format::{format_spans, split_utf8, strip};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&limit, rest)) = data.split_first() else { return };
    let text = String::from_utf8_lossy(rest).into_owned();
    let _ = format_spans(text.clone());
    let _ = strip(text.clone());
    let pieces = split_utf8(text, limit as u32 + 1);
    for p in pieces {
        assert!(p.len() <= limit as usize + 1 || p.chars().count() == 1);
    }
});
