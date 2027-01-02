//! Saves on the real game data, headless: a scripted session in Whiterun
//! saved, loaded into a fresh game, and every piece of observable state
//! compared (the completeness audit of issue #101).
//!
//! The session: Whiterun at a new game, the player outside the Bannered
//! Mare, the exterior streamed, collision, scripts and AI running. Then
//! it knocks clutter loose (one item left to settle, one in flight when
//! saved), gives, drops and reads items, opens a container and takes
//! from it, damages the player's health, casts a lasting spell on the
//! player, commits a theft, eats an ingredient (learning its effect),
//! talks to someone and kills someone (a ragdoll). It saves, loads into
//! a fresh game (new runtime from the save, new AI and collision), and
//! diffs: the runtime's state field by field, each running actor's
//! package and procedure, the moved clutter and the ragdolls. What
//! differs is printed; the categories a save must keep are asserted.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it saves_real:: -- --ignored --skip viewer_saves_real --nocapture --test-threads 1
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_ai::{AiConfig, GameTime};
use sky_game::boot::{GameLog, VfsScripts, boot};
use sky_game::doors::{self, Destination};
use sky_game::exterior::ExteriorStream;
use sky_game::live::{LiveAi, LiveConfig, LiveFrame};
use sky_game::physics::{PhysicsData, PhysicsSink, collision_layers, vfs_source};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::stream::StreamConfig;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::{Runtime, RuntimeSnapshot};
use sky_save::{PlayerState, SaveGame, SaveInfo, Space};
use sky_world::World;

const THREADS: usize = 4;
const DT: f32 = 1.0 / 30.0;
const TIME_SCALE: f32 = 20.0;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// The record `sig` whose editor id is `edid`.
fn by_edid(world: &World<'_>, sig: [u8; 4], edid: &str) -> Option<GlobalFormId> {
    world.ids_with_signature(sig).into_iter().find(|&id| {
        world
            .with_record(id, |_, body| {
                let d = body.data();
                d.len() >= 6 && &d[..4] == b"EDID" && {
                    let n = usize::from(u16::from_le_bytes([d[4], d[5]]));
                    d.get(6..6 + n)
                        .is_some_and(|s| s.strip_suffix(&[0]).unwrap_or(s) == edid.as_bytes())
                }
            })
            .and_then(Result::ok)
            .unwrap_or(false)
    })
}

fn signature(world: &World<'_>, id: GlobalFormId) -> Option<[u8; 4]> {
    world
        .with_record(id, |info, _| info.signature.0)
        .and_then(Result::ok)
}

fn mare_door_outside(world: &World<'_>, setup: &sky_game::setup::CellSetup) -> Vec3 {
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let link = setup
        .refs
        .iter()
        .filter_map(|r| r.teleport)
        .find(|l| {
            matches!(
                doors::destination(world, l.door, l.position),
                Some(Destination::Exterior { world, .. }) if world == ws
            )
        })
        .expect("a door to Whiterun");
    Vec3::from(link.position)
}

struct Town {
    world: Arc<World<'static>>,
    vfs: Arc<sky_vfs::Vfs>,
    ws: GlobalFormId,
    host: ScriptHost,
    stream: ExteriorStream,
    collision: CollisionWorld,
    scene: RecordingScene,
    ai: LiveAi,
    player: Vec3,
    clock: SkyClock,
}

impl Town {
    /// Whiterun outside the Mare: a new game, or (`load`) the runtime a
    /// save restored, with its game's own state given to the AI and the
    /// collision.
    fn new(load: Option<(Runtime, sky_save::WorldState, f32)>) -> Option<Town> {
        let data = data_dir()?;
        let setup =
            sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
        let world = Arc::clone(&setup.world);
        let ws = world.worldspace_id("WhiterunWorld").expect("worldspace");
        let player = mare_door_outside(&world, &setup);
        let mut host = ScriptHost::new(HostConfig::default());
        let mut hour = 8.0;
        let state = match load {
            Some((rt, state, h)) => {
                host.set_runtime(rt);
                hour = h;
                Some(state)
            }
            None => {
                let b = boot(
                    Arc::clone(&world),
                    Arc::clone(&setup.vfs),
                    GameLog::new(None).expect("log"),
                )
                .expect("script startup");
                host.set_runtime(b.runtime);
                None
            }
        };
        let cfg = StreamConfig {
            radius: 2,
            unload_distance: 4,
            ..StreamConfig::default()
        };
        let stream = ExteriorStream::with_refs(Arc::clone(&world), ws, cfg, THREADS, true);
        let mut collision = CollisionWorld::with_layers(
            vfs_source(Arc::clone(&setup.vfs)),
            THREADS,
            collision_layers(&world).unwrap_or_default(),
        );
        let capsule = PhysicsData::read(&world).player();
        let mut ai = LiveAi::for_world(
            Arc::clone(&world),
            Some(sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs))),
            LiveConfig {
                // No time budget: how many actors a frame ticks must not
                // depend on the machine.
                ai: AiConfig {
                    budget: Duration::from_secs(3600),
                    ..AiConfig::default()
                },
                capsule,
                ..LiveConfig::default()
            },
        )
        .expect("ai worker");
        ai.attach(&mut host);
        if let Some(state) = state {
            sky_game::saves::apply_world(state, Some(&mut ai), Some(&mut collision));
        }
        Some(Town {
            world,
            vfs: Arc::clone(&setup.vfs),
            ws,
            host,
            stream,
            collision,
            scene: RecordingScene::default(),
            ai,
            player,
            clock: SkyClock::new(hour, TIME_SCALE),
        })
    }

    fn rt(&mut self) -> &mut Runtime {
        self.host.runtime_mut().expect("runtime")
    }

    /// One frame as the viewer runs it: stream, collision, scripts, AI;
    /// `dt` 0 runs everything without time passing (the simulation does
    /// not step).
    fn frame(&mut self, dt: f32) {
        self.clock.advance(dt);
        let mut sink = PhysicsSink {
            scene: &mut self.scene,
            world: Some(&mut self.collision),
        };
        self.stream
            .update_scripted(&mut sink, &mut self.host, self.player, dt);
        self.collision.update(Duration::from_millis(4));
        self.collision.set_focus(self.player);
        if dt > 0.0 {
            self.collision.step();
            self.collision.step();
        }
        let poses = self.collision.take_pose_updates(1.0);
        self.host.bodies_moved(&poses);
        self.host.frame(
            &mut PhysicsSink {
                scene: &mut self.scene,
                world: Some(&mut self.collision),
            },
            &FrameInput {
                dt: Duration::from_secs_f32(dt),
                clock: self.clock,
                player: self.player,
                yaw: 0.0,
            },
        );
        let cells: Vec<(GlobalFormId, CellKey)> = self
            .stream
            .loaded_grids()
            .into_iter()
            .filter_map(|g| Some((self.world.exterior_id(self.ws, g.0, g.1)?, CellKey::Grid(g))))
            .collect();
        let days = self.host.game_days().unwrap_or(8.0 / 24.0);
        let stream = &self.stream;
        let ready = |p: Vec3| stream.ready_around(p, 0);
        self.ai.update(LiveFrame {
            world: &self.world,
            host: Some(&mut self.host),
            scene: &mut self.scene,
            collision: Some(&mut self.collision),
            here: Some(SpaceKey::Exterior(self.ws)),
            cells: &cells,
            player: self.player,
            view: Vec3::ZERO,
            dt,
            time: GameTime::from_days_since_start(days),
            ground_ready: &ready,
        });
    }

    /// Frames of `dt` until the cells around the player are in, the
    /// runtime runs, the collision settled and the AI's reads are in.
    fn settle(&mut self, dt: f32) {
        let t = Instant::now();
        while !(self.stream.ready_around(self.player, 2) && self.host.is_running()) {
            self.frame(dt);
            assert!(t.elapsed() < Duration::from_secs(180), "never streamed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            self.collision.settle(Duration::from_secs(120)),
            "collision never settled"
        );
        self.frame(dt);
        while self.ai.pending() > 0 || self.host.jobs_pending() > 0 {
            assert!(
                t.elapsed() < Duration::from_secs(240),
                "AI reads never came"
            );
            std::thread::sleep(Duration::from_millis(5));
            self.frame(dt);
        }
        self.frame(dt);
        eprintln!("settled in {:.2?}", t.elapsed());
    }

    /// The loaded references with a base of record type `sig`, nearest
    /// the player first.
    fn nearby(&mut self, sig: [u8; 4]) -> Vec<GlobalFormId> {
        let player = self.player;
        let ids = self.host.reference_ids();
        let world = Arc::clone(&self.world);
        let rt = self.rt();
        let mut found: Vec<(f32, GlobalFormId)> = ids
            .into_iter()
            .filter(|&id| !rt.is_disabled(id))
            .filter_map(|id| {
                let base = rt.base_of(id)?;
                (signature(&world, base) == Some(sig)).then_some(())?;
                let at = Vec3::from(rt.position(id)?);
                Some((at.distance(player), id))
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|f| f.1).collect()
    }
}

/// What the game shows of itself, for the diff.
#[derive(Debug)]
struct View {
    runtime: RuntimeSnapshot,
    /// Each running actor: package, procedure (as its memory) and feet.
    ai: BTreeMap<GlobalFormId, (sky_ai::ActorMemory, Vec3, Option<sky_ai::furniture::Seat>)>,
    bodies: Vec<sky_physics::BodyState>,
    ragdolls: Vec<sky_physics::RagdollState>,
    game_days: f64,
}

fn view(t: &mut Town) -> View {
    let memories = t.ai.memories();
    let ai = memories
        .into_iter()
        .filter_map(|m| {
            let a = t.ai.driver.ai.actor(m.reference)?;
            Some((m.reference, (m.clone(), a.feet(), a.using())))
        })
        .collect();
    View {
        runtime: t.rt().snapshot(),
        ai,
        bodies: t.collision.body_states(),
        ragdolls: t.collision.ragdoll_states(),
        game_days: t.host.game_days().unwrap_or_default(),
    }
}

/// The differences between the runtime snapshots, by field (lists: the
/// counts and the first entry that differs).
fn runtime_diff(a: &RuntimeSnapshot, b: &RuntimeSnapshot) -> Vec<String> {
    fn list<T: PartialEq + std::fmt::Debug>(name: &str, x: &[T], y: &[T], out: &mut Vec<String>) {
        if x == y {
            return;
        }
        let i = x.iter().zip(y).position(|(p, q)| p != q);
        let show = |v: &[T], i: Option<usize>| {
            i.and_then(|i| v.get(i))
                .map(|e| format!("{e:?}"))
                .unwrap_or_default()
        };
        let mut s = format!(
            "{name}: {} vs {} entries; first difference at {i:?}: {} | {}",
            x.len(),
            y.len(),
            show(x, i),
            show(y, i)
        );
        s.truncate(600);
        out.push(s);
    }
    fn one<T: PartialEq + std::fmt::Debug>(name: &str, x: &T, y: &T, out: &mut Vec<String>) {
        if x != y {
            let mut s = format!("{name}: {x:?} | {y:?}");
            s.truncate(600);
            out.push(s);
        }
    }
    // Every field, by destructuring: a field added later fails to compile
    // here until the audit compares it.
    let RuntimeSnapshot {
        actor_values,
        actors,
        aliases,
        aliases_gave,
        anim_registrations,
        anim_waiting,
        attached,
        barter,
        books,
        character,
        race_switch,
        deferred_kills,
        clock_game,
        clock_real,
        combat_targets,
        commands,
        controls,
        crafting,
        created_refs,
        crime,
        dialogue_added,
        dialogue_entered,
        dialogue_said,
        dialogue_said_by,
        dialogue_said_by_all,
        dialogue_talked,
        essential,
        evaluate,
        favorites,
        form_lists,
        fragments,
        globals,
        inventories,
        inventory_filters,
        items,
        keyword_data,
        leveled,
        loaded,
        lockpicking,
        magic,
        markers,
        next_sound_instance,
        owners,
        packages,
        paused,
        pickpocket,
        player_marker,
        questions,
        progression,
        protected,
        quests,
        reactions,
        refs,
        refused_quests,
        registrations,
        resets,
        riders,
        cart_idles,
        rng,
        say_waiting,
        scenes,
        script_effects,
        bodies,
        shouts,
        powers_used,
        sound_plays,
        sound_waiting,
        speech,
        started_once,
        stats,
        story,
        followers,
        teammates,
        breath,
        harvested,
        teleports,
        tethers,
        held_idles,
        timers,
        triggers,
        user_logs,
        vm,
        weather,
        ghosts,
        invulnerable,
        pc_dialogue,
        off_stealth_meter,
        cleared,
        flying,
        forced_landing,
        sight,
        delayed_activations,
        object_states,
        wrecks,
        causes,
        earlier_runs,
        torch,
        deleting,
        scales,
        translations,
    } = a;
    let sky_papyrus::VmSnapshot {
        arrays,
        objects,
        instances,
        stacks,
        queue,
        next_stack,
        clock,
    } = vm;
    let mut o = Vec::new();
    list("vm.instances", instances, &b.vm.instances, &mut o);
    list("vm.stacks", stacks, &b.vm.stacks, &mut o);
    list("vm.arrays", arrays, &b.vm.arrays, &mut o);
    list("vm.objects", objects, &b.vm.objects, &mut o);
    list("vm.queue", queue, &b.vm.queue, &mut o);
    // Restore sets the counter, and the fresh game starts more stacks while
    // it settles, so it only moves on; a counter behind the saved one could
    // hand out an id a saved stack holds.
    if b.vm.next_stack < *next_stack {
        o.push(format!(
            "vm.next_stack: {next_stack} | {} (behind)",
            b.vm.next_stack
        ));
    }
    one("vm.clock", clock, &b.vm.clock, &mut o);
    list("actor_values", actor_values, &b.actor_values, &mut o);
    list("actors", actors, &b.actors, &mut o);
    list("aliases", aliases, &b.aliases, &mut o);
    list("aliases_gave", aliases_gave, &b.aliases_gave, &mut o);
    list(
        "anim_registrations",
        anim_registrations,
        &b.anim_registrations,
        &mut o,
    );
    list("anim_waiting", anim_waiting, &b.anim_waiting, &mut o);
    list("attached", attached, &b.attached, &mut o);
    one("barter", barter, &b.barter, &mut o);
    one("books", books, &b.books, &mut o);
    one("character", character, &b.character, &mut o);
    one("race switch", race_switch, &b.race_switch, &mut o);
    one("deferred kills", deferred_kills, &b.deferred_kills, &mut o);
    one("clock_game", clock_game, &b.clock_game, &mut o);
    one("clock_real", clock_real, &b.clock_real, &mut o);
    list("combat_targets", combat_targets, &b.combat_targets, &mut o);
    list("commands", commands, &b.commands, &mut o);
    one("controls", controls, &b.controls, &mut o);
    one("crafting", crafting, &b.crafting, &mut o);
    one("created_refs", created_refs, &b.created_refs, &mut o);
    one("crime", crime, &b.crime, &mut o);
    list("dialogue_added", dialogue_added, &b.dialogue_added, &mut o);
    let inside = &b.dialogue_entered;
    list("dialogue_entered", dialogue_entered, inside, &mut o);
    list("dialogue_said", dialogue_said, &b.dialogue_said, &mut o);
    let by = &b.dialogue_said_by;
    list("dialogue_said_by", dialogue_said_by, by, &mut o);
    let all = &b.dialogue_said_by_all;
    list("dialogue_said_by_all", dialogue_said_by_all, all, &mut o);
    list(
        "dialogue_talked",
        dialogue_talked,
        &b.dialogue_talked,
        &mut o,
    );
    list("essential", essential, &b.essential, &mut o);
    list("ghosts", ghosts, &b.ghosts, &mut o);
    list("invulnerable", invulnerable, &b.invulnerable, &mut o);
    list("pc_dialogue", pc_dialogue, &b.pc_dialogue, &mut o);
    list(
        "off_stealth_meter",
        off_stealth_meter,
        &b.off_stealth_meter,
        &mut o,
    );
    list("cleared", cleared, &b.cleared, &mut o);
    list("flying", flying, &b.flying, &mut o);
    list("forced_landing", forced_landing, &b.forced_landing, &mut o);
    list(
        "sight",
        &sight.registrations,
        &b.sight.registrations,
        &mut o,
    );
    list("evaluate", evaluate, &b.evaluate, &mut o);
    list(
        "delayed",
        delayed_activations,
        &b.delayed_activations,
        &mut o,
    );
    list("object_states", object_states, &b.object_states, &mut o);
    list("wrecks", wrecks, &b.wrecks, &mut o);
    list("causes", causes, &b.causes, &mut o);
    list("earlier_runs", earlier_runs, &b.earlier_runs, &mut o);
    one("favorites", favorites, &b.favorites, &mut o);
    list("form_lists", form_lists, &b.form_lists, &mut o);
    list("fragments", fragments, &b.fragments, &mut o);
    list("globals", globals, &b.globals, &mut o);
    list("inventories", inventories, &b.inventories, &mut o);
    list(
        "inventory_filters",
        inventory_filters,
        &b.inventory_filters,
        &mut o,
    );
    one("items", items, &b.items, &mut o);
    list("keyword_data", keyword_data, &b.keyword_data, &mut o);
    list("leveled", leveled, &b.leveled, &mut o);
    list("loaded", loaded, &b.loaded, &mut o);
    one("lockpicking", lockpicking, &b.lockpicking, &mut o);
    one("magic", magic, &b.magic, &mut o);
    one("markers", markers, &b.markers, &mut o);
    one(
        "next_sound_instance",
        next_sound_instance,
        &b.next_sound_instance,
        &mut o,
    );
    one("owners", owners, &b.owners, &mut o);
    list("packages", packages, &b.packages, &mut o);
    list("paused", paused, &b.paused, &mut o);
    one("pickpocket", pickpocket, &b.pickpocket, &mut o);
    one("player_marker", player_marker, &b.player_marker, &mut o);
    list("questions", questions, &b.questions, &mut o);
    one("progression", progression, &b.progression, &mut o);
    list("protected", protected, &b.protected, &mut o);
    list("quests", quests, &b.quests, &mut o);
    list("reactions", reactions, &b.reactions, &mut o);
    list("refs", refs, &b.refs, &mut o);
    list("refused_quests", refused_quests, &b.refused_quests, &mut o);
    list("registrations", registrations, &b.registrations, &mut o);
    one("resets", resets, &b.resets, &mut o);
    one("riders", riders, &b.riders, &mut o);
    list("cart_idles", cart_idles, &b.cart_idles, &mut o);
    one("rng", rng, &b.rng, &mut o);
    list("say_waiting", say_waiting, &b.say_waiting, &mut o);
    one("scenes", scenes, &b.scenes, &mut o);
    one("shouts", shouts, &b.shouts, &mut o);
    list("powers_used", powers_used, &b.powers_used, &mut o);
    list("sound_plays", sound_plays, &b.sound_plays, &mut o);
    list("sound_waiting", sound_waiting, &b.sound_waiting, &mut o);
    one("speech", speech, &b.speech, &mut o);
    list("started_once", started_once, &b.started_once, &mut o);
    list("stats", stats, &b.stats, &mut o);
    one("story", story, &b.story, &mut o);
    if followers != &b.followers {
        o.push("followers".into());
    }
    list("teammates", teammates, &b.teammates, &mut o);
    if *harvested != b.harvested {
        o.push("harvested".into());
    }
    one("deleting", deleting, &b.deleting, &mut o);
    one("scales", scales, &b.scales, &mut o);
    one("translations", translations, &b.translations, &mut o);
    if torch.to_bits() != b.torch.to_bits() {
        o.push("torch".into());
    }
    if breath.to_bits() != b.breath.to_bits() {
        o.push("breath".into());
    }
    list("script_effects", script_effects, &b.script_effects, &mut o);
    list("bodies", bodies, &b.bodies, &mut o);
    list("teleports", teleports, &b.teleports, &mut o);
    one("tethers", tethers, &b.tethers, &mut o);
    list("held_idles", held_idles, &b.held_idles, &mut o);
    list("timers", timers, &b.timers, &mut o);
    one("triggers", triggers, &b.triggers, &mut o);
    list("user_logs", user_logs, &b.user_logs, &mut o);
    one("weather", weather, &b.weather, &mut o);
    o
}

/// The scripted session (see the module docs). Returns the references
/// it touched: (clutter at rest, clutter in flight, the dead).
fn play(
    t: &mut Town,
) -> (
    Option<GlobalFormId>,
    Option<GlobalFormId>,
    Option<GlobalFormId>,
) {
    let world = Arc::clone(&t.world);
    let me = t.rt().player();
    // Some AI time first: actors on their way, at their furniture.
    for _ in 0..(20.0 / DT) as usize {
        t.frame(DT);
    }
    // Clutter: up to 64 placed bodies knocked loose (most settle), and
    // one thrown up to be in the air at the save.
    let mut clutter = Vec::new();
    for id in t.host.reference_ids() {
        if t.collision.activate(id.0) {
            clutter.push((
                t.rt()
                    .position(id)
                    .map_or(f32::MAX, |p| Vec3::from(p).distance(t.player)),
                id,
            ));
        }
        if clutter.len() > 64 {
            break;
        }
    }
    clutter.sort_by(|a, b| a.0.total_cmp(&b.0));
    let resting = clutter.first().map(|c| c.1);
    let flying = clutter.get(1).map(|c| c.1);
    eprintln!("clutter: {resting:?} to rest, {flying:?} to fly");
    // Items: given, one dropped, a container opened and taken from.
    let ingredient = sky_game::player::find_item(&world, "Wheat").expect("Wheat");
    t.rt().add_item(me, ingredient, 3);
    let dropped = t.rt().drop_item(me, ingredient, 1);
    eprintln!("dropped {dropped:?}");
    if let Some(&chest) = t.nearby(*b"CONT").first() {
        t.rt().fill_inventory(chest);
        let held = t.rt().inventory(chest);
        if let Some((&item, _)) = held.items.iter().next() {
            let n = t.rt().transfer(chest, me, item, 1);
            eprintln!("took {n} of {item:?} from {chest:?}");
        }
    }
    // Actor values, a lasting spell, a theft.
    t.rt().damage_actor_value(me, "Health", 30.0);
    if let Some(item) = t.rt().find_magic_item("Oakflesh") {
        let a = t.rt().apply_magic(sky_runtime::magic::Cast {
            item: &item,
            target: me,
            caster: Some(me),
            seconds: None,
            splash: false,
        });
        eprintln!("Oakflesh: {a:?}");
    }
    let npcs = t.nearby(*b"NPC_");
    if let Some(&victim) = npcs.first() {
        let r = t.rt().commit_crime(
            sky_runtime::crime::CrimeKind::Theft(40.0),
            victim,
            &npcs[1..npcs.len().min(3)],
        );
        eprintln!("theft from {victim:?}: {r:?}");
    }
    // A book read, an ingredient eaten, a conversation.
    if let Some(book) = by_edid(&world, *b"BOOK", "SkillAlchemy1") {
        t.rt().add_item(me, book, 1);
        let r = t
            .rt()
            .read_book(me, book, sky_runtime::books::ReadFrom::Inventory);
        eprintln!("read {book:?}: {r:?}");
        // A favourite on a key.
        t.rt().toggle_favorite(book);
        assert!(t.rt().assign_hotkey(book, 2));
    }
    let eaten = t.rt().eat_ingredient(ingredient);
    eprintln!("ate wheat: {eaten}");
    if let Some(&speaker) = npcs.get(1) {
        let lines = t.rt().dialogue_start(speaker);
        eprintln!("talked to {speaker:?}: {} lines", lines.len());
        t.rt().dialogue_end(speaker);
    }
    // A death: the body falls as a ragdoll.
    let dead = npcs
        .iter()
        .copied()
        .skip(2)
        .find(|&n| !t.host.runtime().is_some_and(|rt| rt.is_essential(n)));
    if let Some(d) = dead {
        let killed = t.rt().kill(d, None);
        eprintln!("killed {d:?}: {killed}");
    }
    for _ in 0..(5.0 / DT) as usize {
        t.frame(DT);
    }
    if let Some(f) = flying {
        assert!(t.collision.kick(f.0, Vec3::new(0.0, 0.0, 400.0)));
    }
    t.frame(DT);
    (resting, flying, dead)
}

fn save(t: &mut Town) -> SaveGame {
    let days = t.host.game_days().unwrap_or_default();
    // What the viewer's save costs its frame.
    let started = std::time::Instant::now();
    let runtime = t.rt().snapshot();
    let snapshot = started.elapsed();
    let started = std::time::Instant::now();
    let world = sky_game::saves::world_state(Some(&t.ai), Some(&t.collision));
    println!(
        "snapshot: runtime {snapshot:.2?}, AI and physics {:.2?}",
        started.elapsed()
    );
    SaveGame {
        info: SaveInfo {
            description: "audit".into(),
            game_days: days,
            saved_at: 0,
            plugins: Vec::new(),
            ..Default::default()
        },
        player: Some(PlayerState {
            space: Space::Exterior(t.ws),
            position: t.player.to_array(),
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            drawn: false,
            third_person: false,
        }),
        runtime,
        world,
    }
}

#[test]
#[ignore]
fn a_whiterun_session_saved_and_loaded_into_a_fresh_game_keeps_its_state() {
    // About the hour at which issue #300 was seen.
    saved_and_loaded(8.0115);
}

#[test]
#[ignore]
fn a_session_saved_as_a_far_actor_reaches_its_patrol_point_keeps_its_state() {
    // At this hour the save catches the actor 0x37080, beyond the full
    // simulation's radius, within its tolerance of its patrol point
    // (issue #300).
    saved_and_loaded(8.0074);
}

/// The audit of a session begun at game hour `start`. Its clock runs by
/// frames of [`DT`] alone, never by how long the machine takes to
/// stream, so every run is the same.
fn saved_and_loaded(start: f32) {
    let Some(mut a) = Town::new(None) else {
        return;
    };
    a.settle(0.0);
    for _ in 0..((start - 8.0) * 3600.0 / TIME_SCALE / DT).round() as usize {
        a.frame(DT);
    }
    let (resting, flying, dead) = play(&mut a);
    let before = view(&mut a);
    let save = save(&mut a);
    // `SKY_SAVE_AUDIT_LEGACY`: the save as a build from before the game
    // sections wrote it (no `AIPR`, `PHYS`, `RGDL`, `SOND`), to list what
    // such a save loses; the assertions on those are skipped.
    let legacy = std::env::var_os("SKY_SAVE_AUDIT_LEGACY").is_some();
    let names: Vec<&str> = a
        .world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let bytes = if legacy {
        sky_save::write_without(&save, &names, &[*b"AIPR", *b"PHYS", *b"RGDL", *b"SOND"])
    } else {
        sky_save::write(&save, a.world.load_order())
    };
    let (back, report) = sky_save::read(&bytes, a.world.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    eprintln!(
        "saved {:.1} KiB: {} actor memories, {} bodies, {} ragdolls",
        bytes.len() as f64 / 1024.0,
        back.world.ai.len(),
        back.world.bodies.len(),
        back.world.ragdolls.len()
    );
    // A fresh game from the save, as the viewer's load does (scripts
    // linked on the worker), with no time passing while it settles.
    let mut rt = Runtime::new(
        Arc::clone(&a.world),
        VfsScripts(Arc::clone(&a.vfs)),
        GameLog::new(None).expect("log"),
    );
    let r = rt.restore(&back.runtime);
    assert_eq!(r.refs_dropped + r.vm.stacks_dropped, 0, "{r:?}");
    let hour = (back.info.game_days * 24.0).rem_euclid(24.0) as f32;
    let mut b = Town::new(Some((rt, back.world.clone(), hour))).expect("town");
    b.settle(0.0);
    let after = view(&mut b);

    // The diff.
    let mut lost = runtime_diff(&before.runtime, &after.runtime);
    let mut ai_lost = 0;
    for (id, (m, feet, seat)) in &before.ai {
        match after.ai.get(id) {
            None => lost.push(format!("ai {id:?}: not running after the load")),
            Some((n, f, s)) => {
                if n.package != m.package || n.procedure != m.procedure || s != seat {
                    ai_lost += 1;
                    lost.push(format!(
                        "ai {id:?}: {:?} {:?} {seat:?} | {:?} {:?} {s:?}",
                        m.package, m.procedure.phase, n.package, n.procedure.phase
                    ));
                }
                if f.distance(*feet) > 64.0 {
                    lost.push(format!("ai {id:?}: at {feet} | {f}"));
                }
            }
        }
    }
    let near = |x: Vec3, y: Vec3, e: f32| x.distance(y) <= e;
    for s in &before.bodies {
        match after
            .bodies
            .iter()
            .find(|t| (t.key, t.part) == (s.key, s.part))
        {
            None => lost.push(format!(
                "body {:x}/{}: not moving after the load",
                s.key, s.part
            )),
            Some(t) => {
                if !near(s.position, t.position, 1.0)
                    || !near(s.velocity, t.velocity, 1.0)
                    || s.asleep != t.asleep
                {
                    lost.push(format!("body {:x}: {s:?} | {t:?}", s.key));
                }
            }
        }
    }
    for s in &before.ragdolls {
        match after.ragdolls.iter().find(|t| t.key == s.key) {
            None => lost.push(format!("ragdoll {:x}: none after the load", s.key)),
            Some(t) => {
                for (x, y) in s.bodies.iter().zip(&t.bodies) {
                    if !near(x.position, y.position, 1.0) {
                        lost.push(format!(
                            "ragdoll {:x} node {}: {x:?} | {y:?}",
                            s.key, x.node
                        ));
                        break;
                    }
                }
            }
        }
    }
    if (before.game_days - after.game_days).abs() > 1e-6 {
        lost.push(format!(
            "game days {} | {}",
            before.game_days, after.game_days
        ));
    }
    eprintln!(
        "{} actors running, {} moved bodies, {} ragdolls before the save",
        before.ai.len(),
        before.bodies.len(),
        before.ragdolls.len()
    );
    eprintln!("--- what differs after the load ({}):", lost.len());
    for l in &lost {
        eprintln!("  {l}");
    }

    // What a save must keep.
    let rt_a = &before.runtime;
    let rt_b = &after.runtime;
    assert_eq!(rt_a.quests, rt_b.quests);
    // The clock globals follow the sky's clock, which the load sets from
    // the save's game days: they may differ by a game second.
    assert_eq!(rt_a.globals.len(), rt_b.globals.len());
    for (x, y) in rt_a.globals.iter().zip(&rt_b.globals) {
        assert_eq!(x.0, y.0);
        assert!(
            (x.1 - y.1).abs() <= 1e-3 * x.1.abs().max(1.0),
            "{x:?} | {y:?}"
        );
    }
    assert_eq!(rt_a.inventories, rt_b.inventories);
    assert_eq!(rt_a.items, rt_b.items);
    assert_eq!(rt_a.crime, rt_b.crime);
    assert_eq!(rt_a.books, rt_b.books);
    assert_eq!(rt_a.crafting, rt_b.crafting);
    assert_eq!(rt_a.dialogue_said, rt_b.dialogue_said);
    assert_eq!(rt_a.dialogue_talked, rt_b.dialogue_talked);
    assert_eq!(rt_a.weather, rt_b.weather);
    assert_eq!(rt_a.magic, rt_b.magic);
    let player_values = |s: &RuntimeSnapshot| {
        s.actor_values
            .iter()
            .find(|v| v.id == GlobalFormId::new(0, 0x14))
            .cloned()
    };
    assert_eq!(player_values(rt_a), player_values(rt_b));
    assert!(!before.ai.is_empty(), "actors ran");
    if legacy {
        return;
    }
    assert_eq!(ai_lost, 0, "every actor resumes its procedure");
    assert!(
        before.ai.keys().all(|k| after.ai.contains_key(k)),
        "every actor runs again"
    );
    if let Some(r) = resting {
        assert!(before.bodies.iter().any(|s| s.key == r.0));
    }
    if let Some(f) = flying {
        let s = before
            .bodies
            .iter()
            .find(|s| s.key == f.0)
            .expect("in flight");
        let t = after
            .bodies
            .iter()
            .find(|s| s.key == f.0)
            .expect("in flight after");
        assert!(s.velocity.z > 100.0 && (s.velocity - t.velocity).length() < 1.0);
    }
    for s in &before.bodies {
        let t = after
            .bodies
            .iter()
            .find(|t| (t.key, t.part) == (s.key, s.part))
            .unwrap_or_else(|| panic!("body {:x} lost", s.key));
        assert!(near(s.position, t.position, 1.0), "{s:?} | {t:?}");
        assert_eq!(s.asleep, t.asleep, "{s:?} | {t:?}");
    }
    if let Some(d) = dead {
        let s = before.ragdolls.iter().find(|r| r.key == d.0);
        let t = after.ragdolls.iter().find(|r| r.key == d.0);
        if let (Some(s), Some(t)) = (s, t) {
            for (x, y) in s.bodies.iter().zip(&t.bodies) {
                assert!(near(x.position, y.position, 1.0), "{x:?} | {y:?}");
            }
        } else {
            eprintln!("no ragdoll for {d:?}: {} | {}", s.is_some(), t.is_some());
        }
    }
}
