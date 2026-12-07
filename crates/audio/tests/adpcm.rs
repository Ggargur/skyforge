//! ADPCM WAVs made with FFmpeg (`adpcm_ima_wav`, `adpcm_ms` encoders), with
//! FFmpeg's own decode as the 16-bit reference (`*.pcm`): our output must
//! match it sample for sample.

fn check(name: &str) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let wav = std::fs::read(dir.join(format!("{name}.wav"))).unwrap();
    let reference: Vec<i16> = std::fs::read(dir.join(format!("{name}.pcm")))
        .unwrap()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    let info = sky_audio::probe(&wav).unwrap();
    let clip = sky_audio::decode(&wav).unwrap();
    assert_eq!(clip.samples.len(), reference.len(), "{name}");
    assert_eq!(info.frames, clip.frames(), "{name}");
    for (i, (a, b)) in clip.samples.iter().zip(&reference).enumerate() {
        assert_eq!((a * 32768.0) as i16, *b, "{name} sample {i}");
    }
}

#[test]
fn ima_adpcm_mono_matches_ffmpeg() {
    check("ima_mono");
}

#[test]
fn ima_adpcm_stereo_matches_ffmpeg() {
    check("ima_stereo");
}

#[test]
fn ms_adpcm_stereo_matches_ffmpeg() {
    check("ms_stereo");
}
