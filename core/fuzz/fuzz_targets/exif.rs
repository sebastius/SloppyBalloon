//! A picture someone is about to upload: does it say where it was taken, and the same
//! picture without that. Nothing may panic or hang, whatever the file holds.
#![no_main]

use balloon_core::exif::{has_location, without_location};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = has_location(data.to_vec());
    let clean = without_location(data.to_vec());
    // what we send on must not say where it was taken
    if has_location(clean.clone()) {
        panic!("location left in");
    }
});
