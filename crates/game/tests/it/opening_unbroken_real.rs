//! The opening from a new game to stage 160 on the real data, with no load
//! and no stage set: the ride, the line, the first execution, the block,
//! Alduin's flight and landing and the player up again. Then the same run
//! is taken up from saves made on the way. A second test goes on from 160
//! as a player does, after Ralof into the tower, through the inn, after
//! Hadvar past the ruined house and General Tullius to stage 190, and on
//! after him into the first room of the keep (`opening_keep_real.rs`).

use std::path::Path;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, Key, Pointer, Session, SessionConfig};
use sky_game::sink::{NoRender, RecordingScene, SceneSink};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::opening_keep_real::{Side, into_the_keep, open_the_gear, to_the_gear};

/// On the inn's upper floor, past the trigger of stage 130.
const UPSTAIRS: glam::Vec3 = glam::Vec3::new(17250.0, -84050.0, 8850.0);
/// Aliases of `MQ101`.
const ALDUIN: u32 = 30;
const HEADSMAN: u32 = 47;
const RALOF: u32 = 12;
const ULFRIC: u32 = 13;
const HADVAR: u32 = 1;
/// `MQ101DragonAttack`.
const ATTACK: GlobalFormId = GlobalFormId(0x000D_0593);
/// Inside the tower's door, where the trigger of stage 25 is.
const CARPET: glam::Vec3 = glam::Vec3::new(14777.0, -82934.0, 8426.0);
/// `GameHour` in `Skyrim.esm`.
const GAME_HOUR: GlobalFormId = GlobalFormId(0x38);
/// Where `MQ101AlduinPerch1` lands the dragon, on the tower.
const PERCH: glam::Vec3 = glam::Vec3::new(16642.99, -81298.53, 9143.19);
/// `dunCGTowerHole01REF`, the wall of the tower Alduin breaks.
const WALL: glam::Vec3 = glam::Vec3::new(15105.0, -83262.0, 8842.0);
/// From the stairs through the broken wall, over the inn's roof and down
/// to its upper floor.
const INTO_THE_INN: [glam::Vec3; 6] = [
    glam::Vec3::new(14900.0, -83420.0, 9100.0),
    glam::Vec3::new(15105.0, -83300.0, 9100.0),
    glam::Vec3::new(15600.0, -83350.0, 8900.0),
    glam::Vec3::new(16500.0, -83900.0, 9000.0),
    glam::Vec3::new(17000.0, -83900.0, 9000.0),
    glam::Vec3::new(17200.0, -83950.0, 8800.0),
];
/// Through the lower floor to the plane of stage 130's trigger, for one who
/// falls short of the roof and is caught under it.
const UNDER_THE_ROOF: glam::Vec3 = glam::Vec3::new(17230.0, -83320.0, 8520.0);
/// `dunAlduinCPerchREF`, the wall Alduin lands on past the ruined house.
const YARD_WALL: glam::Vec3 = glam::Vec3::new(17964.0, -79850.0, 8622.0);
/// Where Hadvar reports to General Tullius.
const YARD: glam::Vec3 = glam::Vec3::new(19050.0, -79050.0, 8445.0);
/// Over an hour of play at fifteen frames a second: the run takes 60,000.
const MAX_FRAMES: u32 = 120_000;
/// From the inn's upper floor out through its hole and north to Hadvar.
const OUT_OF_THE_INN: [glam::Vec3; 4] = [
    glam::Vec3::new(17250.0, -83700.0, 8500.0),
    glam::Vec3::new(17250.0, -83350.0, 8400.0),
    glam::Vec3::new(17320.0, -83000.0, 8380.0),
    glam::Vec3::new(17350.0, -82700.0, 8370.0),
];

pub(crate) fn done(s: &Session<FakeAudio>, stage: u16) -> bool {
    s.runtime()
        .and_then(|rt| rt.quest(OPENING_QUEST))
        .is_some_and(|q| q.stages_done.contains(&stage))
}

pub(crate) fn alias(r: &Headless, id: u32) -> GlobalFormId {
    let rt = r.session.runtime().expect("scripts");
    rt.alias_ref(OPENING_QUEST, id).expect("alias filled")
}

pub(crate) fn position(r: &Headless, id: GlobalFormId) -> glam::Vec3 {
    let rt = r.session.runtime().expect("scripts");
    rt.position(id).expect("placed").into()
}

/// A frame of a fifteenth of a second.
pub(crate) fn step(r: &mut Headless, input: &Input) {
    r.session
        .step(1.0 / 15.0, input, &mut r.scene, &mut NoRender);
    r.session.presented(r.scene.load_stats());
    std::thread::sleep(std::time::Duration::from_millis(2));
}

pub(crate) fn run_to(r: &mut Headless, stage: u16) {
    let mut frames = 0;
    while !done(&r.session, stage) {
        let stages = r
            .session
            .runtime()
            .and_then(|rt| rt.quest(OPENING_QUEST))
            .map(|q| q.stages_done);
        assert!(frames < MAX_FRAMES, "no stage {stage}: {stages:?}");
        step(r, &Input::default());
        frames += 1;
    }
}

/// F5 once the save is written, kept aside as `name`. The chargen lock the
/// opening has on saving is lifted, and put back.
pub(crate) fn save_as(r: &mut Headless, name: &str) {
    let rt = r.session.runtime_mut().expect("scripts");
    let mut chargen = 0;
    rt.edit_controls(|c| {
        chargen = c.chargen;
        c.chargen = 0;
    });
    let path = r.save_path();
    let _ = std::fs::remove_file(&path);
    step(r, &Input::press(KeyCode::F5));
    r.until("the save to be written", 30, |_, _| path.exists());
    let kept = r.dir.path().join(name);
    std::fs::copy(&path, kept).expect("kept");
    let rt = r.session.runtime_mut().expect("scripts");
    rt.edit_controls(|c| c.chargen = chargen);
}

/// Loads the save kept as `name` over the running game.
fn load(r: &mut Headless, name: &str, before: u16) {
    std::fs::copy(r.dir.path().join(name), r.save_path()).expect("copied");
    step(r, &Input::press(KeyCode::F9));
    let mut frames = 0;
    while done(&r.session, before) || r.session.world_paused() {
        assert!(frames < 6000, "{name} did not load");
        step(r, &Input::default());
        frames += 1;
    }
}

/// Whether the dragon is at its perch. Its touch-down slides it a way over
/// the roof.
fn on_the_tower(r: &Headless) -> bool {
    let at = position(r, alias(r, ALDUIN));
    at.distance(PERCH) < 1000.0 && at.z > 9000.0
}

/// The dragon is on the tower by stage 140, where the reactions to it
/// begin. Stage 120 is only the sight of it.
fn the_dragon_lands(r: &mut Headless) {
    let (mut landed, mut frames) = (false, 0);
    while !done(&r.session, 140) {
        assert!(frames < MAX_FRAMES, "no stage 140");
        step(r, &Input::default());
        landed |= on_the_tower(r);
        frames += 1;
    }
    assert!(
        landed,
        "not on the tower: {}",
        position(r, alias(r, ALDUIN))
    );
}

/// The headsman raises his axe at the dragon's landing: the quest's
/// `NextClip`, which its registration for `FlightLanding` plays.
fn the_dragon_lands_and_the_headsman_hears_it(r: &mut Headless) {
    let headsman = alias(r, HEADSMAN);
    let raised = |r: &Headless| {
        let playing = r.session.playing(headsman);
        playing.iter().any(|c| c.contains("raiseaxe"))
    };
    let mut frames = 0;
    while !(raised(r) && on_the_tower(r)) {
        assert!(
            frames < MAX_FRAMES && !done(&r.session, 140),
            "no axe raised on the tower: {:?}",
            r.session.playing(headsman)
        );
        step(r, &Input::default());
        frames += 1;
    }
    // From the block the player sees him on the tower, as UESP's picture of
    // it has him: the view up and rolled far less than a quarter turn.
    let camera = r.step(&Input::default()).camera;
    let on = camera.view_projection(16.0 / 9.0).project_point3(PERCH);
    assert!(
        on.x.abs() < 1.0 && on.y.abs() < 1.0 && (0.0..=1.0).contains(&on.z),
        "the perch is not seen: {on}"
    );
    let (up, over) = (camera.pitch.to_degrees(), camera.roll.to_degrees().abs());
    assert!((15.0..40.0).contains(&up), "{up}");
    assert!((25.0..55.0).contains(&over), "{over}");
}

/// A session from a new game, with no window and no menus.
pub(crate) fn new_game() -> Option<Headless> {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let setup = open_worldspace(Path::new(&data), None, None, "Tamriel", (0, 0)).expect("Tamriel");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(FakeAudio::timed));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.session.start_opening_when_ready();
    Some(r)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_new_game_reaches_stage_160_with_no_load_and_from_saves_on_the_way() {
    let Some(mut r) = new_game() else {
        return;
    };

    // Stage 0's script sets the morning: it holds against the clock.
    run_to(&mut r, 12);
    let rt = r.session.runtime().expect("scripts");
    let hour = rt.global(GAME_HOUR).expect("GameHour");
    assert!((7.0..7.5).contains(&hour), "{hour}");

    run_to(&mut r, 95);
    // Off the carts the prisoners' hands stay bound: the offset their exit
    // clips ask for while still in the cart state.
    for prisoner in [RALOF, ULFRIC] {
        let id = alias(&r, prisoner);
        let ai = r.console(&format!("ai {:08x}", id.0));
        assert!(ai.contains("offsetboundstanding.hkx"), "{ai}");
    }
    save_as(&mut r, "walking");
    // The one the player is under no truce with must not turn on it.
    let ralof = alias(&r, RALOF);
    run_to(&mut r, 99);
    save_as(&mut r, "flying");
    the_dragon_lands_and_the_headsman_hears_it(&mut r);
    save_as(&mut r, "on-the-tower");
    let me = r.session.runtime().expect("scripts").player();
    let up = |r: &mut Headless| {
        run_to(r, 160);
        let mut frames = 0;
        while r.session.player_on_furniture().is_some() || !r.session.player_controls().movement {
            assert!(frames < 3000, "not up");
            step(r, &Input::default());
            frames += 1;
        }
        for _ in 0..90 {
            step(r, &Input::default());
        }
        let rt = r.session.runtime().expect("scripts");
        assert!(!rt.is_dead(me), "the player died");
        assert_ne!(rt.combat_target(ralof), Some(me), "Ralof turned");
    };
    up(&mut r);
    // And stage 100 lets Ralof and Ulfric loose (`OffsetStop`).
    for prisoner in [RALOF, ULFRIC] {
        let id = alias(&r, prisoner);
        let ai = r.console(&format!("ai {:08x}", id.0));
        assert!(!ai.contains("offsetboundstanding.hkx"), "{ai}");
        assert!(!ai.contains("AnimObjectCuff"), "{ai}");
    }

    load(&mut r, "flying", 120);
    // The save keeps the quest's registration for the landing. The clip is
    // not looked at: the headsman's graph is not saved, and may not be back
    // in its wait by the time the dragon lands.
    let alduin = alias(&r, ALDUIN);
    let rt = r.session.runtime().expect("scripts");
    assert!(rt.wants_animation_events(alduin), "registration lost");
    the_dragon_lands(&mut r);
    up(&mut r);
    load(&mut r, "on-the-tower", 140);
    up(&mut r);
    load(&mut r, "walking", 99);
    the_dragon_lands_and_the_headsman_hears_it(&mut r);
    up(&mut r);
}

pub(crate) fn attack_done(r: &Headless, stage: u16) -> bool {
    let quest = r.session.runtime().and_then(|rt| rt.quest(ATTACK));
    quest.is_some_and(|q| q.stages_done.contains(&stage))
}

/// Both positions are feet: a point a turn of the stairs below or above is
/// not reached.
fn reached(here: glam::Vec3, p: glam::Vec3) -> bool {
    p.truncate().distance(here.truncate()) < 55.0 && (p.z - here.z).abs() < 100.0
}

/// The points of the navmesh's way from `from` to `to`, the next one last;
/// none where it knows no way.
fn way_round(r: &Headless, from: glam::Vec3, to: glam::Vec3) -> Vec<glam::Vec3> {
    let ai = r.session.ai().expect("the AI");
    let path = ai.driver.nav.find_path(from, to, Default::default());
    path.map_or(Vec::new(), |p| p.points.into_iter().skip(1).rev().collect())
}

/// The player at its keys: it goes the way Ralof went, watching him also
/// while it stands, and turns by the mouse.
#[derive(Default, Clone)]
pub(crate) struct Follower {
    trail: Vec<glam::Vec3>,
    at: usize,
    forward: bool,
    /// Radians a mouse count turns, once seen.
    turns: f32,
    frames: u32,
    was_at: glam::Vec3,
    /// Jumps made because it was caught, and frames left of backing off.
    caught: u32,
    back: u32,
    /// Where it last went round before it jumped.
    went_round: glam::Vec3,
    /// Where Ralof was, and frames he has stood close by while it waited.
    leader_was: glam::Vec3,
    waited: u32,
    /// Whether it last walked to the carpet inside the tower's door.
    at_carpet: bool,
    /// The alias of `MQ101` it follows, when that is not Ralof.
    pub(crate) other: Option<u32>,
    /// The one followed by its reference, once `MQ101` holds no alias.
    pub(crate) guide: Option<GlobalFormId>,
    /// It comes up to the one followed, who has stopped.
    close: bool,
    /// The way round what it was caught on, the next point last.
    round: Vec<glam::Vec3>,
    /// It has walked off the trail by [`Follower::head`].
    headed: bool,
    /// Where [`Follower::go_to`] walks to by `round`, and its frames so far.
    bound: Option<(glam::Vec2, u32)>,
}

impl Follower {
    /// One that only walks straight ([`Follower::head`]), turning by
    /// `turns` radians a mouse count.
    pub(crate) fn turning(turns: f32) -> Follower {
        Follower {
            turns,
            ..Follower::default()
        }
    }

    fn key(code: KeyCode, pressed: bool) -> Key {
        Key {
            code,
            pressed,
            repeat: false,
            text: None,
        }
    }

    /// The player was put elsewhere, by a load: it goes on from the point
    /// of the trail nearest to it.
    pub(crate) fn moved(&mut self) {
        self.headed = true;
        self.bound = None;
    }

    /// Lets go of the keys.
    pub(crate) fn stop(&mut self, r: &mut Headless) {
        let mut input = Input::default();
        input.keys.push(Self::key(KeyCode::KeyW, false));
        self.forward = false;
        step(r, &input);
    }

    /// Which of the first `count` points of the trail is nearest to `here`,
    /// one on its level before one a turn of the stairs above or below.
    fn nearest_of(&self, here: glam::Vec3, count: usize) -> usize {
        let off = |p: &glam::Vec3| ((p.z - here.z).abs() >= 100.0, p.distance(here));
        let trail = self.trail.iter().take(count).enumerate();
        let near = trail.min_by(|a, b| {
            let (a, b) = (off(a.1), off(b.1));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        near.map_or(0, |(i, _)| i)
    }

    fn leader(&self, r: &Headless) -> glam::Vec3 {
        let guide = self
            .guide
            .unwrap_or_else(|| alias(r, self.other.unwrap_or(RALOF)));
        position(r, guide)
    }

    fn watch(&mut self, r: &Headless) {
        let leader = self.leader(r);
        if self.trail.last().is_none_or(|p| p.distance(leader) > 50.0) {
            self.trail.push(leader);
        }
    }

    /// Stands for `frames`, still noting where the one followed goes.
    pub(crate) fn stand(&mut self, r: &mut Headless, frames: usize) {
        for _ in 0..frames {
            self.watch(r);
            step(r, &Input::default());
        }
    }

    pub(crate) fn frame(&mut self, r: &mut Headless) {
        use std::f32::consts::{PI, TAU};
        let me = r.session.runtime().expect("scripts").player();
        let here = position(r, me);
        self.watch(r);
        if self.backs_off(r) {
            return;
        }
        // What `go_to` walked by is over.
        self.bound = None;
        // Sent straight past points of the trail: it goes on from the
        // nearest one, not back to the one it left.
        if std::mem::take(&mut self.headed) && !self.trail.is_empty() {
            self.at = self.nearest_of(here, self.trail.len());
            self.round.clear();
        }
        while self.round.last().is_some_and(|p| reached(here, *p)) {
            self.round.pop();
        }
        while self.round.is_empty()
            && self.at + 1 < self.trail.len()
            && reached(here, self.trail[self.at])
        {
            self.at += 1;
        }
        // Ralof stops short of the trigger inside the door.
        let inside = attack_done(r, 22) && !attack_done(r, 25);
        // It walked there past points of the trail, some of them outside:
        // it goes on from the nearest one, not back to the one it left.
        if self.at_carpet && !inside {
            self.at = self.nearest_of(here, self.trail.len());
        }
        self.at_carpet = inside;
        let next = self.round.last().copied();
        let next = next.unwrap_or(self.trail[self.at]);
        let to = if inside { CARPET } else { next } - here;
        let near = if inside { 30.0 } else { 90.0 };
        // Hadvar is followed from a few steps back: at his heels it would
        // be in his way when he steps back.
        let keep = if self.close { 100.0 } else { 250.0 };
        let followed = self.other.is_some() || self.guide.is_some();
        let at_heels = followed && self.leader(r).distance(here) < keep;
        let go = r.session.player_controls().movement
            && !at_heels
            && (to.truncate().length() > near
                || (!inside && (self.at + 1 < self.trail.len() || !self.round.is_empty())));
        // No actor walks through the player: one who stands in Ralof's way
        // on the stairs or at the door steps back.
        let leader = self.leader(r);
        let close = leader.distance(here) < 150.0;
        let stands = !go && close && leader.distance(self.leader_was) < 5.0;
        self.waited = if stands { self.waited + 1 } else { 0 };
        self.leader_was = leader;
        if self.waited > 450 {
            (self.waited, self.back) = (0, 30);
        }
        let mut input = Input::default();
        if go != self.forward {
            self.forward = go;
            input.keys.push(Self::key(KeyCode::KeyW, go));
        }
        let yaw = r.session.camera().yaw;
        if go {
            let off = (to.y.atan2(to.x) - yaw + PI).rem_euclid(TAU) - PI;
            let dx = if self.turns > 0.0 {
                -off / self.turns
            } else {
                10.0
            };
            input.pointer.push(Pointer::Motion { dx, dy: 0.0 });
        }
        // Caught on something: a jump.
        self.frames += 1;
        if self.frames.is_multiple_of(30) {
            input.keys.push(Self::key(KeyCode::Space, false));
        } else if self.frames % 30 == 29 {
            if go && here.distance(self.was_at) < 40.0 && !self.goes_round(r, here) {
                input.keys.push(Self::key(KeyCode::Space, true));
                // Jumping did not do it: back a little way.
                self.caught += 1;
                if self.caught.is_multiple_of(3) {
                    // A straight line to the next point has something
                    // in it, a wall or the stair's pillar: round by the
                    // navmesh, as one who sees the way would go.
                    self.round = way_round(r, here, self.trail[self.at]);
                    // With no way known, or caught on it too: a few
                    // steps back, and from further back on the trail.
                    // A fall off the stairs leaves it far down the way.
                    if self.round.is_empty() || self.caught.is_multiple_of(6) {
                        let near = self.nearest_of(here, self.at + 1);
                        self.at = near.min(self.at.saturating_sub(3));
                        self.round.clear();
                        self.back = 8;
                    }
                }
            }
            self.was_at = here;
        }
        step(r, &input);
        if go && self.turns == 0.0 {
            let turned = (yaw - r.session.camera().yaw) / 10.0;
            if turned.abs() > 1e-6 {
                self.turns = turned.abs();
            }
        }
    }

    /// Caught somewhere new, it takes the navmesh's way first, where that
    /// bends: a jump would put it on top of the torture room's furniture.
    fn goes_round(&mut self, r: &Headless, here: glam::Vec3) -> bool {
        if !self.round.is_empty() || here.distance(self.went_round) < 150.0 {
            return false;
        }
        let way = way_round(r, here, self.trail[self.at]);
        if way.len() < 2 {
            return false;
        }
        (self.went_round, self.round) = (here, way);
        true
    }

    /// A frame of the steps back, when some are left.
    fn backs_off(&mut self, r: &mut Headless) -> bool {
        if self.back == 0 {
            return false;
        }
        self.back -= 1;
        let mut input = Input::default();
        if self.forward {
            self.forward = false;
            input.keys.push(Self::key(KeyCode::KeyW, false));
        }
        input.keys.push(Self::key(KeyCode::KeyS, self.back > 0));
        step(r, &input);
        true
    }

    /// Walks straight at `to`, jumping all the way when `jump`.
    pub(crate) fn head(&mut self, r: &mut Headless, to: glam::Vec3, jump: bool) {
        use std::f32::consts::{PI, TAU};
        self.headed = true;
        let me = r.session.runtime().expect("scripts").player();
        let to = to - position(r, me);
        let go = r.session.player_controls().movement && to.truncate().length() > 40.0;
        let mut input = Input::default();
        if go != self.forward {
            self.forward = go;
            input.keys.push(Self::key(KeyCode::KeyW, go));
        }
        if go {
            let yaw = r.session.camera().yaw;
            let off = (to.y.atan2(to.x) - yaw + PI).rem_euclid(TAU) - PI;
            let dx = -off / self.turns.max(1e-6);
            input.pointer.push(Pointer::Motion { dx, dy: 0.0 });
        }
        if jump {
            let ground = r.session.player_grounded();
            input.keys.push(Self::key(KeyCode::Space, ground));
        }
        step(r, &input);
    }

    /// Walks on to `to` by the navmesh's way, straight where it knows
    /// none. Caught on something, it looks for the way again and jumps,
    /// and every second time steps back first.
    pub(crate) fn go_to(&mut self, r: &mut Headless, to: glam::Vec3) {
        if self.backs_off(r) {
            return;
        }
        let here = position(r, r.session.runtime().expect("scripts").player());
        // A way to somewhere else does not lead there.
        let frames = match self.bound {
            Some((at, n)) if at == to.truncate() => n + 1,
            _ => {
                self.round.clear();
                self.caught = 0;
                0
            }
        };
        self.bound = Some((to.truncate(), frames));
        if frames.is_multiple_of(30) {
            if frames > 0 && here.distance(self.was_at) < 40.0 {
                self.caught += 1;
                self.round.clear();
                if self.caught.is_multiple_of(2) {
                    self.back = 8;
                }
            } else {
                self.caught = 0;
            }
            self.was_at = here;
        }
        if self.round.is_empty() {
            self.round = way_round(r, here, to);
        }
        while self.round.len() > 1 && self.round.last().is_some_and(|p| reached(here, *p)) {
            self.round.pop();
        }
        let next = self.round.last().copied().unwrap_or(to);
        self.head(r, next, self.caught > 0);
    }

    /// Follows until `MQ101DragonAttack` has done `stage`.
    fn to(&mut self, r: &mut Headless, stage: u16) {
        let mut frames = 0;
        while !attack_done(r, stage) {
            assert!(
                frames < 6000,
                "no stage {stage} of the attack: at {}, Ralof at {}",
                position(r, r.session.runtime().expect("scripts").player()),
                position(r, alias(r, RALOF))
            );
            self.frame(r);
            frames += 1;
        }
    }
}

/// From the top of the stairs: Alduin breaks the wall and leaves it, and
/// the player jumps through the hole to the inn and drops to its upper
/// floor, past the triggers of stages 120 and 130. Whether he was seen at the wall: one who waited long
/// finds it broken and him gone.
fn jump_to_the_inn(r: &mut Headless, follower: &mut Follower) -> bool {
    follower.stop(r);
    let alduin = alias(r, ALDUIN);
    let at_the_wall = |r: &Headless| position(r, alduin).distance(WALL) < 300.0;
    let (mut came, mut frames) = (false, 0);
    // Stage 103 is the wall's script, on the graph's `Begin`.
    while !(attack_done(r, 103) && !at_the_wall(r)) {
        came |= at_the_wall(r);
        assert!(frames < 3000, "the wall stands, seen there: {came}");
        step(r, &Input::default());
        frames += 1;
    }
    let me = r.session.runtime().expect("scripts").player();
    let mut next = 0;
    let mut frames = 0;
    // Where it was, and frames left of going round what caught it.
    let (mut was_at, mut round) = (position(r, me), 0u32);
    while !attack_done(r, 130) {
        assert!(frames < 1500, "not at the inn: {}", position(r, me));
        let here = position(r, me).truncate();
        if here.distance(INTO_THE_INN[next].truncate()) < 120.0 && next + 1 < INTO_THE_INN.len() {
            next += 1;
        }
        // It lands on the roof, or through it on the upper floor.
        let under = position(r, me);
        round = round.saturating_sub(1);
        if frames % 30 == 29 {
            if next >= 2 && under.distance(was_at) < 30.0 {
                round = 90;
            }
            was_at = under;
        }
        let to = if round > 0 {
            UNDER_THE_ROOF
        } else if under.x > 16500.0 && under.z < 8950.0 {
            UPSTAIRS
        } else {
            INTO_THE_INN[next]
        };
        // No jump at first: it would hold it under the roof.
        follower.head(r, to, next >= 2 && round < 45);
        frames += 1;
    }
    follower.stop(r);
    assert!(position(r, me).x > WALL.x, "not through the wall");
    assert!(!r.session.runtime().expect("scripts").is_dead(me));
    came
}

/// Stands still for a minute.
fn dawdle(r: &mut Headless, follower: &mut Follower) {
    follower.stop(r);
    for _ in 0..900 {
        step(r, &Input::default());
        follower.watch(r);
    }
}

/// From where stage 130 came: down through the hole in the inn's floor,
/// out to Hadvar, and once the scene with Haming and Torolf has run its
/// course, after him past the ruined house, until stage 160.
fn past_the_ruined_house(r: &mut Headless, follower: &mut Follower) {
    let me = r.session.runtime().expect("scripts").player();
    for way in OUT_OF_THE_INN {
        let mut frames = 0;
        while position(r, me).truncate().distance(way.truncate()) > 60.0 {
            assert!(frames < 900, "not out of the inn: {}", position(r, me));
            follower.head(r, way, false);
            frames += 1;
        }
    }
    follower.stop(r);
    // Out of the inn and on the street.
    assert!(position(r, me).z < 8450.0, "{}", position(r, me));
    let mut frames = 0;
    while !attack_done(r, 151) {
        assert!(frames < 6000, "Hadvar's scene did not get to 151");
        step(r, &Input::default());
        frames += 1;
    }
    let mut after_him = Follower {
        other: Some(HADVAR),
        turns: follower.turns,
        ..Follower::default()
    };
    after_him.to(r, 160);
    after_him.stop(r);
    assert!(attack_done(r, 155), "not past the ledge's trigger");
    // Stage 158 is Hadvar's own walk past the house.
    let mut frames = 0;
    while !attack_done(r, 158) {
        assert!(frames < 3000, "Hadvar: {}", after_him.leader(r));
        step(r, &Input::default());
        frames += 1;
    }
    assert!(!r.session.runtime().expect("scripts").is_dead(me));
}

/// From past the ruined house after Hadvar: Alduin lands on the wall and
/// shouts (stage 162), the player walks up to General Tullius (170) and
/// goes on through the trigger of stage 190. Alduin leaves the wall after
/// the shout. By 190 his strafe is over and he circles the player in a
/// fight, as near as 1250 units from the wall, but not back on it.
fn past_the_yard(r: &mut Headless, turns: f32) {
    let me = r.session.runtime().expect("scripts").player();
    let alduin = alias(r, ALDUIN);
    let mut after_him = Follower {
        other: Some(HADVAR),
        turns,
        ..Follower::default()
    };
    let (mut at_the_wall, mut gone, mut frames) = (false, false, 0);
    while !attack_done(r, 170) {
        assert!(
            frames < 3000,
            "no stage 170: {} Hadvar {} Alduin {}",
            position(r, me),
            position(r, alias(r, HADVAR)),
            position(r, alduin)
        );
        let off = position(r, alduin).distance(YARD_WALL);
        at_the_wall |= off < 600.0;
        gone |= attack_done(r, 162) && off > 1500.0;
        // The trigger of 170 is on General Tullius's side of the yard.
        after_him.close = position(r, alias(r, HADVAR)).distance(YARD) < 300.0;
        after_him.frame(r);
        frames += 1;
    }
    assert!(at_the_wall && attack_done(r, 162), "no Alduin on the wall");
    after_him.close = false;
    after_him.to(r, 190);
    after_him.stop(r);
    assert!(attack_done(r, 168), "the scene with Tullius did not end");
    let off = position(r, alduin).distance(YARD_WALL);
    assert!(gone && off > 600.0, "Alduin on the wall: {gone} {off}");
    assert!(!r.session.runtime().expect("scripts").is_dead(me));
}

/// Loads `name` over the running game: stage `before` of the attack is
/// undone by it.
fn load_in_the_tower(r: &mut Headless, name: &str, before: u16) {
    std::fs::copy(r.dir.path().join(name), r.save_path()).expect("copied");
    step(r, &Input::press(KeyCode::F9));
    let mut frames = 0;
    while attack_done(r, before) || r.session.world_paused() {
        assert!(frames < 6000, "{name} did not load");
        step(r, &Input::default());
        frames += 1;
    }
}

/// From a new game to the yard past stage 190 of the attack, where one
/// goes after Hadvar or Ralof into the keep. The straight way, with no
/// loads; returns what the mouse turns.
pub(crate) fn to_the_choice(r: &mut Headless) -> f32 {
    run_to(r, 160);
    let mut frames = 0;
    while r.session.player_on_furniture().is_some() || !r.session.player_controls().movement {
        assert!(frames < 3000, "not up");
        step(r, &Input::default());
        frames += 1;
    }
    let mut follower = Follower::default();
    follower.to(r, 40);
    jump_to_the_inn(r, &mut follower);
    past_the_ruined_house(r, &mut follower);
    past_the_yard(r, follower.turns);
    follower.turns
}

/// Stage 25 of the attack shuts the tower's door behind the player, and 30
/// comes from the scene inside once Ralof and Ulfric have spoken. From
/// there the way goes up the stairs and through the wall Alduin breaks, and
/// from the inn after Hadvar to stage 190.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn ralof_and_then_hadvar_are_followed_from_the_tower_past_the_yard() {
    let Some(mut r) = new_game() else {
        return;
    };
    run_to(&mut r, 160);
    let mut frames = 0;
    while r.session.player_on_furniture().is_some() || !r.session.player_controls().movement {
        assert!(frames < 3000, "not up");
        step(&mut r, &Input::default());
        frames += 1;
    }
    save_as(&mut r, "up");
    let me = r.session.runtime().expect("scripts").player();
    let alive = |r: &Headless| assert!(!r.session.runtime().expect("scripts").is_dead(me));

    let mut straight = Follower::default();
    straight.to(&mut r, 40);
    assert!(jump_to_the_inn(&mut r, &mut straight), "no Alduin");
    alive(&r);

    // Again, by one who waits at each stop and loads on the way. The way
    // seen up to a save is remembered through its load.
    load_in_the_tower(&mut r, "up", 22);
    let mut slow = Follower::default();
    dawdle(&mut r, &mut slow);
    slow.to(&mut r, 22);
    let seen = slow.clone();
    save_as(&mut r, "at-the-door");
    slow.to(&mut r, 25);
    load_in_the_tower(&mut r, "at-the-door", 25);
    let mut slow = seen;
    slow.stop(&mut r);
    slow.to(&mut r, 25);
    // Saved first: stage 30 can come while it stands.
    save_as(&mut r, "inside");
    let seen = slow.clone();
    dawdle(&mut r, &mut slow);
    slow.to(&mut r, 30);
    load_in_the_tower(&mut r, "inside", 30);
    let mut slow = seen;
    slow.stop(&mut r);
    slow.to(&mut r, 40);
    dawdle(&mut r, &mut slow);
    save_as(&mut r, "at-the-wall");
    jump_to_the_inn(&mut r, &mut slow);
    // The wall that opened stands open after a load.
    load_in_the_tower(&mut r, "at-the-wall", 120);
    jump_to_the_inn(&mut r, &mut slow);
    alive(&r);

    // On to the ruined house, and again from a save made in the inn.
    save_as(&mut r, "at-the-inn");
    past_the_ruined_house(&mut r, &mut slow);
    load_in_the_tower(&mut r, "at-the-inn", 151);
    past_the_ruined_house(&mut r, &mut slow);

    // On past the yard, and again from a save made behind the house.
    save_as(&mut r, "past-the-house");
    past_the_yard(&mut r, slow.turns);
    load_in_the_tower(&mut r, "past-the-house", 170);
    past_the_yard(&mut r, slow.turns);

    // And from a save made while Alduin is on his way down to the wall.
    load_in_the_tower(&mut r, "past-the-house", 170);
    for _ in 0..90 {
        step(&mut r, &Input::default());
    }
    let alduin = alias(&r, ALDUIN);
    assert!(position(&r, alduin).distance(YARD_WALL) > 600.0, "there");
    assert!(!attack_done(&r, 162));
    save_as(&mut r, "coming-down");
    let mut frames = 0;
    while !attack_done(&r, 162) {
        assert!(frames < 3000, "Alduin: {}", position(&r, alduin));
        step(&mut r, &Input::default());
        frames += 1;
    }
    load_in_the_tower(&mut r, "coming-down", 162);
    past_the_yard(&mut r, slow.turns);

    // And on into the keep, on Hadvar's side, to the gear.
    into_the_keep(&mut r, Side::Hadvar, slow.turns);
    to_the_gear(&mut r, Side::Hadvar, slow.turns);
    open_the_gear(&mut r, Side::Hadvar, slow.turns);
    alive(&r);
}
