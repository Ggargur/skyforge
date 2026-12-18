//! Every vanilla sound decodes. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-audio --test real_data -- --ignored --nocapture`
//!
//! With `ffmpeg` on the `PATH`, a sample of the xWMA and FUZ files is also
//! compared with FFmpeg's decode (length and samples).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sky_audio::Kind;
use sky_bsa::Archive;

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

#[derive(Default)]
struct Tally {
    files: BTreeMap<&'static str, usize>,
    seconds: BTreeMap<&'static str, f64>,
    decode: BTreeMap<&'static str, Duration>,
    failures: Vec<String>,
    /// Files decoding fewer frames than `dpds` says.
    short: usize,
    longest: (f64, String),
}

fn kind_name(k: Kind, audio: Kind) -> &'static str {
    match (k, audio) {
        (Kind::Wav, _) => "wav",
        (Kind::Xwm, _) => "xwm",
        (Kind::Fuz, Kind::Xwm) => "fuz (xwm)",
        (Kind::Fuz, _) => "fuz (wav)",
    }
}

#[test]
#[ignore]
fn every_vanilla_sound_decodes() {
    let dir = data_dir();
    let tally = Mutex::new(Tally::default());
    for name in ["Skyrim - Sounds.bsa", "Skyrim - Voices_en0.bsa"] {
        let archive = Archive::open(dir.join(name)).expect("archive");
        let entries: Vec<_> = archive
            .files()
            .filter(|e| {
                let p = e.path();
                p.ends_with(".wav") || p.ends_with(".xwm") || p.ends_with(".fuz")
            })
            .collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|s| {
            for part in entries.chunks(entries.len().div_ceil(threads).max(1)) {
                let archive = &archive;
                let tally = &tally;
                s.spawn(move || {
                    for e in part {
                        let bytes = archive.read(e).expect("read");
                        let path = e.path();
                        let result = sky_audio::probe(&bytes).and_then(|info| {
                            let t = Instant::now();
                            let clip = sky_audio::decode(&bytes)?;
                            Ok((info, clip, t.elapsed()))
                        });
                        let mut t = tally.lock().unwrap();
                        match result {
                            Err(err) => t.failures.push(format!("{path}: {err}")),
                            Ok((info, clip, took)) => {
                                let k = kind_name(info.kind, info.audio);
                                let secs = clip.seconds();
                                // A few hundred FUZ decode one WMA frame
                                // (512..2048 samples) short of their `dpds`
                                // total, as FFmpeg does too.
                                let short = info.frames.saturating_sub(clip.frames());
                                if short > 0 {
                                    t.short += 1;
                                }
                                let sane = clip.frames() <= info.frames
                                    && short <= 2048
                                    && secs > 0.0
                                    && secs < 600.0
                                    && clip.samples.iter().all(|s| s.is_finite() && s.abs() < 4.0);
                                if !sane {
                                    t.failures.push(format!(
                                        "{path}: {} frames decoded, {} expected, {secs:.2} s",
                                        clip.frames(),
                                        info.frames
                                    ));
                                }
                                *t.files.entry(k).or_default() += 1;
                                *t.seconds.entry(k).or_default() += secs;
                                *t.decode.entry(k).or_default() += took;
                                if secs > t.longest.0 {
                                    t.longest = (secs, path.to_string());
                                }
                            }
                        }
                    }
                });
            }
        });
    }
    let t = tally.into_inner().unwrap();
    for (k, n) in &t.files {
        let secs = t.seconds[k];
        let took = t.decode[k];
        println!(
            "{k:10} {n:6} files, {:8.0} s of audio, decoded in {took:.2?} ({:.0}x real time per core)",
            secs,
            secs / took.as_secs_f64().max(1e-9)
        );
    }
    println!("longest: {:.1} s {}", t.longest.0, t.longest.1);
    println!(
        "{} files decode one WMA frame short of their dpds total",
        t.short
    );
    for f in t.failures.iter().take(20) {
        println!("FAIL {f}");
    }
    assert!(t.failures.is_empty(), "{} failures", t.failures.len());
    assert!(t.files.get("wav").copied().unwrap_or(0) > 5000);
    assert!(t.files.get("xwm").copied().unwrap_or(0) > 250);
    assert!(t.files.get("fuz (xwm)").copied().unwrap_or(0) > 70_000);
}

fn ffmpeg_f32(path: &std::path::Path) -> Option<Vec<f32>> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(path)
        .args(["-f", "f32le", "-"])
        .output()
        .ok()?;
    out.status.success().then(|| {
        out.stdout
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    })
}

#[test]
#[ignore]
fn xwm_matches_ffmpeg() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        println!("ffmpeg not found: skipped");
        return;
    }
    let dir = data_dir();
    let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/audio-real-data");
    std::fs::create_dir_all(&scratch).unwrap();
    let mut compared = 0;
    for (name, ext, every) in [
        ("Skyrim - Sounds.bsa", ".xwm", 9),
        ("Skyrim - Voices_en0.bsa", ".fuz", 1500),
    ] {
        let archive = Archive::open(dir.join(name)).expect("archive");
        // One of the files a frame short of its `dpds` total, too.
        let short = "sound/voice/skyrim.esm/femaleyoungeager/dialoguewi__0003856c_1.fuz";
        let picked = archive
            .files()
            .filter(|e| e.path().ends_with(ext))
            .step_by(every)
            .chain(archive.get(short).filter(|_| ext == ".fuz"));
        for e in picked {
            let bytes = archive.read(e).unwrap();
            let ours = sky_audio::decode(&bytes).unwrap();
            // FFmpeg reads the xWMA inside a FUZ.
            let audio = match sky_audio::sniff(&bytes) {
                Some(Kind::Fuz) => sky_audio::fuz::Fuz::parse(&bytes).unwrap().audio.to_vec(),
                _ => bytes.to_vec(),
            };
            let f = scratch.join("x.xwm");
            std::fs::write(&f, &audio).unwrap();
            let theirs = ffmpeg_f32(&f).expect("ffmpeg decode");
            assert_eq!(ours.samples.len(), theirs.len(), "{}", e.path());
            let (mut err, mut sig) = (0f64, 0f64);
            for (a, b) in ours.samples.iter().zip(&theirs) {
                err += f64::from(a - b).powi(2);
                sig += f64::from(*b).powi(2);
            }
            let rel = err / sig.max(1e-9);
            assert!(rel < 1e-9, "{}: relative error {rel:e}", e.path());
            compared += 1;
        }
    }
    println!("{compared} files match FFmpeg");
    assert!(compared > 50);
}

/// Every FUZ of the vanilla voice archives (the base game's and the
/// DLC's) has lip data that parses (humanoid grids); the creature ones
/// (8 slots) and the empty ones are the only others, and a humanoid
/// animation ends near its audio.
#[test]
#[ignore]
fn every_vanilla_lip_parses() {
    let dir = data_dir();
    let (mut humanoid, mut creature, mut empty) = (0usize, 0usize, 0usize);
    let mut failures = Vec::new();
    let mut longest_gap = (0.0f32, String::new());
    let mut archives = 0;
    for name in [
        "Skyrim - Voices_en0.bsa",
        "Update.bsa",
        "Dawnguard.bsa",
        "HearthFires.bsa",
        "Dragonborn.bsa",
    ] {
        let Ok(archive) = Archive::open(dir.join(name)) else {
            continue;
        };
        archives += 1;
        for (n, e) in archive.files().enumerate() {
            if !e.path().ends_with(".fuz") {
                continue;
            }
            let bytes = archive.read(e).expect("read");
            let fuz = sky_audio::fuz::Fuz::parse(&bytes).expect("fuz");
            if fuz.lip.is_empty() {
                empty += 1;
                continue;
            }
            match sky_audio::Lip::parse(fuz.lip) {
                Ok(lip) => {
                    humanoid += 1;
                    // Every 40th: the audio's own length against the lip's.
                    if n % 40 == 0
                        && let Ok(clip) = sky_audio::decode(&bytes)
                    {
                        let gap = (clip.seconds() as f32 - lip.duration()).abs();
                        if gap > longest_gap.0 {
                            longest_gap = (gap, e.path().to_owned());
                        }
                    }
                }
                Err(sky_audio::AudioError::Unsupported(_)) => creature += 1,
                Err(err) => failures.push(format!("{}: {err}", e.path())),
            }
        }
    }
    println!("{archives} archives: {humanoid} humanoid, {creature} creature, {empty} empty lips");
    println!(
        "largest audio/lip length gap {:.2} s ({})",
        longest_gap.0, longest_gap.1
    );
    for f in failures.iter().take(20) {
        println!("FAIL {f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
    assert!(archives >= 1 && humanoid > 60_000);
    assert!(longest_gap.0 < 5.0);
}
