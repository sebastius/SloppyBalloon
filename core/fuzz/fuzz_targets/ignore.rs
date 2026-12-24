//! An ignore mask against who someone is (nick!user@host): the mask is typed by the user,
//! the prefix comes from the server. Nothing may panic, and a match must stay quick.
#![no_main]

use balloon_core::ignore::{glob, ignored, mask_for};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let s = String::from_utf8_lossy(data);
    let (pattern, text) = s.split_once('\n').unwrap_or((&s, ""));
    let _ = glob(pattern, text);
    let mask = mask_for(pattern);
    let _ = ignored(&[mask, pattern.to_string()], text, |t| t.to_lowercase());
});
