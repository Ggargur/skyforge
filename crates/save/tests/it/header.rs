//! What the header holds for a save list and the save's card.

use sky_save::{MAX_SCREENSHOT_SIDE, SaveGame, SaveInfo, Screenshot};

fn picture(width: u32, height: u32) -> Screenshot {
    let rgb = (0..width * height * 3).map(|i| (i % 251) as u8).collect();
    Screenshot { width, height, rgb }
}

fn save(screenshot: Option<Screenshot>) -> SaveGame {
    SaveGame {
        info: SaveInfo {
            description: "quicksave".into(),
            game_days: 2.5,
            name: "Ashe".into(),
            race: "Nord".into(),
            play_seconds: 3_723,
            screenshot,
            ..SaveInfo::default()
        },
        ..SaveGame::default()
    }
}

fn written(screenshot: Option<Screenshot>) -> Vec<u8> {
    sky_save::write_with_plugins(&save(screenshot), &["Skyrim.esm"])
}

fn info(bytes: &[u8]) -> SaveInfo {
    sky_save::read_info(bytes).expect("info")
}

/// `bytes` with the header blob changed by `change` and its length and CRC
/// put right.
fn with_header(bytes: &[u8], change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let mut header = bytes[24..24 + len].to_vec();
    change(&mut header);
    let mut crc = flate2::Crc::new();
    crc.update(&header);
    let mut out = bytes[..16].to_vec();
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(crc.sum().to_le_bytes());
    out.extend(&header);
    out.extend(&bytes[24 + len..]);
    out
}

/// Where the `SHOT` section's tag is in the header.
fn shot_at(header: &[u8]) -> usize {
    header
        .windows(4)
        .position(|w| w == b"SHOT")
        .expect("a SHOT section")
}

#[test]
fn the_header_keeps_the_picture_the_race_and_the_time_played() {
    let shot = picture(320, 192);
    let got = info(&written(Some(shot.clone())));
    assert_eq!(got.screenshot, Some(shot));
    assert_eq!((got.race.as_str(), got.play_seconds), ("Nord", 3_723));
}

#[test]
fn a_save_without_a_picture_has_none() {
    let bytes = written(None);
    assert!(!bytes.windows(4).any(|w| w == b"SHOT"));
    assert_eq!(info(&bytes).screenshot, None);
}

#[test]
fn a_picture_the_reader_would_refuse_is_not_written() {
    let side = MAX_SCREENSHOT_SIDE;
    let mut short = picture(4, 4);
    short.rgb.pop();
    for bad in [picture(0, 4), picture(4, 0), picture(side + 1, 1), short] {
        let bytes = written(Some(bad));
        assert!(!bytes.windows(4).any(|w| w == b"SHOT"));
    }
    assert!(info(&written(Some(picture(side, 1)))).screenshot.is_some());
}

#[test]
fn a_broken_picture_leaves_the_rest_of_the_header() {
    let bytes = written(Some(picture(8, 8)));
    // Sizes its data does not have, among them ones that would overflow.
    for (w, h) in [(8, 9), (0, 8), (u32::MAX, u32::MAX), (4096, 4096)] {
        let broken = with_header(&bytes, |header| {
            let at = shot_at(header);
            // The tag, the version and the data's length (two bytes).
            let data = at + 4 + 1 + 2;
            let mut leb = Vec::new();
            for mut v in [w, h] {
                loop {
                    let b = (v & 0x7F) as u8;
                    v >>= 7;
                    leb.push(if v == 0 { b } else { b | 0x80 });
                    if v == 0 {
                        break;
                    }
                }
            }
            let new_len = leb.len() + 8 * 8 * 3;
            header.splice(data..data + 2, leb);
            header[at + 5] = (new_len & 0x7F) as u8 | 0x80;
            header[at + 6] = (new_len >> 7) as u8;
        });
        let got = info(&broken);
        assert_eq!(got.screenshot, None, "{w}x{h}");
        assert_eq!(got.name, "Ashe");
    }
    // A newer build's picture is passed over too.
    let newer = with_header(&bytes, |header| {
        let at = shot_at(header);
        header[at + 4] = 9;
    });
    assert_eq!(info(&newer).screenshot, None);
}

#[test]
fn two_pictures_make_the_file_corrupt() {
    let bytes = written(Some(picture(8, 8)));
    let doubled = with_header(&bytes, |header| {
        let at = shot_at(header);
        // `SHOT` is the header's second section, `PLUG` follows it.
        let end = header.windows(4).position(|w| w == b"PLUG").unwrap();
        let again = header[at..end].to_vec();
        header.extend(again);
    });
    assert!(sky_save::read_info(&doubled).is_err());
}

#[test]
fn the_header_alone_reads_the_same_as_the_whole_file() {
    let bytes = written(Some(picture(320, 192)));
    let len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let mut reader = std::io::Cursor::new(&bytes);
    let got = sky_save::read_info_from(&mut reader).expect("info");
    assert_eq!(got, info(&bytes));
    assert_eq!(reader.position(), 24 + len as u64, "the body is not read");
    // A cut header and a length past the limit are refused.
    assert!(sky_save::read_info_from(&bytes[..20 + len]).is_err());
    let mut huge = bytes.clone();
    huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(sky_save::read_info_from(&huge[..]).is_err());
}
