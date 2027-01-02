//! The player's turn of a frame: what the viewer's input asks of the
//! fight, and what the fight did to the player and by it.
//!
//! One call per frame, after the AI's own tick ([`player_turn`]): the
//! frame's acts ([`Act`]) are rewritten by what the player holds (the
//! attack key draws a bow, the block key swings the left hand's weapon
//! when both hold one, a spell in the hand makes the attack key cast) and
//! done; the blows that landed since the last frame are taken, with the
//! shout's push on the player; the player's death runs its course
//! ([`Death`]: dead for `fPlayerDeathReloadTime`, then the reload is
//! asked for once); the law ([`Law`]) sees what the player did.
//!
//! The turn touches no scene, sound or body. It returns what happened as
//! a [`PlayerTurnOutcome`], and the caller (the viewer today) shows it:
//! the blows with where they landed (for their sounds, sprays and blood),
//! the pushes on corpses, the lights of spells, the camera moves of the
//! smoke-run acts, an arrest's dialogue to start, the jail to go
//! through, the reload to make. The acts that are the viewer's own
//! (walk, jump, the torch) go back in the order they came. What the turn
//! does print are its diagnostics, where the events happen.
//!
//! Its state between frames is a [`PlayerTurn`].

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_runtime::Teleport;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_world::World;

use crate::adapt::EYE_HEIGHT;
use crate::ai::AiDriver;
use crate::buttons::{Buttons, Held};
use crate::combat::swing::Press;
use crate::combat::world_blow::WorldBlow;
use crate::combat::{Blow, BlowKind, PLAYER_HEIGHT, Swing, death_push};
use crate::controls::ControlSettings;
use crate::crime::{Law, LawEvent, Notice};
use crate::player::{Act, Death, DeathStep};
use crate::player_graph::PlayerAct;

/// Stream damage (a concentration spell hits every frame) is logged by
/// this many points.
const STREAM_LOG: f32 = 10.0;

/// The player's state between turns.
#[derive(Debug, Default)]
pub struct PlayerTurn {
    /// Trespass, alarms and arrests.
    pub law: Law,
    /// The player's death and the load after it.
    death: Death,
    /// `fPlayerDeathReloadTime`, once the world is known.
    death_reload: Option<f32>,
    /// Stream damage dealt and taken, not logged yet.
    stream_damage: [f32; 2],
    /// Whether the log last said the sneaking player was detected.
    stealth_shown: Option<bool>,
    /// The player's weapons are out (R, or an attack).
    drawn: bool,
    /// They were out when the last turn ended: putting them away
    /// dispels bound weapons.
    had_drawn: bool,
    /// The player swims ([`PlayerTurn::set_swimming`]).
    swimming: bool,
    /// The player is on furniture or a ride ([`PlayerTurn::set_seated`]).
    seated: bool,
    /// The attack buttons held.
    buttons: Buttons,
    /// `fInitialPowerAttackDelay`, set by the host.
    power_delay: Option<f32>,
}

impl PlayerTurn {
    /// The player is dead (its body does not walk, act or talk).
    pub fn is_dead(&self) -> bool {
        self.death.is_dead()
    }

    /// The player's weapons are out.
    pub fn drawn(&self) -> bool {
        self.drawn
    }

    /// A loaded save's weapons, out or away.
    pub fn set_drawn(&mut self, drawn: bool) {
        self.drawn = drawn;
    }

    /// The weapons go away (sitting down on furniture).
    pub fn sheathe(&mut self) {
        self.drawn = false;
    }

    /// The game says whether the player swims. A swimmer's weapons go
    /// away and stay away until drawn again (TODO(unverified): no public
    /// source says whether the original draws them again on land); what
    /// is equipped stays.
    pub fn set_swimming(&mut self, on: bool) {
        self.swimming = on;
        self.drawn &= !on;
    }

    /// The game says whether furniture (being got off too) or a ride has
    /// the player's body: no stagger takes it out of that pose, which
    /// would leave it standing in its chair. TODO(unverified): what the
    /// original does with a blow on a seated player.
    pub fn set_seated(&mut self, on: bool) {
        self.seated = on;
    }

    /// A save is about to load: its death is over, and no reload is
    /// asked for again until the player was alive.
    pub fn save_loading(&mut self) {
        self.death.loaded();
        self.buttons.clear();
        self.had_drawn = false;
    }

    /// A save loaded over `rt`: an arrest or a trespass under way
    /// belongs to the game left behind.
    pub fn save_loaded(&mut self, rt: &mut Runtime) {
        self.law.loaded(rt);
        self.buttons.clear();
    }

    /// Seconds an attack button is held for a power attack.
    pub fn set_power_delay(&mut self, seconds: f32) {
        self.power_delay = Some(seconds);
    }
}

/// What a turn works on. The viewer builds it each frame from its parts.
pub struct CombatFrame<'a, 'w> {
    pub turn: &'a mut PlayerTurn,
    /// The AI and the fights ([`AiDriver::combat`]).
    pub driver: &'a mut AiDriver,
    pub rt: &'a mut Runtime,
    pub world: &'a World<'w>,
    /// For the spells and the shouts to find walls, and the smoke-run
    /// acts a clear line of sight.
    pub collision: Option<&'a CollisionWorld>,
    /// Where a dead actor's ragdoll lies.
    pub corpse_at: &'a dyn Fn(GlobalFormId) -> Option<Vec3>,
    /// Seconds since the last frame.
    pub dt: f32,
    /// The player's feet, eye and where it looks (a unit vector).
    pub feet: Vec3,
    pub eye: Vec3,
    pub forward: Vec3,
    /// The interior the player is in (none outdoors), for the law.
    pub cell: Option<GlobalFormId>,
    /// The player lies on a bed (it serves its sentence there).
    pub asleep: bool,
    /// `--meet-ref`: the one actor the smoke-run acts are about.
    pub meet_ref: Option<GlobalFormId>,
    /// How far from an actor [`Act::Meet`] puts the player.
    pub meet_distance: f32,
}

/// A blow that landed, with where its attacker and its target were (the
/// player's feet for the player, the actor's feet otherwise; none for an
/// actor the AI does not know).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landed {
    pub blow: Blow,
    pub from: Option<Vec3>,
    pub to: Option<Vec3>,
}

/// A light a spell casts: where, and the `LIGH` that gives its colour
/// (none: the default of spells).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightSource {
    /// Where it shines; for a hand's light, where the hand's art is not
    /// known yet.
    pub position: Vec3,
    /// The player's hand (`HAND_LEFT`, `HAND_RIGHT`) it is cast from: the
    /// light goes where that hand's art is drawn, once the scene knows.
    pub hand: Option<usize>,
    pub light: Option<GlobalFormId>,
}

/// A move of the player's body and camera ([`Act::Meet`], [`Act::Behind`]
/// and [`Act::Face`] of the smoke runs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraMove {
    /// Where the player's body is put (its feet), when it moves.
    pub teleport: Option<Vec3>,
    /// The new eye, when it moves.
    pub eye: Option<Vec3>,
    pub yaw: f32,
    pub pitch: f32,
}

/// A sentence served: the host lets the days pass, shows the skills that
/// lost their progress and puts the player at the jail marker.
#[derive(Debug, Clone, PartialEq)]
pub struct Released {
    pub days: u32,
    pub lost: Vec<&'static str>,
    pub to: Option<Teleport>,
}

/// What a turn did, for the caller to show and to do.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PlayerTurnOutcome {
    /// A shout's push on the player (game units a second).
    pub knock: Option<Vec3>,
    /// The player's Whirlwind Sprint.
    pub dash: Option<crate::combat::shout::Dash>,
    /// The lights of spells in flight and in the player's hand.
    pub spell_lights: Vec<LightSource>,
    /// The player carries a light spell.
    pub magelight: bool,
    /// Paralysed: it does not move or act.
    pub paralyzed: bool,
    /// It died this frame.
    pub died: bool,
    /// The blows that landed since the last turn (the AI's).
    pub landed: Vec<Landed>,
    /// The swings and arrows that met the world since the last turn.
    pub world_blows: Vec<WorldBlow>,
    /// The velocity each killing blow gives the corpse it makes, by
    /// victim, and where it lands on it (a weapon's; none for a spell,
    /// which throws the whole body).
    pub kill_pushes: Vec<(GlobalFormId, Vec3, Option<Vec3>)>,
    /// The camera moves of this turn, in order.
    pub camera: Vec<CameraMove>,
    /// The acts that are the viewer's own, in the order they came.
    pub viewer_acts: Vec<Act>,
    /// The player sneaks.
    pub sneaking: bool,
    /// A guard asks to arrest the player: its dialogue starts.
    pub talk: Option<GlobalFormId>,
    /// The player goes to jail through this.
    pub jail: Option<Teleport>,
    /// The player served its sentence.
    pub released: Option<Released>,
    /// Bounty changes the HUD announces, in order.
    pub notices: Vec<Notice>,
    /// The death is over: load the last save.
    pub reload_after_death: bool,
}

impl PlayerTurnOutcome {
    /// Whether the player's movement keys are let go (it died or is
    /// paralysed).
    pub fn halts_input(&self) -> bool {
        self.paralyzed || self.died
    }
}

/// What the player sees before the turn: its place, aim and light.
pub fn aim(
    driver: &mut AiDriver,
    difficulty: crate::combat::Difficulty,
    eye: Vec3,
    forward: Vec3,
    outdoors: bool,
    hour: f32,
    torch: bool,
) {
    let player = &mut driver.combat.player;
    driver.combat.config.difficulty = difficulty;
    player.yaw = forward.y.atan2(forward.x);
    player.eye = Some(eye);
    player.aim = Some(forward);
    player.exterior = outdoors;
    player.light = Some(crate::crime::light_on_player(outdoors, hour, torch));
}

/// One frame of the player's turn: `acts` (the keys of this frame) and
/// the fight's results since the last one. See the module docs.
pub fn player_turn(acts: Vec<Act>, f: &mut CombatFrame<'_, '_>) -> PlayerTurnOutcome {
    let me = f.rt.player();
    let mut out = PlayerTurnOutcome::default();
    let mut acts = acts;
    // A shout's push on the player.
    out.knock = f.driver.combat.take_player_knock();
    out.dash = f.driver.combat.take_player_dash();
    out.spell_lights = spell_lights(f);
    let spellbound = f.rt.magic_flags(me);
    out.magelight = spellbound.light;
    if spellbound.paralyzed {
        out.paralyzed = true;
        acts.clear();
    }
    // The blows: a killing one throws its corpse; those on the player
    // go to the log.
    let blows = f.driver.combat.take_blows();
    // A queued swing of the last tick may have started a killmove.
    for event in f.driver.combat.take_player_paired() {
        eprintln!("killmove: {event}");
        f.driver.play_player_pair(&event);
    }
    out.landed = landed(f, &blows);
    for l in &out.landed {
        let b = &l.blow;
        // The killing blow throws the corpse (its ragdoll's push).
        if matches!(b.outcome, HitOutcome::Killed)
            && let (Some(from), Some(to)) = (l.from, l.to)
        {
            let push = death_push(&f.driver.combat.config, b, to - from);
            let tall = f.driver.ai.actor(b.attacker).map(|a| a.capsule().height);
            let at = blow_place(b, from, tall.unwrap_or(PLAYER_HEIGHT));
            out.kill_pushes.push((b.target, push, at));
        }
        // A stream lands a little every frame: by the ten points.
        if b.kind == BlowKind::Spell
            && b.damage < 2.0
            && matches!(b.outcome, HitOutcome::Damaged(_))
            && (b.target == me || b.attacker == me)
        {
            let i = usize::from(b.target == me);
            f.turn.stream_damage[i] += b.damage;
            if f.turn.stream_damage[i] >= STREAM_LOG {
                eprintln!(
                    "spell: {:.1} damage {} {:08x} -> {:?}",
                    f.turn.stream_damage[i],
                    if i == 1 { "from" } else { "to" },
                    if i == 1 { b.attacker } else { b.target }.local_id(),
                    b.outcome
                );
                f.turn.stream_damage[i] = 0.0;
            }
            continue;
        }
        if b.target == me {
            eprintln!(
                "hit by {:08x} ({:?}): {:.1} damage ({:.1} before armor and block{}) -> {:?}",
                b.attacker.local_id(),
                b.kind,
                b.damage,
                b.raw,
                if b.blocked { ", blocked" } else { "" },
                b.outcome
            );
        } else if b.attacker == me {
            eprintln!(
                "{:?} hits {:08x}: {:.1} damage ({:.1} before armor and block{}{}{}) -> {:?}",
                b.kind,
                b.target.local_id(),
                b.damage,
                b.raw,
                if b.blocked { ", blocked" } else { "" },
                if b.sneak > 1.0 {
                    format!(", sneak attack x{:.1}", b.sneak)
                } else {
                    String::new()
                },
                if b.critical { ", critical" } else { "" },
                b.outcome
            );
        }
    }
    let reload = *f
        .turn
        .death_reload
        .get_or_insert_with(|| crate::player::death_reload_time(f.world));
    match f.turn.death.step(f.rt.is_dead(me), f.dt, reload) {
        DeathStep::Alive => {}
        DeathStep::Died => {
            if f.turn.death.reloads() {
                eprintln!("the player died; its last save loads in {reload:.1} s");
            } else {
                eprintln!("the player is dead in the loaded save; it stays dead");
            }
            out.died = true;
            acts.clear();
        }
        DeathStep::Dead => acts.clear(),
        DeathStep::Reload => {
            acts.clear();
            out.reload_after_death = true;
        }
    }
    let mut eye = f.eye;
    let can_act = !out.paralyzed && !f.turn.is_dead();
    // `staggerStart` takes the graph out of its swimming too, and nothing
    // takes it back before the next swim. TODO(unverified): what the
    // original does with a blow on a swimmer.
    if can_act && !f.turn.seated && !f.turn.swimming {
        for told in f.driver.combat.take_player_stagger() {
            f.driver.player_act(told);
        }
    } else {
        f.driver.combat.drop_player_stagger();
    }
    if f.driver.combat.player_staggered() {
        // No release will end what a button held up.
        f.turn.buttons.clear();
        acts.retain(|&a| hands_free(a));
    }
    if !can_act {
        // No release will end what a button held up.
        f.turn.buttons.clear();
        let (blocking, drawing) = f.driver.combat.player_drop();
        if blocking {
            f.driver.player_act(PlayerAct::Block(false));
        }
        if drawing {
            f.driver.player_act(PlayerAct::BowCancel);
        }
    }
    if f.turn.swimming {
        swim_hands(f, &mut acts);
    }
    for act in acts {
        match act {
            Act::Button { left, down: true } => {
                let held = hands_hold(f);
                if let Some(act) = f.turn.buttons.press(left, held, f.turn.drawn) {
                    do_act(f, act, &mut eye, &mut out);
                }
            }
            Act::Button { left, down: false } => {
                if let Some(act) = f.turn.buttons.release(left) {
                    do_act(f, act, &mut eye, &mut out);
                }
            }
            Act::LetGo => {
                for act in f.turn.buttons.let_go() {
                    do_act(f, act, &mut eye, &mut out);
                }
            }
            act => do_act(f, act, &mut eye, &mut out),
        }
    }
    // Put away by the key, a swim or a seat since the last turn (UESP
    // "Skyrim:Bound Weapon": sheathing dispels).
    if f.turn.had_drawn && !f.turn.drawn {
        f.rt.sheathe_bound(me);
    }
    f.turn.had_drawn = f.turn.drawn;
    // A button held long enough throws its power attack.
    let delay = f
        .turn
        .power_delay
        .unwrap_or_else(|| ControlSettings::default().power_attack_delay);
    for act in f.turn.buttons.tick(f.dt, delay) {
        do_act(f, act, &mut eye, &mut out);
    }
    // The stealth meter, for the log: hidden or detected.
    out.sneaking = f.driver.combat.player.sneaking;
    if out.sneaking {
        let seen = f.driver.combat.eye_detected();
        if f.turn.stealth_shown != Some(seen) {
            f.turn.stealth_shown = Some(seen);
            eprintln!(
                "stealth: {} (meter {:.2})",
                if seen { "detected" } else { "hidden" },
                f.driver.combat.stealth_meter()
            );
        }
    } else {
        f.turn.stealth_shown = None;
    }
    law(f, &mut out);
    out.world_blows = f.driver.combat.take_world_blows();
    out
}

/// The lights of spells: bolts in flight, a stream held, a light spell
/// on the player.
fn spell_lights(f: &CombatFrame<'_, '_>) -> Vec<LightSource> {
    let mut lights = Vec::new();
    // Each its `LIGH`'s colour: the projectile's in flight, the
    // effect's casting light in the hand.
    for a in f.driver.combat.arrows() {
        if let Some(item) = &a.spell
            && a.stuck.is_none()
            && lights.len() < 8
        {
            lights.push(LightSource {
                position: a.position,
                hand: None,
                light: item
                    .projectile()
                    .and_then(|p| f.rt.spell_projectile(p))
                    .and_then(|p| p.light),
            });
        }
    }
    for (_, item, from, dir) in f.driver.combat.object_streams() {
        if lights.len() < 8 {
            lights.push(LightSource {
                position: from + dir * 120.0,
                hand: None,
                // The stream's own light, else what it has in the hand.
                light: item
                    .projectile()
                    .and_then(|p| f.rt.spell_projectile(p))
                    .and_then(|p| p.light)
                    .or_else(|| item.casting_light()),
            });
        }
    }
    for h in [HAND_LEFT, HAND_RIGHT] {
        if let Some(item) = f
            .driver
            .combat
            .player_casting(h)
            .and_then(|s| f.rt.magic_item(s))
        {
            lights.push(LightSource {
                position: f.eye + f.forward * 120.0,
                hand: Some(h),
                light: item.casting_light(),
            });
            break;
        }
    }
    lights
}

/// Where `id` stands: the player at its feet, an actor where the AI has
/// it.
fn feet_of(f: &CombatFrame<'_, '_>, id: GlobalFormId) -> Option<Vec3> {
    if id == f.rt.player() {
        Some(f.feet)
    } else {
        f.driver.ai.actor(id).map(|a| a.feet())
    }
}

fn landed(f: &CombatFrame<'_, '_>, blows: &[Blow]) -> Vec<Landed> {
    blows
        .iter()
        .map(|&blow| Landed {
            blow,
            from: feet_of(f, blow.attacker),
            to: feet_of(f, blow.target),
        })
        .collect()
}

/// How high up its attacker, as a share of its height, a blow with no
/// known place comes from. TODO(unverified): where a swing lands is not
/// followed; a tall attacker's lands high on a small body.
const BLOW_HEIGHT: f32 = 0.75;

/// Where a killing `b` lands, its attacker standing at `feet`, `tall`
/// units high; `None` for a spell, which throws the whole body.
fn blow_place(b: &Blow, feet: Vec3, tall: f32) -> Option<Vec3> {
    (b.kind != BlowKind::Spell).then(|| b.at.unwrap_or(feet + Vec3::Z * tall * BLOW_HEIGHT))
}

/// The nearest living actor (the armed before the rest: horses and
/// chickens) that `--meet-ref`, when set, allows.
fn nearest_actor(f: &CombatFrame<'_, '_>) -> Option<(GlobalFormId, f32, Vec3, f32)> {
    f.driver
        .ai
        .actors()
        .iter()
        .filter(|a| !f.rt.is_dead(a.reference) && !f.rt.is_disabled(a.reference))
        .filter(|a| f.meet_ref.is_none_or(|r| r == a.reference))
        .map(|a| {
            let armed = f
                .driver
                .combat
                .gear(a.reference)
                .is_some_and(|g| g.weapon.is_some() || g.can_shoot());
            (a, a.feet().distance(f.feet), !armed)
        })
        .min_by(|a, b| a.2.cmp(&b.2).then(a.1.total_cmp(&b.1)))
        .map(|(a, d, _)| (a.reference, d, a.feet(), a.yaw()))
}

/// What the player's hands hold, for its attack buttons.
fn hands_hold(f: &mut CombatFrame<'_, '_>) -> Held {
    let me = f.rt.player();
    f.driver.combat.sync_player(f.world, f.rt);
    let casts_right = f.driver.combat.player_casts(f.rt);
    let spell_left = f.rt.equipped_spell(me, HAND_LEFT).is_some();
    let gear = f.driver.combat.gear(me);
    let weapon = gear.and_then(|g| g.weapon.as_ref());
    Held {
        bow: gear.is_some_and(|g| g.ranged.is_some()),
        // A staff casts: it is no weapon to block with.
        weapon: weapon.is_some_and(|w| w.info.animation_type != sky_world::actors::ANIM_STAFF),
        two_handed: weapon.is_some_and(|w| w.info.two_handed()),
        dual: gear.is_some_and(|g| g.dual()),
        left_only: gear.is_some_and(|g| g.weapon.is_none() && g.left.is_some()),
        shield: gear.is_some_and(|g| g.shield().is_some()),
        torch: f.rt.equipped_item_type(me, HAND_LEFT) == 11,
        casts_right,
        spell_left,
    }
}

/// One act, rewritten by what the player holds.
fn do_act(f: &mut CombatFrame<'_, '_>, act: Act, eye: &mut Vec3, out: &mut PlayerTurnOutcome) {
    let me = f.rt.player();
    let (player, forward) = (f.feet, f.forward);
    let yaw = forward.y.atan2(forward.x);
    let bow = f.driver.combat.gear(me).is_some_and(|g| g.ranged.is_some());
    // With a bow the attack key draws, in this same frame: a tap
    // (pressed and let go within it) looses too soon and leaves
    // nothing drawn.
    let act = if act == Act::Attack && bow {
        Act::Draw
    } else {
        act
    };
    // With a spell in the hand (or a staff) the hand's key casts.
    let casting = [HAND_LEFT, HAND_RIGHT].map(|h| f.driver.combat.player_casting(h).is_some());
    // A weapon in the left hand: the block key swings it.
    let left = f.driver.combat.gear(me).is_some_and(|g| g.left.is_some());
    // A spell held in both hands is one cast, by either key.
    let two_handed =
        f.rt.equipped_spell(me, HAND_RIGHT)
            .and_then(|s| f.rt.magic_item(s))
            .is_some_and(|i| i.slot == sky_runtime::magic::SpellSlot::Both);
    let act = match act {
        Act::Block | Act::CastLeft if two_handed => Act::Cast,
        Act::Unblock | Act::ReleaseLeft if two_handed && casting[HAND_RIGHT] => Act::Release,
        Act::Block if left => Act::Left,
        // With no block up there is nothing to let go of; one raised
        // before the hand was filled still comes down.
        Act::Unblock if left && !f.driver.combat.player_blocks_now() => return,
        Act::Attack if f.driver.combat.player_casts(f.rt) => Act::Cast,
        Act::Loose if casting[HAND_RIGHT] => Act::Release,
        Act::Block if f.rt.equipped_spell(me, HAND_LEFT).is_some() => Act::CastLeft,
        Act::Unblock if casting[HAND_LEFT] => Act::ReleaseLeft,
        act => act,
    };
    match act {
        // With the weapons away the key takes them out, and no more.
        Act::Attack | Act::Power | Act::Left | Act::Dual | Act::DualPower if !f.turn.drawn => {
            f.turn.drawn = true;
            eprintln!("weapons: drawn");
        }
        Act::Attack | Act::Power | Act::Left | Act::Dual | Act::DualPower => {
            let (swing, power) = match act {
                Act::Left => (Swing::Left, false),
                Act::Dual => (Swing::Dual, false),
                Act::DualPower => (Swing::Dual, true),
                _ => (Swing::Right, act == Act::Power),
            };
            let press = f
                .driver
                .player_press(f.rt, (player, yaw), swing, power, f.collision);
            for event in f.driver.combat.take_player_paired() {
                eprintln!("killmove: {event}");
                f.driver.play_player_pair(&event);
            }
            if press == Press::Queued {
                eprintln!("attack: the next swing waits for its window");
            }
        }
        Act::Block | Act::Unblock => {
            let on = f.driver.combat.player_block(f.rt, act == Act::Block);
            if on || act == Act::Unblock {
                f.turn.drawn |= on;
                f.driver.player_act(PlayerAct::Block(on));
            }
            eprintln!("block: {}", if on { "up" } else { "down" });
        }
        Act::Draw => {
            // Arrows picked up with the bow in hand. TODO(unverified):
            // when the original puts those on; no source says.
            f.driver.combat.player_arm(f.world, f.rt);
            match f.driver.combat.player_draw(f.rt) {
                Ok(()) => {
                    f.turn.drawn = true;
                    let crossbow = f
                        .driver
                        .combat
                        .gear(me)
                        .and_then(|g| g.ranged.as_ref())
                        .is_some_and(|w| w.info.animation_type == sky_world::actors::ANIM_CROSSBOW);
                    f.driver.player_act(PlayerAct::BowDraw { crossbow });
                    eprintln!("bow: drawing")
                }
                Err(e) => eprintln!("bow: {e:?}"),
            }
        }
        Act::Loose => match f.driver.combat.player_loose(f.rt, *eye, forward) {
            Ok(s) => {
                f.driver.player_act(PlayerAct::BowRelease);
                eprintln!(
                    "bow: loosed at {:.0}% draw: {:.1} damage before armor, {:.0} units/s, {} left",
                    s.power * 100.0,
                    s.raw,
                    s.speed,
                    s.left
                )
            }
            // Released without a draw (a melee swing's key).
            Err(crate::combat::NoShot::NotDrawn) => {}
            // The draw is over all the same (a tap, a crossbow not yet
            // loaded): the graph leaves it.
            Err(e) => {
                f.driver.player_act(PlayerAct::BowCancel);
                eprintln!("bow: {e:?}")
            }
        },
        Act::Weapon => {
            let inv = f.rt.inventory(me);
            // With the weapons the player enchanted.
            let db = crate::crafting::MadeRecords::new(f.world, f.rt, me);
            match crate::player::next_weapon(&db, &inv) {
                None => eprintln!("weapon: none carried"),
                Some(None) => {
                    for w in inv.equipped {
                        if matches!(
                            sky_world::actors::ActorRecords::form(f.world, f.rt.base_item(w)),
                            Some(sky_world::actors::Form::Weapon(_))
                        ) {
                            crate::inventory::unequip(f.rt, me, w);
                        }
                    }
                    eprintln!("weapon: bare hands");
                }
                Some(Some(w)) => match crate::inventory::equip(&db, f.rt, me, w) {
                    Ok(_) => eprintln!("weapon: {:08x}", w.local_id()),
                    Err(e) => eprintln!("weapon: {e}"),
                },
            }
            f.driver.combat.sync_player(f.world, f.rt);
        }
        Act::Provoke => match nearest_actor(f) {
            Some((id, d, _, _)) => {
                f.driver.combat.start(id, me);
                let g = f.driver.combat.gear(id);
                eprintln!(
                    "provoke: {:08x}, {d:.0} units away (melee weapon: {}, bow: {}, shield: {})",
                    id.local_id(),
                    g.is_some_and(|g| g.weapon.is_some()),
                    g.is_some_and(|g| g.can_shoot()),
                    g.is_some_and(|g| g.shield().is_some()),
                );
            }
            None => eprintln!("provoke: nobody around"),
        },
        Act::Meet => meet(f, eye, out),
        Act::Behind => match nearest_actor(f) {
            Some((id, _, at, facing)) => {
                let back = -glam::Vec2::from_angle(facing);
                let feet = at + back.extend(0.0) * f.meet_distance;
                *eye = feet + Vec3::Z * (EYE_HEIGHT + 8.0);
                out.camera.push(CameraMove {
                    teleport: Some(feet + Vec3::Z * 8.0),
                    eye: Some(*eye),
                    yaw: facing,
                    pitch: 0.0,
                });
                eprintln!("behind: {:08x}", id.local_id());
            }
            None => eprintln!("behind: nobody around"),
        },
        Act::Sneak => {
            let on = !f.driver.combat.player.sneaking;
            let on = f.driver.combat.player_sneak(f.rt, on);
            eprintln!("sneak: {}", if on { "sneaking" } else { "standing" });
        }
        Act::Cast | Act::CastLeft => {
            let hand = if act == Act::Cast {
                HAND_RIGHT
            } else {
                HAND_LEFT
            };
            match f.driver.combat.player_cast(f.rt, hand) {
                Ok(spell) => {
                    f.turn.drawn = true;
                    f.driver.player_act(PlayerAct::Cast {
                        right: hand == HAND_RIGHT,
                        on: true,
                    });
                    eprintln!("cast: {:08x}", spell.local_id())
                }
                Err(e) => eprintln!("cast: {e:?}"),
            }
        }
        Act::Release | Act::ReleaseLeft => {
            let hand = if act == Act::Release {
                HAND_RIGHT
            } else {
                HAND_LEFT
            };
            let r = f
                .driver
                .player_cast_release(f.rt, f.collision, player, *eye, forward, hand);
            // A spell that went plays its release; a stream just ends.
            let went = matches!(&r, Ok(c) if c.stream.is_none());
            let mut off = |right| {
                f.driver.player_act(PlayerAct::Cast { right, on: false });
                if went {
                    f.driver.player_act(PlayerAct::CastFire { right });
                }
            };
            off(hand == HAND_RIGHT);
            // Both hands cast it: the other's graph is told too.
            if matches!(&r, Ok(c) if c.dual) {
                off(hand != HAND_RIGHT);
            }
            match r {
                Ok(c) => {
                    let how = if c.dual { "dual " } else { "" };
                    match c.stream {
                        Some(s) => eprintln!(
                            "cast: {how}{:08x} held {s:.2} s for {:.1} magicka ({:.1} damage \
                             not logged yet)",
                            c.item.local_id(),
                            c.cost,
                            std::mem::take(&mut f.turn.stream_damage[0])
                        ),
                        None => eprintln!(
                            "cast: {how}{:08x} goes for {:.1} magicka, {:.1} left",
                            c.item.local_id(),
                            c.cost,
                            f.rt.actor_value(me, "magicka").unwrap_or(0.0)
                        ),
                    }
                }
                Err(e) => eprintln!("cast: {e:?}"),
            }
        }
        Act::Shout => match f.driver.combat.player_shout(f.rt) {
            Ok(s) => eprintln!("shout: {:08x} starts", s.local_id()),
            Err(e) => {
                if e == sky_runtime::shouts::NoShout::PowerUsed {
                    f.rt.notify_setting("sMagicCastPowerUsed");
                }
                eprintln!("shout: {e:?}");
            }
        },
        Act::ShoutRelease => {
            let r = f
                .driver
                .player_shout_release(f.rt, f.collision, player, *eye, forward);
            match r {
                Ok(s) => eprintln!(
                    "shout: {:08x}, {} words, {:08x}; the voice needs {:.1} s",
                    s.shout.shout.local_id(),
                    s.shout.words,
                    s.shout.spell.local_id(),
                    s.shout.recovery
                ),
                Err(e) => eprintln!("shout: {e:?}"),
            }
        }
        Act::Spell => match f.driver.combat.player_next_spell(f.rt) {
            Some(s) => eprintln!("spell: {:08x} in the right hand", s.local_id()),
            None => eprintln!("spell: none known"),
        },
        Act::Face => {
            let nearest = f
                .driver
                .combat
                .attackers(me)
                .into_iter()
                .filter_map(|id| Some(f.driver.ai.actor(id)?.feet() + Vec3::Z * 90.0))
                .min_by(|a, b| a.distance(*eye).total_cmp(&b.distance(*eye)))
                // Else `--meet-ref`: one down in bleedout fights
                // nobody, and kneels.
                .or_else(|| {
                    let id = f.meet_ref?;
                    let kneels = f.rt.is_bleeding_out(id);
                    let chest = if kneels { 40.0 } else { 90.0 };
                    Some(f.driver.ai.actor(id)?.feet() + Vec3::Z * chest)
                });
            match nearest {
                Some(chest) => {
                    let to = chest - *eye;
                    out.camera.push(CameraMove {
                        teleport: None,
                        eye: None,
                        yaw: to.y.atan2(to.x),
                        pitch: to.z.atan2(to.truncate().length()),
                    });
                    eprintln!("face: {:.0} units away", to.length());
                }
                None => eprintln!("face: nobody fights the player"),
            }
        }
        // Nor is a weapon put away inside a killmove.
        Act::Ready if f.driver.combat.in_killmove(me) => {}
        Act::Ready => {
            f.turn.drawn = !f.turn.drawn;
            f.driver.combat.player_end_swing();
            // Hands put away cast nothing.
            if !f.turn.drawn {
                f.driver.combat.drop_hand_casts(me);
            }
            eprintln!("weapons: {}", if f.turn.drawn { "drawn" } else { "away" });
        }
        // Taken by the turn before it comes here.
        Act::Button { .. } | Act::LetGo => {}
        // The viewer's own: its torch, gait, keys, jump and view.
        Act::Torch | Act::Walk | Act::Forward | Act::Sprint | Act::Stop | Act::Jump | Act::View => {
            out.viewer_acts.push(act)
        }
    }
}

/// What a swimmer cannot do: fight, cast, shout or sneak, and what it
/// held up ends.
fn swim_hands(f: &mut CombatFrame<'_, '_>, acts: &mut Vec<Act>) {
    acts.retain(|&a| hands_free(a));
    f.turn.buttons.clear();
    let (blocking, drawing) = f.driver.combat.player_drop();
    if blocking {
        f.driver.player_act(PlayerAct::Block(false));
    }
    if drawing {
        f.driver.player_act(PlayerAct::BowCancel);
    }
    for (hand, right) in [(HAND_RIGHT, true), (HAND_LEFT, false)] {
        if f.driver.combat.player_casting(hand).is_some() {
            f.driver.player_act(PlayerAct::Cast { right, on: false });
        }
    }
    f.driver.combat.drop_player_casts();
}

/// Whether `act` needs neither hands nor voice: a swimmer and a staggered
/// player can do it.
fn hands_free(act: Act) -> bool {
    !matches!(
        act,
        Act::Attack
            | Act::Power
            | Act::Left
            | Act::Dual
            | Act::DualPower
            | Act::Block
            | Act::Draw
            | Act::Loose
            | Act::Cast
            | Act::CastLeft
            | Act::Release
            | Act::ReleaseLeft
            | Act::Sneak
            | Act::Ready
            | Act::Shout
            | Act::ShoutRelease
            | Act::Jump
            | Act::Button { down: true, .. }
    )
}

/// [`Act::Meet`]: the player a few steps from the nearest living armed
/// actor (or the corpse of `--meet-ref`), where its chest is in plain
/// sight.
fn meet(f: &mut CombatFrame<'_, '_>, eye: &mut Vec3, out: &mut PlayerTurnOutcome) {
    let player = f.feet;
    let nearest = nearest_actor(f).map(|(id, d, _, _)| (id, d));
    // `--meet-ref` names one to meet even dead: its corpse.
    let nearest = nearest.or_else(|| {
        let r = f.meet_ref?;
        let at = (f.corpse_at)(r)?;
        Some((r, at.distance(player)))
    });
    let Some((id, d)) = nearest else {
        eprintln!("provoke: nobody around");
        return;
    };
    // A corpse lies where its ragdoll fell.
    let corpse = (f.corpse_at)(id);
    let Some(at) = corpse
        .map(|p| Vec3::new(p.x, p.y, p.z - 10.0))
        .or_else(|| f.driver.ai.actor(id).map(|a| a.feet()))
    else {
        return;
    };
    let toward = (player - at).truncate().normalize_or(glam::Vec2::X);
    let reach = f.meet_distance.min(d);
    // The first of eight sides from which the actor's chest is in
    // plain sight.
    let chest = at + Vec3::Z * 90.0;
    let clear = (0..8)
        .map(|k| {
            let turn = k as f32 * std::f32::consts::TAU / 8.0;
            glam::Vec2::from_angle(turn).rotate(toward)
        })
        .find(|side| {
            let from = at + side.extend(0.0) * reach + Vec3::Z * (EYE_HEIGHT + 8.0);
            let to = chest - from;
            f.collision
                .is_none_or(|w| w.world_ray(from, to, to.length()).is_none())
        });
    if clear.is_none() {
        eprintln!("meet: no clear line of sight from {reach:.0} units");
    }
    let away = clear.unwrap_or(toward);
    let feet = at + away.extend(0.0) * reach;
    *eye = feet + Vec3::Z * (EYE_HEIGHT + 8.0);
    out.camera.push(CameraMove {
        teleport: Some(feet + Vec3::Z * 8.0),
        eye: Some(*eye),
        yaw: (-away.y).atan2(-away.x),
        // Looking down at a corpse.
        pitch: if corpse.is_some() {
            -(EYE_HEIGHT + 8.0).atan2(reach)
        } else {
            0.0
        },
    });
    eprintln!(
        "meet: {:08x}{}",
        id.local_id(),
        if corpse.is_some() {
            " (its corpse)"
        } else {
            ""
        }
    );
}

/// The law: trespass, alarms, arrests.
fn law(f: &mut CombatFrame<'_, '_>, out: &mut PlayerTurnOutcome) {
    f.turn.law.serve(f.rt, f.cell, f.asleep, f.dt);
    for e in f.turn.law.update(f.rt, &mut f.driver.combat, f.cell, f.dt) {
        match e {
            LawEvent::Note(text) => eprintln!("crime: {text}"),
            LawEvent::Notice(n) => out.notices.push(n),
            LawEvent::Released {
                faction: _,
                days,
                lost,
                release,
            } => {
                out.released = Some(Released {
                    days,
                    lost,
                    to: release,
                });
            }
            LawEvent::Arrest { guard, faction } => {
                eprintln!(
                    "crime: guard {:08x} of {:08x} asks for the arrest (bounty {})",
                    guard.local_id(),
                    faction.local_id(),
                    f.rt.crime_gold(faction).total()
                );
                out.talk = out.talk.or(Some(guard));
            }
            LawEvent::Jail {
                faction,
                marker,
                arrival,
            } => match arrival {
                Some(t) => {
                    eprintln!(
                        "crime: to the jail of {:08x} through {:08x}, at {:08x}",
                        faction.local_id(),
                        marker.map_or(0, |m| m.local_id()),
                        t.destination.local_id()
                    );
                    out.jail = Some(t);
                }
                None => eprintln!(
                    "crime: jailed by {:08x}, which has no jail marker in reach",
                    faction.local_id()
                ),
            },
        }
    }
}
