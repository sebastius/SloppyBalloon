//! One line from an IRC server, as the core takes it in: parsed, its tags and parameters
//! used the way the connection uses them. Nothing may panic or hang.
#![no_main]

use balloon_core::format::{format_spans, strip};
use balloon_core::ignore::{glob, mask_for};
use balloon_core::proto::{parse, server_time, ISupport};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let line = String::from_utf8_lossy(data).into_owned();
    let Some(m) = parse(line) else { return };
    if let Some(t) = m.tags.get("time") {
        let _ = server_time(t.clone());
    }
    let isup = ISupport::new();
    if m.command == "005" {
        isup.update(m.params.clone());
    }
    for p in &m.params {
        let _ = format_spans(p.clone());
        let _ = strip(p.clone());
        let _ = isup.split_prefix(p.clone());
        let _ = isup.is_channel(p.clone());
        let _ = isup.lower(p.clone());
    }
    if let Some(prefix) = &m.prefix {
        let mask = mask_for(prefix);
        let _ = glob(&mask, prefix);
    }
});
