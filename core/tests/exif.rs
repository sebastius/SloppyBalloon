//! Locations in photos: found and taken out (tests/data, made with Pillow: a red square
//! taken "in Leiden", with an orientation that must stay).

use balloon_core::exif::{has_location, without_location};

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn locations() {
    for name in ["gps.jpg", "gps.png", "gps.webp", "gps.avif", "gps-xmp.jpg"] {
        let d = data(name);
        assert!(has_location(d.clone()), "{name} has a location");
        let clean = without_location(d.clone());
        assert!(!has_location(clean.clone()), "{name} has none after");
        // the orientation stays where it was in EXIF
        if !name.contains("xmp") {
            assert_eq!(clean.len(), d.len(), "{name}: same size");
            assert!(
                clean.windows(6).any(|w| w == b"Camera"),
                "{name}: the rest stays"
            );
        }
        if let Ok(dir) = std::env::var("BALLOON_EXIF_OUT") {
            std::fs::write(format!("{dir}/clean-{name}"), &clean).unwrap();
        }
    }
    let plain = data("plain.jpg");
    assert!(!has_location(plain.clone()));
    assert_eq!(without_location(plain.clone()), plain);
    // not a picture at all
    assert!(!has_location(b"hello".to_vec()));
    assert_eq!(without_location(b"hello".to_vec()), b"hello");
}

/// A file made so that taking out one XMP part would make the bytes around it into another
/// (found by fuzzing): nothing that names a place may be left.
#[test]
fn nested_xmp() {
    let d = data("exif-nested-xmp.jpg");
    assert!(has_location(d.clone()));
    let clean = without_location(d.clone());
    assert!(!has_location(clean.clone()));
    assert_eq!(clean.len(), d.len());
}

/// A HEIF whose item list is empty, without even its version (found by fuzzing): no panic.
#[test]
fn empty_heif_box() {
    let d = data("exif-empty-iinf.heic");
    let _ = has_location(d.clone());
    assert!(!has_location(without_location(d)));
}
