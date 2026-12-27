//! `ai <ref>` (ours): what somebody is doing, one thing a line, as the AI,
//! the runtime and the behavior graph have it.

use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};

use super::Session;
use crate::audio::AudioOut;

/// Clips listed: the heaviest ones.
const CLIPS: usize = 6;

impl<A: AudioOut> Session<A> {
    pub(super) fn console_ai(&mut self, word: &str) -> Result<String, String> {
        let r = self.console_ref(word)?;
        if r == self.rt()?.player() {
            return Err("state tells of the player".into());
        }
        if self.rt()?.actor_value(r, "health").is_none() {
            return Err("not an actor".into());
        }
        let rt = self.rt()?;
        let state = match (rt.is_shown(r), rt.is_dead(r)) {
            (false, _) => "disabled or deleted",
            (true, true) => "dead",
            (true, false) => "alive",
        };
        let at = rt.position(r);
        let target = rt.combat_target(r);
        let scenes = rt.scene_parts(r);
        let hands = [HAND_LEFT, HAND_RIGHT]
            .map(|hand| rt.hands_of(r)[hand].or_else(|| rt.equipped_spell(r, hand)));
        let at = at.map_or_else(String::new, |p| {
            format!(", at {:.0} {:.0} {:.0}", p[0], p[1], p[2])
        });
        let mut lines = vec![format!("{}: {state}{at}", self.describe(r))];
        let ai = self.ai.as_ref();
        match ai.and_then(|ai| ai.driver.ai.actor(r)) {
            None => lines.push("not run by the AI".into()),
            Some(actor) => {
                let package = actor
                    .package()
                    .map_or_else(|| "none".into(), |p| self.describe(p.id));
                lines.push(format!("package {package}"));
                lines.push(match actor.procedure_kind() {
                    Some(kind) => format!("procedure {kind:?}, {:?}", actor.activity()),
                    None => "procedure none".into(),
                });
                let (status, goal) = actor.moving();
                let mut way = format!("move {status:?}");
                if let Some(goal) = goal {
                    let away = goal.distance(actor.feet());
                    way += &format!(
                        ", goal {:.0} {:.0} {:.0}, {away:.0} away",
                        goal.x, goal.y, goal.z
                    );
                }
                match (actor.path(), actor.way_left()) {
                    (Some(_), Some(left)) => way += &format!(", path {left:.0} left"),
                    _ => way += ", no path",
                }
                if let Some(ai) = ai.filter(|ai| ai.driver.ai.on_detour(r)) {
                    let order = ai.driver.ai.combat(r);
                    way += &format!(", on a detour, combat order {order:?}");
                }
                lines.push(way);
                let furniture = &ai.map(|ai| &ai.driver.ai.furniture);
                let seat = |s: sky_ai::furniture::Seat| {
                    format!("{} marker {}", self.describe(s.furniture), s.marker)
                };
                let held = furniture.and_then(|f| f.seat_of(r)).map(seat);
                lines.push(format!(
                    "furniture held {}, in use {}",
                    held.unwrap_or_else(|| "none".into()),
                    actor.using().map_or_else(|| "none".into(), seat),
                ));
                let order = ai.and_then(|ai| ai.driver.ai.combat(r));
                lines.push(format!(
                    "fight: target {}, order {}",
                    target.map_or_else(|| "none".into(), |t| self.describe(t)),
                    order.map_or_else(|| "none".into(), |o| format!("{o:?}")),
                ));
            }
        }
        for (scene, phase) in scenes {
            lines.push(format!("scene {} phase {phase}", self.describe(scene)));
        }
        let [left, right] =
            hands.map(|h| h.map_or_else(|| "nothing".into(), |id| self.describe(id)));
        lines.push(format!("left hand {left}, right hand {right}"));
        match ai.and_then(|ai| ai.driver.animator(r)) {
            None => lines.push("no behavior graph".into()),
            Some(graph) => {
                lines.push(format!("states {}", graph.states().join(", ")));
                // One line a clip: a graph plays the same one on several
                // layers.
                let mut clips: Vec<(u32, f32, f32)> = Vec::new();
                for c in graph.clips() {
                    match clips.iter_mut().find(|seen| seen.0 == c.animation) {
                        Some(seen) => seen.1 = seen.1.max(c.weight),
                        None => clips.push((c.animation, c.weight, c.time)),
                    }
                }
                let clips: Vec<String> = (clips.into_iter().take(CLIPS))
                    .map(|(animation, weight, time)| {
                        let path = graph.project().animation_path(animation);
                        let path = path.unwrap_or_else(|| animation.to_string());
                        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
                        format!("{name} {weight:.2} at {time:.2} s")
                    })
                    .collect();
                lines.push(format!("clips {}", clips.join(", ")));
                let held: Vec<&str> = graph.held().drawn().collect();
                if !held.is_empty() {
                    lines.push(format!("holds {}", held.join(", ")));
                }
            }
        }
        Ok(lines.join("\n"))
    }
}
