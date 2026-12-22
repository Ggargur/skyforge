//! The game's own `controlmap.txt` (needs `SKYRIM_DATA`).

use sky_game::controls::{CONTROLMAP_PATH, ControlMap, Device};
use sky_vfs::Vfs;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_defaults_are_the_games_own_bindings() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = std::path::PathBuf::from(data);
    let vfs = Vfs::builder()
        .archives(vec![data.join("Skyrim - Interface.bsa")])
        .build()
        .expect("vfs");
    let bytes = vfs.read(CONTROLMAP_PATH).expect("controlmap.txt");
    let parsed = ControlMap::parse(&String::from_utf8_lossy(&bytes));
    assert_eq!(parsed.contexts.len(), 18);
    assert_eq!(parsed, parsed.clone().or_defaults());
    for (context, defaults) in ControlMap::default().contexts.iter().enumerate() {
        for d in defaults {
            let found = parsed
                .context(context)
                .iter()
                .find(|b| b.event == d.event)
                .unwrap_or_else(|| panic!("{context}: no {}", d.event));
            // The file's menu contexts name more alternatives than some
            // defaults need (the lockpicking mouse column's references).
            for device in [Device::Keyboard, Device::Mouse] {
                let mut ours = d.chords(device).to_vec();
                let mut theirs = found.chords(device).to_vec();
                ours.sort();
                theirs.sort();
                assert_eq!(ours, theirs, "{context} {} {device:?}", d.event);
            }
        }
    }
    // Every gameplay event is in the defaults (but the debug ones).
    for b in parsed.context(0) {
        let debug = [
            "Move",
            "Look",
            "Screenshot",
            "Multi-Screenshot",
            "Console",
            "CameraPath",
        ];
        assert!(
            debug.contains(&b.event.as_str())
                || ControlMap::default()
                    .context(0)
                    .iter()
                    .any(|d| d.event == b.event),
            "{}",
            b.event
        );
    }
}
