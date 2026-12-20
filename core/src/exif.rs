//! Where a photo was taken: the GPS position some cameras and phones write into a picture
//! (EXIF, and XMP). Found in JPEG, PNG and WebP, and taken out before a picture is uploaded,
//! leaving the rest (the picture itself, its orientation) as it was.

/// The picture says where it was taken.
#[uniffi::export]
pub fn has_location(data: Vec<u8>) -> bool {
    let mut d = data;
    location(&mut d, false)
}

/// The picture without the place it was taken (unchanged when it has none, or when it is
/// not a JPEG, PNG or WebP).
#[uniffi::export]
pub fn without_location(data: Vec<u8>) -> Vec<u8> {
    let mut d = data;
    location(&mut d, true);
    d
}

/// Find (and with strip, remove) the location; whether there was one.
fn location(d: &mut Vec<u8>, strip: bool) -> bool {
    if d.starts_with(&[0xFF, 0xD8]) {
        jpeg(d, strip)
    } else if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(d, strip)
    } else if d.len() >= 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
        webp(d, strip)
    } else {
        false
    }
}

const EXIF_HEADER: &[u8] = b"Exif\0\0";
const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// XMP that names a place.
fn xmp_has_gps(x: &[u8]) -> bool {
    [&b"GPSLatitude"[..], b"GPSLongitude"]
        .iter()
        .any(|w| x.windows(w.len()).any(|s| s == *w))
}

fn jpeg(d: &mut Vec<u8>, strip: bool) -> bool {
    let mut found = false;
    let mut drop: Vec<(usize, usize)> = Vec::new();
    let mut i = 2;
    while i + 4 <= d.len() && d[i] == 0xFF {
        let marker = d[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            break; // the end, or the picture's data: no more metadata
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 || marker == 0xFF {
            i += if marker == 0xFF { 1 } else { 2 };
            continue;
        }
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        let (start, end) = (i + 4, i + 2 + len);
        if len < 2 || end > d.len() {
            break;
        }
        if marker == 0xE1 {
            if d[start..end].starts_with(EXIF_HEADER) {
                found |= tiff(&mut d[start + EXIF_HEADER.len()..end], strip);
            } else if d[start..end].starts_with(XMP_HEADER) && xmp_has_gps(&d[start..end]) {
                found = true;
                drop.push((i, end));
            }
        }
        i = end;
    }
    if strip {
        for (a, b) in drop.into_iter().rev() {
            d.drain(a..b);
        }
    }
    found
}

fn png(d: &mut Vec<u8>, strip: bool) -> bool {
    let mut found = false;
    let mut drop: Vec<(usize, usize)> = Vec::new();
    let mut i = 8;
    while i + 12 <= d.len() {
        let len = u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
        let (start, end) = (i + 8, i + 8 + len);
        if end + 4 > d.len() {
            break;
        }
        let kind: [u8; 4] = [d[i + 4], d[i + 5], d[i + 6], d[i + 7]];
        match &kind {
            b"eXIf" => {
                if tiff(&mut d[start..end], strip) {
                    found = true;
                    if strip {
                        let crc = crc32fast::hash(&d[i + 4..end]);
                        d[end..end + 4].copy_from_slice(&crc.to_be_bytes());
                    }
                }
            }
            b"iTXt" | b"tEXt" | b"zTXt" if xmp_has_gps(&d[start..end]) => {
                found = true;
                drop.push((i, end + 4));
            }
            b"IEND" => break,
            _ => {}
        }
        i = end + 4;
    }
    if strip {
        for (a, b) in drop.into_iter().rev() {
            d.drain(a..b);
        }
    }
    found
}

fn webp(d: &mut Vec<u8>, strip: bool) -> bool {
    let mut found = false;
    let mut drop: Vec<(usize, usize)> = Vec::new();
    let mut i = 12;
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes([d[i + 4], d[i + 5], d[i + 6], d[i + 7]]) as usize;
        let (start, end) = (i + 8, i + 8 + len);
        if end > d.len() {
            break;
        }
        match &d[i..i + 4] {
            b"EXIF" => {
                let skip = if d[start..end].starts_with(EXIF_HEADER) {
                    EXIF_HEADER.len()
                } else {
                    0
                };
                found |= tiff(&mut d[start + skip..end], strip);
            }
            b"XMP " if xmp_has_gps(&d[start..end]) => {
                found = true;
                drop.push((i, end + (len & 1)));
            }
            _ => {}
        }
        i = end + (len & 1); // chunks are padded to an even length
    }
    if strip && !drop.is_empty() {
        for (a, b) in drop.into_iter().rev() {
            d.drain(a..b.min(d.len()));
        }
        // the RIFF size, and the flags of an extended WebP no longer saying it has XMP
        let size = (d.len() - 8) as u32;
        d[4..8].copy_from_slice(&size.to_le_bytes());
        if d.len() > 20 && &d[12..16] == b"VP8X" {
            d[20] &= !0x04;
        }
    }
    found
}

/// EXIF's TIFF structure: is there a GPS position, and (strip) take it out in place, its
/// size unchanged: the GPS directory and its values zeroed, its entry gone from the first
/// directory.
fn tiff(t: &mut [u8], strip: bool) -> bool {
    if t.len() < 8 {
        return false;
    }
    let le = match &t[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return false,
    };
    let u16_at = |t: &[u8], at: usize| -> Option<usize> {
        let b = t.get(at..at + 2)?;
        Some(if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        } as usize)
    };
    let u32_at = |t: &[u8], at: usize| -> Option<usize> {
        let b = t.get(at..at + 4)?;
        Some(if le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        } as usize)
    };
    let Some(ifd0) = u32_at(t, 4) else {
        return false;
    };
    let Some(n) = u16_at(t, ifd0) else {
        return false;
    };
    if ifd0 + 2 + 12 * n + 4 > t.len() {
        return false;
    }
    let Some(k) = (0..n).find(|k| u16_at(t, ifd0 + 2 + 12 * k) == Some(0x8825)) else {
        return false;
    };
    let entry = ifd0 + 2 + 12 * k;
    let Some(gps) = u32_at(t, entry + 8) else {
        return false;
    };
    let m = u16_at(t, gps).unwrap_or(0);
    let gps_end = gps + 2 + 12 * m + 4;
    if gps_end > t.len() {
        return false;
    }
    // latitude (2) or longitude (4) with a value
    let found = (0..m).any(|j| {
        let e = gps + 2 + 12 * j;
        matches!(u16_at(t, e), Some(2) | Some(4)) && u32_at(t, e + 4).is_some_and(|c| c > 0)
    });
    if !strip {
        return found;
    }
    // the values kept outside the directory, then the directory
    for j in 0..m {
        let e = gps + 2 + 12 * j;
        let size = match u16_at(t, e) {
            Some(_) => match u16_at(t, e + 2) {
                Some(1 | 2 | 6 | 7) => 1,
                Some(3 | 8) => 2,
                Some(4 | 9 | 11) => 4,
                Some(5 | 10 | 12) => 8,
                _ => 0,
            },
            None => 0,
        };
        let total = size * u32_at(t, e + 4).unwrap_or(0);
        if total > 4
            && let Some(off) = u32_at(t, e + 8)
            && off + total <= t.len()
        {
            t[off..off + total].fill(0);
        }
    }
    t[gps..gps_end].fill(0);
    // the GPS entry out of the first directory: the ones after it (and the next
    // directory's offset) move up, and the count goes down
    let tail = ifd0 + 2 + 12 * n + 4;
    t.copy_within(entry + 12..tail, entry);
    t[tail - 12..tail].fill(0);
    let count = (n - 1) as u16;
    let bytes = if le {
        count.to_le_bytes()
    } else {
        count.to_be_bytes()
    };
    t[ifd0..ifd0 + 2].copy_from_slice(&bytes);
    found
}
