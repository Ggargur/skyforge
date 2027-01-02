//! The console's `near`, `frames` and `slowdisk` (ours, #607): what is
//! round the player, what the last frames cost, and a disk made slow.

use std::fmt::Write;
use std::sync::atomic::Ordering;

use glam::Vec3;
use sky_runtime::CREATED_PLUGIN;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::frame_parts;

/// `near`'s radius if none is given, game units.
const NEAR_RADIUS: f32 = 1000.0;
/// The most references `near` lists: what the console's window shows.
const NEAR_LINES: usize = 20;
/// The most `slowdisk` holds a load back, seconds.
const SLOWEST: f32 = 60.0;

impl<A: AudioOut> Session<A> {
    /// `near [radius] [kind]`: the references of the loaded cells within
    /// `radius` of the player's feet, nearest first. `kind` is the base's
    /// record type (`npc`, `cont`, `door`, ...). A scan of them, on demand.
    pub(super) fn console_near(&mut self, args: &[String]) -> Result<String, String> {
        let mut args = args.iter().map(String::as_str).peekable();
        let radius = match args.peek().and_then(|w| w.parse::<f32>().ok()) {
            Some(r) if r.is_finite() && r >= 0.0 => {
                args.next();
                r
            }
            Some(r) => return Err(format!("no radius {r}")),
            None => NEAR_RADIUS,
        };
        let kind = args
            .next()
            .map(|k| k.trim_end_matches('_').to_ascii_uppercase());
        if args.next().is_some() {
            return Err("it is near [radius] [kind]".into());
        }
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let sc = self.scripts.as_ref().ok_or("the scripts are not running")?;
        let rt = sc.host.runtime().ok_or("the scripts are not running")?;
        let player = rt.player();
        let mut found = Vec::new();
        for id in sc.host.reference_ids() {
            let Some(at) = rt.placement(id).filter(|_| id != player) else {
                continue;
            };
            let distance = Vec3::from(at.position).distance(feet);
            if !distance.is_finite() || distance > radius {
                continue;
            }
            let base = rt.base_of(id);
            let is = base
                .and_then(|b| self.signature(b))
                .map_or_else(|| "?".into(), |s| String::from_utf8_lossy(&s).into_owned());
            let is = is.trim_end_matches('_').to_owned();
            if kind.as_ref().is_none_or(|k| *k == is) {
                found.push((distance, id, base, is));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut out = format!("{} within {radius:.0} units", found.len());
        for (distance, id, base, is) in found.iter().take(NEAR_LINES) {
            let number = match id.plugin_index() == CREATED_PLUGIN {
                true => 0xFF00_0000 | id.local_id(),
                false => self
                    .world
                    .load_order()
                    .to_legacy(*id)
                    .unwrap_or(id.local_id()),
            };
            let name = self
                .world
                .edid_of(*id)
                .or_else(|| base.and_then(|b| self.world.edid_of(b)))
                .unwrap_or_else(|| "-".into());
            let on = if rt.is_shown(*id) { "on" } else { "off" };
            let drawn = if sc.host.is_shown(*id) { "3D" } else { "no 3D" };
            let _ = write!(
                out,
                "\n{number:08X} {name}: {is}, {distance:.0}, {on}, {drawn}"
            );
        }
        if found.len() > NEAR_LINES {
            let _ = write!(out, "\nand {} more", found.len() - NEAR_LINES);
        }
        Ok(out)
    }

    /// `slowdisk <seconds>`: every load of an exterior cell from now on
    /// is held back by a random time up to that, as a slow disk would;
    /// 0 ends it. A setting of the running game, kept over loads.
    pub(super) fn console_slow_disk(&self, seconds: &str) -> Result<String, String> {
        let most = seconds
            .parse::<f32>()
            .ok()
            .filter(|s| (0.0..=SLOWEST).contains(s))
            .ok_or_else(|| format!("seconds are 0 to {SLOWEST}"))?;
        let millis = (most * 1000.0).round() as u32;
        self.travel.slow_disk().store(millis, Ordering::Relaxed);
        Ok(format!("cells load up to {most} s late"))
    }

    /// `frames [n]`: what the last `n` frames cost ([`frame_parts`]).
    /// `frames parts [on|off]` keeps and says the finer record.
    pub(super) fn console_frames(&self, args: &[String]) -> Result<String, String> {
        if args
            .first()
            .is_some_and(|a| a.eq_ignore_ascii_case("parts"))
        {
            return match args.get(1).map(|a| a.to_ascii_lowercase()).as_deref() {
                None => frame_parts::watched().ok_or_else(|| "off: frames parts on".into()),
                Some("on") => {
                    frame_parts::watch(true);
                    Ok("slow frames are counted and logged".into())
                }
                Some("off") => {
                    frame_parts::watch(false);
                    Ok("off".into())
                }
                Some(other) => Err(format!("on or off, not {other}")),
            };
        }
        let n = match args.first() {
            Some(word) => word
                .parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| format!("no number of frames {word}"))?,
            None => frame_parts::KEPT,
        };
        frame_parts::last(n).ok_or_else(|| "no frame has been drawn yet".into())
    }
}
