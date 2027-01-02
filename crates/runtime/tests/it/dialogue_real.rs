//! Dialogue over the vanilla masters: Hulda in the Bannered Mare on a new
//! game. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it dialogue_real:: -- --ignored --nocapture`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, ScriptSource, Value};
use sky_records::{RecordView, StringTables};
use sky_runtime::actor_values::Hit;
use sky_runtime::{DialogueLine, DialogueText, Runtime, form_handle};
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

struct VfsScripts(Arc<Vfs>);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

struct Game {
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    rt: Runtime,
    tables: HashMap<usize, StringTables>,
}

fn vfs(dir: &Path) -> Vfs {
    Vfs::builder()
        .archives(
            [
                "Skyrim - Misc.bsa",
                "Skyrim - Interface.bsa",
                "Skyrim - Voices_en0.bsa",
                "Update.bsa",
                "Dawnguard.bsa",
                "HearthFires.bsa",
                "Dragonborn.bsa",
            ]
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs")
}

fn new_game() -> Option<Game> {
    new_game_with(|_| MASTERS.iter().map(|m| (*m).to_owned()).collect())
}

/// A new game over the plugins `plugins` names (given the data folder).
fn new_game_with(plugins: impl Fn(&Path) -> Vec<String>) -> Option<Game> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let names = plugins(&dir);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let world = Arc::new(World::open(&dir, &refs).expect("world"));
    let vfs = Arc::new(vfs(&dir));
    let mut tables = HashMap::new();
    for (i, name) in MASTERS.iter().enumerate() {
        let stem = name.trim_end_matches(".esm").to_ascii_lowercase();
        let read = |ext: &str| {
            vfs.read(&format!("strings/{stem}_english.{ext}"))
                .ok()
                .map(|b| b.into_owned())
        };
        let (s, dl, il) = (read("strings"), read("dlstrings"), read("ilstrings"));
        tables.insert(
            i,
            StringTables::from_bytes(s.as_deref(), dl.as_deref(), il.as_deref()).expect("strings"),
        );
    }
    let mut rt = Runtime::new(world.clone(), VfsScripts(vfs.clone()), MemoryLog::default());
    rt.start_new_game().expect("startup");
    for _ in 0..120 {
        rt.advance_time(
            Duration::from_secs_f64(1.0 / 60.0),
            false,
            1.0 / 60.0 / 3600.0 * 20.0,
        );
        rt.run_ops(200_000);
    }
    Some(Game {
        world,
        vfs,
        rt,
        tables,
    })
}

impl Game {
    fn text(&self, t: &Option<DialogueText>) -> String {
        match t {
            None => String::new(),
            Some(DialogueText::Inline(s)) => s.clone(),
            Some(DialogueText::Table { plugin, id, table }) => self
                .tables
                .get(plugin)
                .and_then(|t| t.get(*table, *id))
                .unwrap_or("<missing>")
                .to_string(),
        }
    }

    fn edid(&self, id: GlobalFormId) -> String {
        self.world
            .with_record(id, |_, body| {
                Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find(|s| s.signature.0 == *b"EDID")
                    .map(|s| sky_records::field::text(s.data).into_owned())
            })
            .and_then(Result::ok)
            .flatten()
            .unwrap_or_default()
    }

    /// The first placed reference of the NPC `edid`.
    fn actor(&self, edid: &str) -> GlobalFormId {
        self.placed(edid).next().expect("reference")
    }

    /// The placed references, alive and enabled, of the NPCs whose
    /// EditorID starts with `prefix` (many are placed as corpses).
    fn living(&self, prefix: &str) -> Vec<GlobalFormId> {
        self.world
            .ids_with_signature(*b"NPC_")
            .into_iter()
            .map(|id| self.edid(id))
            .filter(|e| e.starts_with(prefix))
            .flat_map(|e| self.placed(&e).collect::<Vec<_>>())
            .filter(|id| !self.rt.is_dead(*id) && !self.rt.is_disabled(*id))
            .collect()
    }

    fn placed(&self, edid: &str) -> impl Iterator<Item = GlobalFormId> {
        let base = self
            .world
            .ids_with_signature(*b"NPC_")
            .into_iter()
            .find(|id| self.edid(*id) == edid)
            .expect("npc");
        self.world
            .ids_with_signature(*b"ACHR")
            .into_iter()
            .filter(move |id| {
                self.world
                    .with_record(*id, |info, body| {
                        Subrecords::new(body.data())
                            .filter_map(Result::ok)
                            .find(|s| s.signature.0 == *b"NAME")
                            .and_then(|s| <[u8; 4]>::try_from(s.data).ok())
                            .and_then(|b| {
                                sky_records::FormRef(u32::from_le_bytes(b))
                                    .resolve(self.world.load_order(), info.plugin)
                                    .ok()
                            })
                    })
                    .and_then(Result::ok)
                    .flatten()
                    == Some(base)
            })
    }

    fn quest_of(&mut self, topic: GlobalFormId) -> String {
        let q = self.rt.dialogue_topic_quest(topic).expect("quest");
        self.edid(q)
    }

    /// Every line has a voice file, and the archive has it.
    fn assert_voiced(&self, lines: &[DialogueLine]) {
        assert!(!lines.is_empty());
        for r in lines.iter().flat_map(|l| &l.responses) {
            let v = r.voice.as_deref().expect("voice file");
            assert!(self.vfs.exists(v), "{v} is not in the archive");
        }
    }

    fn lines(&self, lines: &[DialogueLine]) -> Vec<String> {
        lines
            .iter()
            .flat_map(|l| l.responses.iter().map(|r| self.text(&r.text)))
            .collect()
    }
}

#[test]
#[ignore]
fn hulda_greets_and_offers_her_topics_on_a_new_game() {
    let Some(mut g) = new_game() else { return };
    let hulda = g.actor("Hulda");
    eprintln!("Hulda is reference {:08x}", hulda.local_id());
    let t = Instant::now();
    let greeting = g.rt.dialogue_start(hulda);
    eprintln!("greeting in {:?}: {:?}", t.elapsed(), g.lines(&greeting));
    assert_eq!(g.rt.dialogue_with(), Some(hulda));
    // The wood-chopping job's hello (quest priority 45) comes before
    // Whiterun's (30) and the generic ones (0).
    assert_eq!(
        g.lines(&greeting),
        ["If it's work you need, how about chopping up some wood for the fires?"]
    );
    assert_eq!(g.quest_of(greeting[0].topic), "FavorJobsChopWood");
    g.assert_voiced(&greeting);

    let t = Instant::now();
    let topics = g.rt.dialogue_topics(hulda);
    let texts: Vec<String> = topics
        .iter()
        .map(|c| g.rt.expand_text(&g.text(&c.text)))
        .collect();
    eprintln!("topics in {:?}: {texts:?}", t.elapsed());
    assert_eq!(
        texts,
        [
            "Where can I learn more about magic?",
            "Give me the latest gossip.",
            // Her faction serves all day: the barter topic is in the list.
            "What have you got for sale?",
            "I'd like to rent a room. (10 gold)",
        ]
    );
    assert!(topics.iter().all(|c| !c.said));
    // The rumours line is answered by the quest rumour of highest
    // priority, not by the innkeeper's own.
    assert_eq!(g.edid(topics[1].topic), "DA01IntroRumorsTopic");

    let room = g.rt.dialogue_choose(hulda, topics[3].topic);
    eprintln!("room: {:?}", g.lines(&room));
    assert_eq!(g.edid(room[0].topic), "RentRoomTopic");
    assert!(!room[0].goodbye && !g.lines(&room)[0].is_empty());
    g.assert_voiced(&room);
    assert!(g.rt.dialogue_said(room[0].info));
    g.rt.dialogue_line_ended(&room[0]);
    let again = g.rt.dialogue_topics(hulda);
    eprintln!(
        "after: {:?}",
        again.iter().map(|c| g.text(&c.text)).collect::<Vec<_>>()
    );

    let rumour = g.rt.dialogue_choose(hulda, topics[1].topic);
    eprintln!("rumour: {:?}", g.lines(&rumour));
    g.assert_voiced(&rumour);

    let bye = g.rt.dialogue_end(hulda);
    eprintln!("goodbye: {:?}", g.lines(&bye));
    assert_eq!(bye.len(), 1);
    assert_eq!(g.quest_of(bye[0].topic), "DialogueWhiterun");
    g.assert_voiced(&bye);
    assert_eq!(g.rt.dialogue_with(), None);
    g.rt.run_ops(1_000_000);

    let unknown = g.rt.unknown_condition_functions();
    let mut v: Vec<_> = unknown.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1));
    eprintln!("unknown condition functions: {v:?}");
    if let Ok(needle) = std::env::var("SKY_DIALOGUE_EXPLAIN") {
        for (t, name) in g.rt.dialogue_find_topics(&needle) {
            let text = g.rt.dialogue_topic_text(t);
            eprintln!(
                "{name} {:?} ({:08X}): {}",
                g.text(&text),
                t.local_id(),
                g.rt.dialogue_explain(hulda, t)
            );
        }
    }
}

/// Who has something to discuss opens the menu; Sigrid's hello and Vex's
/// goodbye one do not (UESP "Skyrim_talk:Trainers" reports Vex's).
#[test]
#[ignore]
fn a_hello_with_nothing_to_discuss_opens_no_menu() {
    let Some(mut g) = new_game() else { return };
    let actors = [
        (g.actor("Hulda"), true, false),
        (g.actor("Sigrid"), false, false),
        (g.actor("Vex"), false, true),
    ];
    for (who, menu, goodbye) in actors {
        let lines = g.rt.dialogue_start(who);
        let said = g.lines(&lines);
        let opens = g.rt.dialogue_opens_menu(who, &lines);
        eprintln!("{:08x}: menu {opens}, {said:?}", who.local_id());
        assert_eq!(lines[0].goodbye, goodbye, "{said:?}");
        assert_eq!(opens, menu, "{said:?}");
        g.rt.dialogue_close(who);
    }
}

/// Every voice file of a voice type in the archive is the name this
/// crate builds for its response.
#[test]
#[ignore]
fn voice_file_names_match_the_archive() {
    let Some(mut g) = new_game() else { return };
    let hulda = g.actor("Hulda");
    let files: Vec<String> = g
        .vfs
        .list("sound/voice/skyrim.esm/femalenord/")
        .filter(|f| f.ends_with(".fuz"))
        .map(str::to_owned)
        .collect();
    let (mut hits, mut misses) = (0, Vec::new());
    for f in &files {
        let stem = f.trim_end_matches(".fuz");
        let mut parts = stem.rsplitn(3, '_');
        let (Some(n), Some(id)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(n), Ok(id)) = (n.parse::<u8>(), u32::from_str_radix(id, 16)) else {
            continue;
        };
        let info = GlobalFormId::new(0, id);
        match g.rt.dialogue_voice_file(info, n, hulda) {
            Some(name) if name == *f => hits += 1,
            other => misses.push((f.clone(), other)),
        }
    }
    eprintln!(
        "{hits} of {} voice files named, {} not",
        files.len(),
        misses.len()
    );
    for m in misses.iter().take(15) {
        eprintln!("  {m:?}");
    }
    assert!(files.len() > 2000);
    // The rest are files of responses the masters no longer have (no
    // name is built), and a few whose topic was renamed since.
    let wrong = misses.iter().filter(|m| m.1.is_some()).count();
    assert!(wrong <= 10, "{wrong} wrong names");
    assert!(
        misses.len() * 100 < files.len() * 3,
        "{} misses",
        misses.len()
    );
}

/// Most vanilla response fragments are `GetOwningQuest().SetStage(n)`:
/// saying such a response moves its quest.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_vanilla_end_fragment_sets_its_quests_stage() {
    let Some(mut g) = new_game() else { return };
    let info = GlobalFormId::new(0, 0x0001_3629);
    let topic = g
        .world
        .topics_with_infos()
        .into_iter()
        .find(|t| g.world.topic_infos(*t).contains(&info))
        .expect("topic");
    let quest = g.rt.dialogue_topic_quest(topic).expect("quest");
    let stage = |g: &mut Game| {
        let q = ObjRef::new(form_handle(quest), "Quest");
        let id = g.rt.vm_mut().call_method(q, "GetCurrentStageID", vec![]);
        g.rt.run_ops(1_000_000);
        match g.rt.vm_mut().take_result(id) {
            Some(Value::Int(s)) => s,
            _ => -1,
        }
    };
    let before = stage(&mut g);
    let line = DialogueLine {
        to: None,
        info,
        topic,
        speaker: g.actor("Hulda"),
        responses: Vec::new(),
        goodbye: false,
        force_subtitle: false,
        output: None,
    };
    g.rt.dialogue_line_ended(&line);
    g.rt.run_ops(1_000_000);
    let after = stage(&mut g);
    eprintln!(
        "{} ({}): stage {before} -> {after}",
        g.edid(quest),
        g.edid(topic)
    );
    assert!(after > before, "the end fragment set no stage");
}

/// Lucan Valerius runs the Riverwood Trader: his faction serves from 7 to
/// 20 in the shop's cell. In those hours his barter topic is in the list
/// and its fragment opens the barter menu with his merchant chest;
/// outside them it is not offered.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_riverwood_merchant_offers_barter_during_his_hours() {
    let Some(mut g) = new_game() else { return };
    let lucan = g.actor("LucanValerius");
    let hour = |g: &mut Game, h: f32| assert!(g.rt.set_global(GlobalFormId::new(0, 0x38), h));
    let barter = |g: &mut Game| -> Option<GlobalFormId> {
        g.rt.dialogue_topics(lucan)
            .into_iter()
            .map(|c| c.topic)
            .find(|t| g.edid(*t) == "OfferServicesTopic")
    };
    hour(&mut g, 12.0);
    assert_eq!(g.rt.offers_services_now(lucan), Some(true));
    let topic = barter(&mut g).expect("a barter topic during the hours");
    let vendor = g.rt.vendor_of(lucan).expect("a vendor");
    assert!(vendor.chest().is_some(), "his merchant chest");
    // His line ends and its fragment runs `ShowBarterMenu` on him.
    let lines = g.rt.dialogue_choose(lucan, topic);
    assert!(!lines.is_empty());
    for line in &lines {
        g.rt.dialogue_line_ended(line);
    }
    g.rt.run_ops(1_000_000);
    assert_eq!(g.rt.take_barter_requests(), [lucan]);
    // The hours are 7 to 20.
    for (h, open) in [
        (6.5, false),
        (7.0, true),
        (19.5, true),
        (20.0, false),
        (23.0, false),
    ] {
        hour(&mut g, h);
        assert_eq!(g.rt.offers_services_now(lucan), Some(open), "at {h}");
        assert_eq!(barter(&mut g).is_some(), open, "the topic at {h}");
    }
    // A merchant elsewhere serves where and when its faction says too.
    hour(&mut g, 12.0);
    let hulda = g.actor("Hulda");
    assert_eq!(g.rt.offers_services_now(hulda), Some(true));
}

/// Faendal teaches archery in Riverwood: his training topic's fragment
/// runs `Game.ShowTrainingMenu` on him, his class names the skill and the
/// most he teaches, and a training costs what the game settings say.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_riverwood_trainer_teaches_archery_for_gold() {
    let Some(mut g) = new_game() else { return };
    let faendal = g.actor("Faendal");
    let trainer = g.rt.trainer_of(faendal).expect("a trainer");
    eprintln!("Faendal: {trainer:?}");
    assert_eq!(trainer.skill, "marksman");
    assert!(trainer.max_level >= 25 && trainer.max_level <= 100);
    // The vanilla settings: 10 gold a level, three and five times that
    // from the expert and master ranges.
    let s = g.rt.training_settings();
    assert_eq!((s.mult_cost, s.expert_cost, s.master_cost), (10.0, 3, 5));
    let topic =
        g.rt.dialogue_topics(faendal)
            .into_iter()
            .map(|c| c.topic)
            .find(|t| g.edid(*t) == "OffersTrainingTopic")
            .expect("his training topic");
    let lines = g.rt.dialogue_choose(faendal, topic);
    for line in &lines {
        g.rt.dialogue_line_ended(line);
    }
    g.rt.run_ops(1_000_000);
    assert_eq!(g.rt.take_training_requests(), [faendal]);
    let offer = g.rt.training_offer(faendal).expect("an offer");
    eprintln!("offer: {offer:?}");
    assert_eq!(offer.allowed, 5);
    assert_eq!(offer.trained, 0);
    assert_eq!(offer.cost, g.rt.training_settings().cost(offer.level));
    // UESP: 10 gold a level plus 50, so 200 for a skill at 15.
    if offer.level == 15.0 {
        assert_eq!(offer.cost, 200);
    }
}

/// The first greeting of every kind of speaker is cheap: the index and
/// every response a greeting walks were read before the conversation.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn first_greetings_are_fast() {
    // The masters and every Creation Club plugin: what a player's load
    // order is like.
    let Some(mut g) = new_game_with(|dir| {
        let mut all: Vec<String> = MASTERS.iter().map(|m| (*m).to_owned()).collect();
        let mut cc: Vec<String> = std::fs::read_dir(dir)
            .expect("data")
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.to_ascii_lowercase().starts_with("cc"))
            .filter(|n| n.ends_with(".esm") || n.ends_with(".esl"))
            .collect();
        cc.sort_by_key(|n| (n.ends_with(".esl"), n.to_ascii_lowercase()));
        all.extend(cc);
        all
    }) else {
        return;
    };
    let mut seen = std::collections::HashSet::new();
    let mut times = Vec::new();
    let mut cold_times = Vec::new();
    let mut prepare_times = Vec::new();
    for r in g.world.ids_with_signature(*b"ACHR") {
        if times.len() >= 60 {
            break;
        }
        let base = g
            .world
            .with_record(r, |info, body| {
                Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find(|s| s.signature.0 == *b"NAME")
                    .and_then(|s| <[u8; 4]>::try_from(s.data).ok())
                    .and_then(|b| {
                        sky_records::FormRef(u32::from_le_bytes(b))
                            .resolve(g.world.load_order(), info.plugin)
                            .ok()
                    })
            })
            .and_then(Result::ok)
            .flatten();
        let Some(base) = base else { continue };
        if !seen.insert(base) {
            continue;
        }
        // Cold: the speaker was never looked at.
        let t = cpu_time::ThreadTime::now();
        let lines = g.rt.dialogue_start(r);
        let topics = g.rt.dialogue_topics(r);
        let cold = t.elapsed();
        g.rt.dialogue_close(r);
        // Prepared, as when the crosshair rests on the actor.
        let t = cpu_time::ThreadTime::now();
        g.rt.dialogue_prepare(r);
        let prepare = t.elapsed();
        let t = cpu_time::ThreadTime::now();
        let lines_p = g.rt.dialogue_start(r);
        let topics_p = g.rt.dialogue_topics(r);
        let warm = t.elapsed();
        g.rt.dialogue_close(r);
        eprintln!(
            "{:08x}: cold {cold:?}, prepare {prepare:?}, prepared {warm:?} ({} lines, {} topics)",
            r.local_id(),
            lines.len(),
            topics.len()
        );
        // The cache only skips what could not have been said.
        assert_eq!(lines.is_empty(), lines_p.is_empty(), "{r:?} greeting");
        assert_eq!(topics.len(), topics_p.len(), "{r:?} topics");
        cold_times.push(cold);
        prepare_times.push(prepare);
        times.push(warm);
    }
    assert!(times.len() >= 20, "only {} speakers found", times.len());
    cold_times.sort();
    prepare_times.sort();
    times.sort();
    let (cold, warm, prep) = (
        cold_times[cold_times.len() / 2],
        times[times.len() / 2],
        prepare_times[prepare_times.len() / 2],
    );
    eprintln!(
        "median: cold {cold:?}, prepared {warm:?}, prepare {prep:?}; worst: cold {:?}, prepared {:?}, prepare {:?}",
        cold_times.last(),
        times.last(),
        prepare_times.last()
    );
    // CPU times, which a busy machine does not stretch: the first
    // greeting on the frame must stay well under a frame's worth of work,
    // and preparing (off the frame, while the crosshair rests) is bounded.
    assert!(
        warm <= cold,
        "prepared median {warm:?} is not under the cold median {cold:?}"
    );
    assert!(
        *times.last().unwrap() < Duration::from_millis(40),
        "worst prepared greeting {:?}",
        times.last()
    );
    assert!(
        *prepare_times.last().unwrap() < Duration::from_millis(250),
        "worst prepare {:?}",
        prepare_times.last()
    );
}

/// Every tag in the text of a response, a prompt or a topic of the
/// masters, by head (the name before `=`), with how often it occurs.
fn tags_in_vanilla(g: &Game) -> std::collections::BTreeMap<String, usize> {
    use sky_records::{Dial, Info, RecordView};
    let mut found = std::collections::BTreeMap::new();
    let mut scan = |t: &str| {
        let mut rest = t;
        while let Some(at) = rest.find('<') {
            let Some(len) = rest[at..].find('>') else {
                break;
            };
            let tag = &rest[at + 1..at + len];
            let head = tag.split('=').next().unwrap_or(tag);
            *found.entry(head.to_owned()).or_insert(0) += 1;
            rest = &rest[at + len + 1..];
        }
    };
    let text = |plugin: usize, s: &sky_records::LString<'_>| {
        g.tables
            .get(&plugin)
            .and_then(|t| s.resolve(t))
            .map(str::to_owned)
    };
    for id in g.world.ids_with_signature(*b"INFO") {
        g.world.with_record(id, |info, body| {
            let Ok(i) = Info::decode(body, info.localized) else {
                return;
            };
            for t in i.responses.iter().filter_map(|r| r.text.as_ref()) {
                if let Some(t) = text(info.plugin, t) {
                    scan(&t);
                }
            }
            if let Some(t) = i.prompt.as_ref().and_then(|t| text(info.plugin, t)) {
                scan(&t);
            }
        });
    }
    for id in g.world.ids_with_signature(*b"DIAL") {
        g.world.with_record(id, |info, body| {
            if let Ok(d) = Dial::decode(body, info.localized)
                && let Some(t) = d.full.as_ref().and_then(|t| text(info.plugin, t))
            {
                scan(&t);
            }
        });
    }
    found
}

/// The tags of the masters are the ones the runtime replaces, plus a few
/// stage directions that stay in the text.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_text_tag_in_the_masters_is_known() {
    let Some(g) = new_game() else { return };
    let found = tags_in_vanilla(&g);
    eprintln!("tags: {found:?}");
    const REPLACED: [&str; 7] = [
        "alias",
        "alias.shortname",
        "alias.cap",
        "alias.pronounobj",
        "global",
        "bribecost",
        "crimegold",
    ];
    const DIRECTIONS: [&str; 4] = ["giggling", "laughter", "breathing hard", "humming"];
    for tag in found.keys() {
        let t = tag.to_ascii_lowercase();
        assert!(
            REPLACED.contains(&t.as_str()) || DIRECTIONS.contains(&t.as_str()),
            "tag <{tag}> is not known"
        );
    }
    assert!(found.len() >= 10, "the scan found the tags: {found:?}");
}

/// The scene with EditorID `edid`.
fn scene_named(g: &Game, edid: &str) -> GlobalFormId {
    g.world
        .ids_with_signature(*b"SCEN")
        .into_iter()
        .find(|id| g.edid(*id) == edid)
        .unwrap_or_else(|| panic!("no scene {edid}"))
}

/// `FrodnarPlaySceneMarker`: where the children's scene packages send them.
const PLAY_MARKER: GlobalFormId = GlobalFormId(0x0003_40A7);
/// `DortheREF` and `FrodnarREF`, each placed in their family's house.
const CHILDREN: [GlobalFormId; 2] = [GlobalFormId(0x0001_3484), GlobalFormId(0x0001_348B)];

/// A Riverwood scene runs its phases: it waits for the two children to be
/// near each other, then they say their lines one after the other, each
/// phase waits for its lines, and the scene ends after the last. Run with
/// `--ignored`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_riverwood_scene_runs_its_phases() {
    let Some(mut g) = new_game() else { return };
    let scene = scene_named(&g, "RiverwoodDortheFrodnarPlayScene");
    // Its quest (the scene's `PNAM`) runs for it to play.
    let quest = g
        .world
        .with_record(scene, |info, body| {
            sky_records::Scen::decode(body, info.localized)
                .ok()
                .and_then(|s| s.quest)
                .and_then(|q| q.resolve(g.world.load_order(), info.plugin).ok())
        })
        .and_then(Result::ok)
        .flatten()
        .expect("its quest");
    // The scene begins with its quest.
    assert!(g.rt.start_quest(quest), "{} starts", g.edid(quest));
    assert!(g.rt.scene_playing(scene), "it begins with its quest");
    assert_eq!(g.rt.scene_phase(scene), Some(0));
    // In their houses, two interiors, they are not near, whatever the
    // coordinates say.
    for _ in 0..8 {
        g.rt.advance_time(Duration::from_millis(250), false, 0.0);
        g.rt.run_ops(200_000);
    }
    assert_eq!(g.rt.scene_phase(scene), Some(0), "it waits");
    assert!(g.rt.take_say_requests().is_empty());
    // Nothing walks them here: take both out to play.
    let at = g.rt.position(PLAY_MARKER).expect("the marker");
    let cell = g.rt.parent_cell(PLAY_MARKER).expect("its cell");
    for child in CHILDREN {
        assert!(g.rt.set_reference_location(child, at, [0.0; 3], cell));
    }
    let mut said: Vec<(GlobalFormId, String)> = Vec::new();
    let mut phases = vec![0u32];
    // Plays at a pace: each line takes two seconds.
    for _ in 0..600 {
        g.rt.advance_time(Duration::from_millis(250), false, 0.0);
        g.rt.run_ops(200_000);
        for s in g.rt.take_say_requests() {
            for l in &s.lines {
                for r in &l.responses {
                    said.push((l.speaker, g.text(&r.text)));
                }
            }
            g.rt.say_finished(s.id);
        }
        if let Some(p) = g.rt.scene_phase(scene)
            && phases.last() != Some(&p)
        {
            phases.push(p);
        }
        if !g.rt.scene_playing(scene) {
            break;
        }
    }
    assert!(!g.rt.scene_playing(scene), "the scene ended: {phases:?}");
    assert!(said.len() >= 2, "lines were said: {said:?}");
    let speakers: std::collections::BTreeSet<_> = said.iter().map(|(a, _)| *a).collect();
    assert!(speakers.len() >= 2, "two actors talked: {said:?}");
    assert!(
        said.iter().all(|(_, t)| !t.is_empty() && t != "<missing>"),
        "{said:?}"
    );
    assert!(phases.windows(2).all(|w| w[0] < w[1]), "{phases:?}");
    eprintln!("{phases:?}: {said:?}");
}

/// The masters' timers are the ones the code reads.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_ambient_timers_are_the_masters() {
    let Some(g) = new_game() else { return };
    let t = g.rt.ambient_timers();
    assert_eq!(t.greeting, 5.0);
    assert_eq!(t.idle, (10.0, 20.0));
    assert_eq!(t.attack, (5.0, 10.0));
    assert_eq!(t.taunt, (10.0, 30.0));
    assert_eq!(t.detection, (10.0, 25.0));
}

// ---------------------------------------------- detection, bash, flee, NC

/// The subtype of a topic.
fn subtype_of(g: &Game, topic: GlobalFormId) -> String {
    g.world
        .with_record(topic, |_, body| {
            sky_records::Dial::decode(body, false)
                .map(|d| String::from_utf8_lossy(&d.subtype()).into_owned())
                .unwrap_or_default()
        })
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// The lines asked for since the last call, as (speaker, subtype, text),
/// said to the end.
fn said_lines(g: &mut Game) -> Vec<(GlobalFormId, String, String)> {
    let said = g.rt.take_say_requests();
    let mut out = Vec::new();
    for s in said {
        for l in &s.lines {
            let text = l
                .responses
                .iter()
                .map(|r| g.text(&r.text))
                .collect::<Vec<_>>()
                .join(" ");
            out.push((l.speaker, subtype_of(g, l.topic), text));
        }
        g.rt.say_finished(s.id);
    }
    out
}

fn nearby(actor: GlobalFormId, mood: sky_runtime::ambient::Mood) -> sky_runtime::ambient::Nearby {
    sky_runtime::ambient::Nearby {
        actor,
        distance: 400.0,
        sees_player: false,
        mood,
        at: [400.0, 0.0, 0.0],
        overrides: Default::default(),
    }
}

/// What `who` says as it goes through noticing the player, fighting it,
/// losing it, finding it and giving up, over `rounds` rounds (a line
/// may be left to a random percent, so one round may say nothing):
/// the subtypes said, with an example text of each.
fn detection_round_trip(
    g: &mut Game,
    who: GlobalFormId,
    rounds: usize,
) -> std::collections::BTreeMap<String, String> {
    use sky_runtime::ambient::Mood::{Alert, Calm, Combat, Lost};
    let mut said = std::collections::BTreeMap::new();
    for _ in 0..rounds {
        for mood in [Calm, Alert, Combat, Lost, Combat, Lost, Calm] {
            g.rt.ambient_update(0.25, &[nearby(who, mood)]);
            for (speaker, subtype, text) in said_lines(g) {
                assert_eq!(speaker, who);
                said.entry(subtype).or_insert(text);
            }
            // Out of the line's way (it speaks one at a time).
            g.rt.ambient_update(0.25, &[nearby(who, mood)]);
            said_lines(g);
        }
        // Not listed for a while: the next round starts over.
        g.rt.ambient_update(30.0, &[]);
        said_lines(g);
    }
    said
}

/// A placed, living bandit whose voice has detection lines (some voices,
/// and some bandits' races, have none).
fn talking_bandit(g: &mut Game) -> GlobalFormId {
    let topics: Vec<_> = g
        .world
        .ids_with_signature(*b"DIAL")
        .into_iter()
        .filter(|t| subtype_of(g, *t) == "NOTA")
        .collect();
    g.living("LvlBandit")
        .into_iter()
        .find(|id| {
            topics
                .iter()
                .any(|t| g.rt.dialogue_response(*id, *t).is_some())
        })
        .expect("a bandit with lines")
}

/// A bandit and a Whiterun guard notice, lose and find the player with
/// the lines of the masters' detection subtypes. The guard's voice has
/// only blank responses for them (it keeps silent); the bandit's speak.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_say_the_detection_lines_of_the_masters() {
    let Some(mut g) = new_game() else { return };
    let bandit = talking_bandit(&mut g);
    let guard = g.actor("GuardWhiterunImperialGate");
    for (edid, who) in [("a bandit", bandit), ("a Whiterun guard", guard)] {
        let said = detection_round_trip(&mut g, who, 80);
        eprintln!("{edid}: {said:#?}");
        if edid == "a bandit" {
            assert!(said.values().all(|t| !t.trim().is_empty()), "{said:?}");
        }
        // The kinds a round goes through: noticing, the fight starting
        // from it, losing the player, finding it, giving up.
        let kinds = ["NOTA", "ALTC", "COLO", "LOTC", "LOTN"];
        let found: Vec<_> = kinds.iter().filter(|k| said.contains_key(**k)).collect();
        assert!(
            found.len() >= 3,
            "{edid} said only {found:?} of {kinds:?}: {said:?}"
        );
        assert!(
            said.keys().all(|k| [
                "NOTA", "ALTC", "ALTN", "COLO", "LOTC", "LOTN", "NOTC", "COTN"
            ]
            .contains(&k.as_str())),
            "{said:?}"
        );
    }
}

/// An actor that is alert, or lost the player, calls out now and then.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_alert_or_lost_actor_calls_out_on_the_masters_timers() {
    use sky_runtime::ambient::Mood::{Alert, Calm, Combat, Lost};
    let Some(mut g) = new_game() else { return };
    let who = talking_bandit(&mut g);
    let mut kinds = std::collections::BTreeSet::new();
    for (path, idle) in [([Calm, Alert], "ALIL"), ([Combat, Lost], "LOIL")] {
        for _ in 0..40 {
            for mood in path {
                g.rt.ambient_update(0.25, &[nearby(who, mood)]);
                said_lines(&mut g);
            }
            // 26 seconds, past the longest wait of the masters.
            for _ in 0..104 {
                g.rt.ambient_update(0.25, &[nearby(who, path[1])]);
                for (_, subtype, _) in said_lines(&mut g) {
                    if subtype == idle {
                        kinds.insert(subtype);
                    }
                }
            }
            g.rt.ambient_update(30.0, &[]);
        }
    }
    assert_eq!(kinds.len(), 2, "{kinds:?}");
}

/// `BASH` and `FLEE` lines of a bandit, one per pause.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bandit_grunts_when_it_bashes_and_cries_out_when_it_flees() {
    let Some(mut g) = new_game() else { return };
    let who = talking_bandit(&mut g);
    let mut said = std::collections::BTreeSet::new();
    for _ in 0..40 {
        for flee in [false, true] {
            if flee {
                g.rt.flee_bark(who);
            } else {
                g.rt.bash_bark(who);
            }
            for (speaker, subtype, _) in said_lines(&mut g) {
                assert_eq!(speaker, who);
                said.insert(subtype);
            }
            // A bark per pause (five seconds).
            g.rt.ambient_update(5.0, &[]);
            g.rt.ambient_update(1.0, &[]);
        }
    }
    assert!(said.contains("BASH") && said.contains("FLEE"), "{said:?}");
    assert!(said.iter().all(|s| s == "BASH" || s == "FLEE"), "{said:?}");
    eprintln!("{said:?}");
}

/// Assaulting Astrid, whose crime faction keeps no bounty for it, makes
/// her say an `ASNC` line; assaulting a Whiterun guard, a crime, makes
/// the witness (Hulda) say `ASSA`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_crime_without_a_bounty_says_the_no_crime_line_and_one_with_a_bounty_the_plain() {
    use sky_runtime::crime::CrimeKind;
    let Some(mut g) = new_game() else { return };
    let guard = g.actor("GuardWhiterunImperialGate");
    let hulda = g.actor("Hulda");
    let astrid = g.actor("Astrid");
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..30 {
        assert!(
            g.rt.commit_crime(CrimeKind::Assault, guard, &[hulda])
                .is_some()
        );
        for (speaker, subtype, text) in said_lines(&mut g) {
            assert_eq!(speaker, hulda, "the victim of a crime is not heard");
            seen.entry((false, subtype)).or_insert(text);
        }
        g.rt.ambient_update(6.0, &[]);
        // As the game reports it: the blow, then the assault, the victim
        // among the witnesses.
        let player = g.rt.player();
        g.rt.hit(Hit {
            attacker: Some(player),
            target: astrid,
            source: None,
            power: false,
            blocked: false,
            damage: 0.1,
        });
        g.rt.note_assaulted(astrid);
        assert_eq!(
            g.rt.commit_crime(CrimeKind::Assault, astrid, &[astrid]),
            None
        );
        for (speaker, subtype, text) in said_lines(&mut g) {
            assert_eq!(speaker, astrid);
            seen.entry((true, subtype)).or_insert(text);
        }
        g.rt.ambient_update(6.0, &[]);
    }
    eprintln!("{seen:#?}");
    // The crime with a bounty (the guard has a crime faction) is the
    // plain line; Astrid, whose faction keeps none, says the NC one.
    assert!(seen.contains_key(&(false, "ASSA".to_owned())), "{seen:?}");
    assert!(seen.contains_key(&(true, "ASNC".to_owned())), "{seen:?}");
}

/// A pickpocketed actor on no hostile terms says its own `PICN` line.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_pickpocketed_victim_without_a_crime_faction_says_the_victims_line() {
    use sky_runtime::crime::CrimeKind;
    let Some(mut g) = new_game() else { return };
    for edid in ["Cicero", "Astrid", "Nazir"] {
        let who = g.actor(edid);
        let mut said = std::collections::BTreeMap::new();
        for _ in 0..30 {
            g.rt.commit_crime(CrimeKind::Pickpocket, who, &[who]);
            for (speaker, subtype, text) in said_lines(&mut g) {
                assert_eq!(speaker, who);
                said.entry(subtype).or_insert(text);
            }
            g.rt.ambient_update(5.0, &[]);
            g.rt.ambient_update(1.0, &[]);
        }
        eprintln!("{edid}: {said:?}");
        assert!(said.contains_key("PICN"), "{edid}: {said:?}");
    }
}

// ------------------------------------------------------------ story manager

/// The placed actors by base NPC (a few of each at most).
fn placed_actors(g: &Game) -> HashMap<GlobalFormId, Vec<GlobalFormId>> {
    let mut map: HashMap<GlobalFormId, Vec<GlobalFormId>> = HashMap::new();
    for id in g.world.ids_with_signature(*b"ACHR") {
        let base = g
            .world
            .with_record(id, |info, body| {
                Subrecords::new(body.data())
                    .filter_map(Result::ok)
                    .find(|s| s.signature.0 == *b"NAME")
                    .and_then(|s| <[u8; 4]>::try_from(s.data).ok())
                    .and_then(|b| {
                        sky_records::FormRef(u32::from_le_bytes(b))
                            .resolve(g.world.load_order(), info.plugin)
                            .ok()
                    })
            })
            .and_then(Result::ok)
            .flatten();
        if let Some(b) = base {
            let v = map.entry(b).or_default();
            if v.len() < 4 {
                v.push(id);
            }
        }
    }
    map
}

/// The scene quests of Whiterun and Riverwood (`Dialogue...` quests with a
/// scene) and their scenes.
fn town_scene_quests(g: &Game) -> Vec<(GlobalFormId, String, Vec<GlobalFormId>)> {
    let mut by_quest: std::collections::BTreeMap<GlobalFormId, Vec<GlobalFormId>> =
        Default::default();
    for id in g.world.ids_with_signature(*b"SCEN") {
        let q = g
            .world
            .with_record(id, |info, body| {
                sky_records::Scen::decode(body, info.localized)
                    .ok()
                    .and_then(|s| s.quest)
                    .and_then(|q| q.resolve(g.world.load_order(), info.plugin).ok())
            })
            .and_then(Result::ok)
            .flatten();
        if let Some(q) = q {
            by_quest.entry(q).or_default().push(id);
        }
    }
    by_quest
        .into_iter()
        .filter_map(|(q, scenes)| {
            let e = g.edid(q);
            (e.starts_with("DialogueWhiterun") || e.starts_with("DialogueRiverwood"))
                .then_some((q, e, scenes))
        })
        .collect()
}

/// The event a quest's story aliases ask for and the actors that could
/// fill `R1` and `R2` (the NPCs its `GetIsID` conditions name).
fn event_actors(
    g: &Game,
    quest: GlobalFormId,
    actors: &HashMap<GlobalFormId, Vec<GlobalFormId>>,
) -> Option<([u8; 4], Vec<GlobalFormId>, Vec<GlobalFormId>)> {
    use sky_runtime::quest::{AliasFill, QuestDef};
    let def = QuestDef::load(&g.world, quest).ok().flatten()?;
    let mut kind = None;
    let mut sides: [Vec<GlobalFormId>; 2] = Default::default();
    for a in &def.aliases {
        let AliasFill::FromEvent { event, member } = a.fill else {
            continue;
        };
        kind = Some(event);
        let side = match member {
            Some([b'R', b'1']) => 0,
            Some([b'R', b'2']) => 1,
            _ => continue,
        };
        for c in &a.conditions {
            if c.function == 72
                && let Some(sky_conditions::Param::Form(Some(npc))) = c.params.first()
            {
                sides[side].extend(actors.get(npc).into_iter().flatten().copied());
            }
        }
    }
    let [r1, r2] = sides;
    kind.map(|k| (k, r1, r2))
}

/// Starts the scene quest `quest` the way the game would with its actors
/// in place: with the story manager event its aliases ask for, the first
/// pair of the actors its conditions name that works. False when none
/// does.
fn start_scene_quest(
    g: &mut Game,
    quest: GlobalFormId,
    actors: &HashMap<GlobalFormId, Vec<GlobalFormId>>,
) -> bool {
    match event_actors(g, quest, actors) {
        None => g.rt.start_quest(quest),
        Some((kind, r1, r2)) => {
            for &a in &r1 {
                for &b in &r2 {
                    let mut e = sky_runtime::story::StoryEvent::new(kind);
                    e.refs = [Some(a), Some(b)];
                    e.locations[0] = g.rt.reference_info(a).and_then(|i| i.editor_location);
                    if g.rt.start_quest_with_event(quest, &e) {
                        return true;
                    }
                }
            }
            false
        }
    }
}

/// Plays the scenes of a started quest: lines take no time, packages
/// arrive at once. Whether a scene began, and whether every one that
/// began ended.
fn play_scenes(g: &mut Game, scenes: &[GlobalFormId]) -> (bool, bool) {
    let mut began = false;
    g.rt.run_ops(200_000);
    for _ in 0..400 {
        let playing = scenes.iter().any(|s| g.rt.scene_playing(*s));
        began |= playing;
        if !playing {
            break;
        }
        g.rt.advance_time(Duration::from_millis(500), false, 0.0);
        g.rt.run_ops(200_000);
        for s in g.rt.take_say_requests() {
            g.rt.say_finished(s.id);
        }
        for (actor, _) in g.rt.scene_packages() {
            g.rt.scene_package_arrived(actor);
        }
    }
    let ended = began && !scenes.iter().any(|s| g.rt.scene_playing(*s));
    (began, ended)
}

/// Whiterun and Riverwood scene quests, before and after the story
/// manager: how many start on a new game and how many of their scenes
/// play out. Run with `--ignored --nocapture`.
///
/// Before: without an event the aliases "from an event" never filled, so
/// only the quests without one started. After: a quest starts with the
/// actors its conditions name, unless another running quest has them
/// reserved (the early main quest reserves the people of Riverwood, as
/// the original does); with those reservations lifted nearly all start.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_and_riverwood_scene_quests_start_and_their_scenes_play() {
    let Some(mut g) = new_game() else { return };
    let quests = town_scene_quests(&g);
    let actors = placed_actors(&g);
    assert!(quests.len() >= 80, "{} quests", quests.len());

    // Before: started on their own, with no event.
    let mut before = 0;
    for (quest, _, _) in &quests {
        if g.rt.start_quest(*quest) {
            before += 1;
            g.rt.stop_quest(*quest);
        }
    }

    let run = |g: &mut Game, which: &[&(GlobalFormId, String, Vec<GlobalFormId>)]| {
        let (mut started, mut began, mut ended) = (0, 0, 0);
        let mut failed = Vec::new();
        for (quest, edid, scenes) in which {
            if !start_scene_quest(g, *quest, &actors) {
                failed.push((*quest, edid.clone(), scenes.clone()));
                continue;
            }
            started += 1;
            let (b, e) = play_scenes(g, scenes);
            began += usize::from(b);
            ended += usize::from(e);
            g.rt.stop_quest(*quest);
        }
        (started, began, ended, failed)
    };
    let all: Vec<_> = quests.iter().collect();
    let (started, began, ended, failed) = run(&mut g, &all);
    eprintln!(
        "scene quests of Whiterun and Riverwood: {}\n  before: {before} start\n  after: {started} start, {began} of those begin a scene, {ended} of the scenes play to their end\n  blocked: {:?}",
        quests.len(),
        failed.iter().map(|f| f.1.as_str()).collect::<Vec<_>>()
    );

    // The reservations of the early main quest and the others that hold
    // the actors lifted: the rest start.
    for q in [
        "MQReserved",
        "CWReservations",
        "MS13",
        "MQ103",
        "DA08",
        "MQ00",
    ] {
        if let Some(id) = g
            .world
            .ids_with_signature(*b"QUST")
            .into_iter()
            .find(|id| g.edid(*id) == q)
        {
            g.rt.stop_quest(id);
        }
    }
    let again: Vec<_> = failed.iter().collect();
    let (more, more_began, more_ended, still) =
        run(&mut g, &again.iter().map(|f| &**f).collect::<Vec<_>>());
    eprintln!(
        "  with the reservations lifted: {more} more start, {more_began} begin a scene, {more_ended} play to their end; still blocked: {:?}",
        still.iter().map(|f| f.1.as_str()).collect::<Vec<_>>()
    );
    let (total, total_began, total_ended) =
        (started + more, began + more_began, ended + more_ended);
    eprintln!(
        "  in all: {total} of {} start, {total_began} begin a scene, {total_ended} play to the end",
        quests.len()
    );

    assert!(before <= 12, "{before} started without an event");
    assert!(started >= 55, "{started} of {} started", quests.len());
    assert!(
        total >= quests.len() - 10,
        "{total} of {}: {still:?}",
        quests.len()
    );
    // Scenes without the begin flag wait for a script (flag 0x4 is "Show
    // All Text", not a start flag; see
    // `town_scenes_without_the_begin_flag_wait_for_a_script`); the rest
    // play.
    assert!(
        total_began * 10 >= total * 5,
        "{total_began} of {total} began a scene"
    );
    assert!(
        total_ended * 10 >= total_began * 9,
        "{total_ended} of {total_began} scenes ended"
    );
}

/// The scenes some record's script names (a script property of the type
/// `Scene` filled with it): the scenes a script can start. An upper bound:
/// a script may only ask whether it plays.
fn scenes_named_by_scripts(g: &Game) -> std::collections::HashSet<GlobalFormId> {
    let scenes: std::collections::HashSet<GlobalFormId> =
        g.world.ids_with_signature(*b"SCEN").into_iter().collect();
    let mut named = std::collections::HashSet::new();
    for sig in [
        *b"QUST", *b"INFO", *b"PACK", *b"SCEN", *b"REFR", *b"ACHR", *b"ACTI", *b"TERM", *b"DOOR",
        *b"CONT", *b"NPC_", *b"FLOR", *b"TACT",
    ] {
        for id in g.world.ids_with_signature(sig) {
            let _ = g.world.with_record(id, |info, body| {
                for sub in Subrecords::new(body.data()).filter_map(Result::ok) {
                    if sub.signature.0 != *b"VMAD" {
                        continue;
                    }
                    for w in sub.data.windows(4) {
                        let raw = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
                        if let Ok(f) =
                            sky_records::FormRef(raw).resolve(g.world.load_order(), info.plugin)
                            && f != id
                            && scenes.contains(&f)
                        {
                            named.insert(f);
                        }
                    }
                }
            });
        }
    }
    named
}

/// The flags of a scene.
fn scene_flags(g: &Game, scene: GlobalFormId) -> u32 {
    g.world
        .with_record(scene, |info, body| {
            sky_records::Scen::decode(body, info.localized)
                .map(|s| s.flags)
                .unwrap_or(0)
        })
        .and_then(Result::ok)
        .unwrap_or(0)
}

/// What starts the Whiterun and Riverwood scenes that lack the begin flag
/// (the 0x4 scenes were read as waiting for an unknown starter, #240; 0x4
/// is "Show All Text"): only a script, as the CK wiki's scene pages say.
/// Counts, for the scene quests that start: the scenes the flag begins,
/// the ones no flag begins that a script names (started here the way
/// `Scene.Start` does), and the ones nothing in the data names, with how
/// many of those are the only scene of their quest. It measures what the
/// masters name; what starts the unnamed ones in the original is open
/// (#240, #257). Run with `--ignored --nocapture`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn town_scenes_without_the_begin_flag_wait_for_a_script() {
    let Some(mut g) = new_game() else { return };
    let quests = town_scene_quests(&g);
    let actors = placed_actors(&g);
    let named = scenes_named_by_scripts(&g);
    for q in [
        "MQReserved",
        "CWReservations",
        "MS13",
        "MQ103",
        "DA08",
        "MQ00",
    ] {
        if let Some(id) = g
            .world
            .ids_with_signature(*b"QUST")
            .into_iter()
            .find(|id| g.edid(*id) == q)
        {
            g.rt.stop_quest(id);
        }
    }
    let (
        mut started,
        mut by_flag,
        mut flag_four_only,
        mut scripted,
        mut scripted_play,
        mut unnamed,
        mut unnamed_sole,
    ) = (0, 0, 0, 0, 0, 0, 0);
    let mut waiting = Vec::new();
    for (quest, _, scenes) in &quests {
        if !start_scene_quest(&mut g, *quest, &actors) {
            continue;
        }
        started += 1;
        g.rt.run_ops(200_000);
        for &scene in scenes {
            let flags = scene_flags(&g, scene);
            if flags & 1 != 0 {
                by_flag += usize::from(g.rt.scene_playing(scene));
                continue;
            }
            // Nothing began it with the quest.
            assert!(!g.rt.scene_playing(scene), "{}", g.edid(scene));
            flag_four_only += usize::from(flags & 0x1f == 4);
            if named.contains(&scene) {
                scripted += 1;
                scripted_play += usize::from(g.rt.start_scene(scene, false));
            } else {
                unnamed += 1;
                unnamed_sole += usize::from(scenes.len() == 1);
                waiting.push(g.edid(scene));
            }
        }
        g.rt.stop_quest(*quest);
    }
    eprintln!(
        "{started} of {} scene quests start; their scenes: {by_flag} begin with the quest by flag; \
         without the flag: {scripted} named by a script ({scripted_play} play when it starts them), \
         {unnamed} named by nothing ({unnamed_sole} the only scene of their quest); {flag_four_only} of the flagless carry only 0x4\n  idle: {waiting:?}",
        quests.len()
    );
    // Before (#240): the 0x4 scenes were taken for scenes with an unknown
    // starter, and those no script names never played. After: 0x4 is not
    // a start flag; the ones a script names play when it starts them.
    assert!(started >= 60, "{started}");
    assert!(flag_four_only * 10 >= (scripted + unnamed) * 8);
    assert!(scripted > 0 && scripted_play * 2 >= scripted);
    // What nothing in the data names is measured, not asserted to wait:
    // the scan finds a count, and what starts those scenes is open.
    assert!(unnamed_sole <= unnamed);
}

/// The tree end to end: two actors of the Bannered Mare talking start a
/// scene quest of its node, and a pair that nothing wants starts none.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn two_actors_talking_in_the_bannered_mare_start_a_scene() {
    let Some(mut g) = new_game() else { return };
    let (hulda, mikael) = (g.actor("Hulda"), g.actor("Mikael"));
    let mut e = sky_runtime::story::StoryEvent::new(sky_runtime::story::EVENT_ACTOR_DIALOGUE);
    e.refs = [Some(hulda), Some(mikael)];
    e.locations[0] = g.rt.reference_info(hulda).and_then(|i| i.editor_location);
    assert!(e.locations[0].is_some(), "Hulda has a location");
    let mut ran = Vec::new();
    for _ in 0..40 {
        for q in g.rt.send_story_event(e.clone()) {
            ran.push(g.edid(q));
            g.rt.stop_quest(q);
        }
    }
    eprintln!("quests the pair started in 40 events: {ran:?}");
    assert!(!ran.is_empty(), "the Whiterun node starts a scene quest");
    assert!(
        ran.iter()
            .all(|q| q.starts_with("Dialogue") || q.contains("Scene")),
        "{ran:?}"
    );
    // Alvor and Hulda (Riverwood and Whiterun) do not match any scene quest
    // of Whiterun; nothing of that node starts.
    let alvor = g.actor("Alvor");
    let mut far = e.clone();
    far.refs = [Some(alvor), Some(hulda)];
    far.locations[0] = g.rt.reference_info(alvor).and_then(|i| i.editor_location);
    for q in g.rt.send_story_event(far) {
        let n = g.edid(q);
        assert!(!n.contains("BanneredMare"), "{n}");
        g.rt.stop_quest(q);
    }
}

/// A condition on the function `function` that holds when it is `value`.
fn cond(function: u16, value: f32, p1: GlobalFormId) -> sky_conditions::Cond {
    let mut ctda = [0u8; 32];
    ctda[4..8].copy_from_slice(&value.to_le_bytes());
    ctda[8..10].copy_from_slice(&function.to_le_bytes());
    ctda[12..16].copy_from_slice(&1u32.to_le_bytes());
    let c = sky_records::condition::Condition::decode(&ctda).expect("ctda");
    sky_conditions::Cond::resolve(&c, |f| (f.0 == 1).then_some(p1))
}

/// Whether the strict evaluation passes `conds` on `subject`, and what it
/// did not know.
fn holds(
    g: &Game,
    subject: GlobalFormId,
    conds: &[sky_conditions::Cond],
) -> (bool, std::collections::BTreeMap<String, usize>) {
    let mut e = sky_conditions::Evaluator::new();
    e.set_strict(true);
    let subjects = sky_conditions::Subjects::subject(Some(subject));
    let pass = g.rt.with_queries(|q| e.evaluate(conds, subjects, q));
    (pass, e.unknown_functions().clone())
}

/// `IsRaining`, `IsSnowing`, `IsPleasant`, `GetHealthPercentage` and
/// `GetPCInFaction` on the masters: the dialogue that was hidden by them
/// (weather talk, guards' health remarks) is evaluated.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn weather_health_and_player_faction_conditions_answer_on_the_masters() {
    let Some(mut g) = new_game() else { return };
    let hulda = g.actor("Hulda");
    let null = GlobalFormId::NULL;
    // A vanilla weather of each class.
    let mut by_class: HashMap<u8, (GlobalFormId, String)> = HashMap::new();
    for id in g.world.ids_with_signature(*b"WTHR") {
        if let Some(class) = g.world.weather(id).ok().and_then(|w| w.classification()) {
            by_class.entry(class).or_insert((id, g.edid(id)));
        }
    }
    eprintln!("weathers: {by_class:?}");
    for (class, function) in [(0u8, 266u16), (2, 62), (3, 75)] {
        let (weather, name) = by_class
            .get(&class)
            .cloned()
            .expect("a weather of the class");
        let mut state = g.rt.weather_state();
        state.current = Some(weather);
        g.rt.set_weather_state(state);
        for f in [266u16, 62, 75] {
            let (pass, unknown) = holds(&g, hulda, &[cond(f, 1.0, null)]);
            assert_eq!(pass, f == function, "{name}: function {f}");
            assert!(unknown.is_empty(), "{unknown:?}");
        }
    }
    // Health: a healthy NPC reads 1.
    let (pass, unknown) = holds(&g, hulda, &[cond(430, 1.0, null)]);
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(pass, "Hulda starts with all her health");
    // The player is in PlayerFaction (it is in its base record).
    let faction = g
        .world
        .ids_with_signature(*b"FACT")
        .into_iter()
        .find(|id| g.edid(*id) == "PlayerFaction")
        .expect("PlayerFaction");
    let (pass, unknown) = holds(&g, hulda, &[cond(132, 1.0, faction)]);
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(pass, "the player is in PlayerFaction");
}

/// The talk of Riften about Grelod waits for her death: a line of
/// `DialogueRiften` (`INFO` 00016CA1) asks `GetDeadCount` of her base.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_line_about_grelod_waits_for_her_death() {
    let Some(mut g) = new_game() else { return };
    let (grelod, base) = (GlobalFormId(0x0001_9DE4), GlobalFormId(0x0001_335E));
    let world = g.world.clone();
    let count = world
        .with_record(GlobalFormId(0x0001_6CA1), |info, body| {
            let line = sky_records::Info::decode(body, info.localized).expect("INFO");
            line.conditions
                .iter()
                .map(|c| {
                    sky_conditions::Cond::resolve(c, |r| {
                        r.resolve(world.load_order(), info.plugin).ok()
                    })
                })
                .filter(|c| c.function == 84)
                .collect::<Vec<_>>()
        })
        .expect("record")
        .expect("read");
    assert_eq!(count.len(), 1);
    assert_eq!(count[0].params[0], sky_conditions::Param::Form(Some(base)));
    let (pass, unknown) = holds(&g, grelod, &count);
    assert!(!pass && unknown.is_empty(), "{unknown:?}");
    assert!(g.rt.kill(grelod, None));
    assert!(holds(&g, grelod, &count).0);
}

/// "Hours Until Reset" on the masters' own line: alms given to a beggar
/// (four hours) are not asked of the player by that beggar again, and by
/// another they are.
#[test]
#[ignore]
fn a_beggar_given_alms_is_not_offered_them_again_until_the_reset() {
    let Some(mut g) = new_game() else { return };
    let player = g.rt.player();
    g.rt.add_item(player, GlobalFormId(0xF), 100);
    let beggars = [g.actor("Brenuin"), g.actor("Silda")];
    let alms = GlobalFormId(0x0006_001F);
    let offered = |g: &mut Game, who: GlobalFormId| {
        g.rt.dialogue_start(who);
        let listed = g.rt.dialogue_topics(who).iter().any(|c| c.topic == alms);
        g.rt.dialogue_close(who);
        listed
    };
    assert!(offered(&mut g, beggars[0]) && offered(&mut g, beggars[1]));
    g.rt.dialogue_start(beggars[0]);
    let given = g.rt.dialogue_choose(beggars[0], alms);
    assert!(!given.is_empty());
    g.rt.dialogue_close(beggars[0]);
    assert!(!offered(&mut g, beggars[0]), "within the reset");
    assert!(offered(&mut g, beggars[1]), "another beggar");
    g.rt.advance_time(Duration::from_secs(1), false, 4.5);
    assert!(offered(&mut g, beggars[0]), "reset");
}

/// Farengar asks for his book back in a blocking line with choices, whose
/// script sets the stage that ends the line. Called out as the player
/// walks by, it would close its own choices.
#[test]
#[ignore]
fn a_line_whose_script_closes_its_choices_is_not_called_out_in_passing() {
    let Some(mut g) = new_game() else { return };
    let line = GlobalFormId(0x000E_0EB9);
    assert!(g.rt.set_stage(GlobalFormId(0x000D_0800), 180));
    g.rt.run_ops(1_000_000);
    let farengar = g.actor("FarengarSecretFire");
    let passing = sky_runtime::ambient::Nearby {
        distance: 200.0,
        sees_player: true,
        ..nearby(farengar, sky_runtime::ambient::Mood::Calm)
    };
    g.rt.ambient_update(0.25, &[passing]);
    for s in g.rt.take_say_requests() {
        assert!(s.lines.iter().all(|l| l.info != line));
        g.rt.say_finished(s.id);
    }
    g.rt.run_ops(1_000_000);
    let said = g.rt.dialogue_start(farengar);
    assert_eq!(said.first().map(|l| l.info), Some(line));
    assert!(!g.rt.dialogue_topics(farengar).is_empty());
}

/// Dragonborn deletes a brawl line and puts another in its place: that
/// one is said (#696, entry 14).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_brawl_winner_says_the_line_that_replaced_the_deleted_one() {
    const UTHGERD: GlobalFormId = GlobalFormId(0x0009_1918);
    const TOPIC: GlobalFormId = GlobalFormId(0x000C_EFBA);
    let Some(mut g) = new_game() else { return };
    // The brawl's story event starts `DGIntimidateQuest`.
    let keyword = ObjRef::new(form_handle(GlobalFormId(0x0004_7AE2)), "Keyword");
    let opponent = ObjRef::new(form_handle(UTHGERD), "Actor");
    g.rt.vm_mut().call_method(
        keyword,
        "SendStoryEvent",
        vec![
            Value::None,
            Value::Object(opponent),
            Value::None,
            Value::Int(0),
            Value::Int(0),
        ],
    );
    for _ in 0..120 {
        g.rt.advance_time(Duration::from_millis(16), false, 0.0);
        g.rt.run_ops(200_000);
    }
    g.rt.take_say_requests();
    g.rt.say_by_order(UTHGERD, TOPIC, None).expect("queued");
    let first = (g.rt.take_say_requests().iter())
        .flat_map(|s| s.lines.iter().map(|l| l.info))
        .next();
    assert_eq!(first, Some(GlobalFormId::new(4, 0x02_8EAB)));
}
