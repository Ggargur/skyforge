//! The census of the natives the masters' scripts call: who calls each, how
//! many quests that is, and whether the runtime has it. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it natives_census:: -- --ignored --nocapture`.
//!
//! A call is counted for the script type that declares the native: the type
//! of the variable it is made through (`self` is the script), then up its
//! parents. A quest reaches a call made by a script its own records attach
//! (the quest and its aliases and stage fragments, its scenes, topic infos
//! and packages), or by a script type that one extends. A script on an
//! object or an actor belongs to no quest here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ScriptSource};
use sky_pex::{Function, Opcode, Pex, Value};
use sky_records::RecordView;
use sky_records::vmad::{Fragments, Vmad, vmad_of};
use sky_runtime::Runtime;
use sky_vfs::Vfs;
use sky_world::World;

/// A script type: its parent and what it declares (lower case; true when
/// the function is native).
#[derive(Default)]
struct Class {
    name: String,
    parent: String,
    functions: HashMap<String, (String, bool)>,
}

type Calls = BTreeMap<String, usize>;
/// A function, by its script's name and its own.
type Name = (String, String);

pub const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];
pub const ARCHIVES: [&str; 5] = [
    "Skyrim - Misc.bsa",
    "Update.bsa",
    "Dawnguard.bsa",
    "HearthFires.bsa",
    "Dragonborn.bsa",
];

pub struct Archives(pub Vfs);

impl ScriptSource for Archives {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn text(pex: &Pex, index: u16) -> String {
    pex.name(index).to_ascii_lowercase()
}

/// Where `method` of `class` is declared: the type and whether it is native.
fn declaring<'a>(
    classes: &'a HashMap<String, Class>,
    class: &str,
    method: &str,
) -> Option<(&'a Class, &'a str, bool)> {
    let mut at = classes.get(class)?;
    // No deeper than there are types, should a mod's parents go round.
    for _ in 0..classes.len() {
        if let Some((name, native)) = at.functions.get(method) {
            return Some((at, name, *native));
        }
        at = classes.get(&at.parent)?;
    }
    None
}

/// An engine type declares natives. Its script functions are helpers, which
/// run only where they are called.
fn engine(class: &Class) -> bool {
    class.functions.values().any(|(_, native)| *native)
}

/// Counts the native calls of `f`, a function of the script `me` whose
/// variables are `members`.
fn calls(
    pex: &Pex,
    me: &str,
    members: &HashMap<String, String>,
    f: &Function,
    classes: &HashMap<String, Class>,
    helpers: &mut Vec<(String, String)>,
    out: &mut Calls,
) {
    let locals: HashMap<String, String> = f
        .params
        .iter()
        .chain(&f.locals)
        .map(|v| (text(pex, v.name), text(pex, v.type_name)))
        .collect();
    let word = |v: Option<&Value>| match v {
        Some(Value::Identifier(i) | Value::String(i)) => Some(text(pex, *i)),
        _ => None,
    };
    for i in &f.instructions {
        let found = match i.op {
            Opcode::CallStatic => word(i.args.first())
                .zip(word(i.args.get(1)))
                .and_then(|(class, method)| declaring(classes, &class, &method)),
            Opcode::CallParent => word(i.args.first())
                .zip(classes.get(me))
                .and_then(|(method, c)| declaring(classes, &c.parent, &method)),
            Opcode::CallMethod => {
                word(i.args.first())
                    .zip(word(i.args.get(1)))
                    .and_then(|(method, object)| {
                        let class = match object.as_str() {
                            "self" => me,
                            o => locals.get(o).or_else(|| members.get(o))?,
                        };
                        declaring(classes, class, &method)
                    })
            }
            _ => None,
        };
        match found {
            Some((c, name, true)) => *out.entry(format!("{}.{name}", c.name)).or_default() += 1,
            Some((c, name, false)) if engine(c) => {
                helpers.push((c.name.to_ascii_lowercase(), name.to_ascii_lowercase()));
            }
            _ => {}
        }
    }
}

/// The script types a record's `VMAD` attaches or takes fragments from.
fn attached(vmad: &Vmad<'_>) -> Vec<String> {
    let mut names: Vec<_> = vmad.scripts.iter().map(|s| s.name.as_str()).collect();
    match &vmad.fragments {
        Some(Fragments::Quest(q)) => {
            names.push(q.file_name.as_str());
            let aliases = q.aliases.iter().flat_map(|a| &a.scripts);
            names.extend(aliases.map(|s| s.name.as_str()));
        }
        Some(Fragments::Info(f) | Fragments::Package(f)) => names.push(f.file_name.as_str()),
        Some(Fragments::Scene(s)) => names.push(s.file_name.as_str()),
        _ => {}
    }
    names.iter().map(|n| n.to_ascii_lowercase()).collect()
}

/// Which quests (or perks) attach each script type.
fn owners(world: &World<'_>) -> (HashMap<String, BTreeSet<GlobalFormId>>, BTreeSet<String>) {
    let mut quests: HashMap<String, BTreeSet<GlobalFormId>> = HashMap::new();
    let mut perks = BTreeSet::new();
    let scripts = |id| {
        world
            .with_record(id, |_, body| {
                vmad_of(body).ok().flatten().map(|v| attached(&v))
            })
            .and_then(Result::ok)
            .flatten()
            .unwrap_or_default()
    };
    let mut add = |names: Vec<String>, quest: GlobalFormId| {
        for n in names {
            quests.entry(n).or_default().insert(quest);
        }
    };
    for quest in world.ids_with_signature(*b"QUST") {
        add(scripts(quest), quest);
    }
    // The quest a scene, package or topic names.
    let owner = |id, sig: &[u8; 4]| {
        let found = world.with_record(id, |info, body| {
            let raw = match sig {
                b"SCEN" => sky_records::scene::Scen::decode(body, false).ok()?.quest,
                b"PACK" => sky_records::Pack::decode(body, false).ok()?.owner_quest,
                _ => sky_records::dialogue::Dial::decode(body, false).ok()?.quest,
            }?;
            world.load_order().resolve(info.plugin, raw.raw()).ok()
        });
        found.and_then(Result::ok).flatten()
    };
    for sig in [b"SCEN", b"PACK"] {
        for id in world.ids_with_signature(*sig) {
            if let Some(quest) = owner(id, sig) {
                add(scripts(id), quest);
            }
        }
    }
    for topic in world.ids_with_signature(*b"DIAL") {
        if let Some(quest) = owner(topic, b"DIAL") {
            for &info in world.topic_infos(topic) {
                add(scripts(info), quest);
            }
        }
    }
    for id in world.ids_with_signature(*b"PERK") {
        perks.extend(scripts(id));
    }
    (quests, perks)
}

#[derive(Default)]
struct Row {
    sites: usize,
    scripts: usize,
    quests: BTreeSet<GlobalFormId>,
    perk_scripts: usize,
}

#[test]
#[ignore]
fn natives_the_masters_call() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            ARCHIVES
                .map(|n| dir.join(n))
                .into_iter()
                .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let names: Vec<String> = vfs
        .list("scripts/")
        .filter(|p| p.ends_with(".pex"))
        .map(str::to_owned)
        .collect();
    let mut scripts = Vec::new();
    let mut classes: HashMap<String, Class> = HashMap::new();
    for path in names {
        let Ok(bytes) = vfs.read(&path) else { continue };
        let pex = Pex::parse(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        for o in &pex.objects {
            let functions = o
                .states
                .iter()
                .filter(|s| pex.name(s.name).is_empty())
                .flat_map(|s| &s.functions)
                .map(|f| {
                    let name = pex.name(f.name).into_owned();
                    let native = f.function.is_native();
                    (name.to_ascii_lowercase(), (name, native))
                })
                .collect();
            classes.insert(
                text(&pex, o.name),
                Class {
                    name: pex.name(o.name).into_owned(),
                    parent: text(&pex, o.parent),
                    functions,
                },
            );
        }
        scripts.push(pex);
    }

    // Per function, the natives it calls and the helpers it goes through.
    let mut bodies: HashMap<Name, (Calls, Vec<Name>)> = HashMap::new();
    for pex in &scripts {
        for o in &pex.objects {
            let me = text(pex, o.name);
            let members: HashMap<String, String> = o
                .variables
                .iter()
                .map(|v| (text(pex, v.name), text(pex, v.type_name)))
                .collect();
            let states = o.states.iter().flat_map(|s| &s.functions);
            let mut functions: Vec<(String, &Function)> =
                states.map(|f| (text(pex, f.name), &f.function)).collect();
            for p in &o.properties {
                if let sky_pex::PropertyBody::Functions { getter, setter } = &p.body {
                    let both = getter.iter().chain(setter);
                    functions.extend(both.map(|f| (text(pex, p.name), f)));
                }
            }
            for (name, f) in functions {
                let (out, helpers) = bodies.entry((me.clone(), name)).or_default();
                calls(pex, &me, &members, f, &classes, helpers, out);
            }
        }
    }
    // Per script type, its own calls, with what its helpers go on to call.
    let mut by_script: HashMap<String, Calls> = HashMap::new();
    for ((me, _), (out, helpers)) in &bodies {
        let into = by_script.entry(me.clone()).or_default();
        for (native, n) in out {
            *into.entry(native.clone()).or_default() += n;
        }
        let mut seen = BTreeSet::new();
        let mut next = helpers.clone();
        while let Some(h) = next.pop() {
            if seen.insert(h.clone())
                && let Some((out, more)) = bodies.get(&h)
            {
                next.extend(more.iter().cloned());
                for native in out.keys() {
                    into.entry(native.clone()).or_default();
                }
            }
        }
    }

    let (quests, perks) = owners(&world);
    // What a script type runs: its own calls and its parents'.
    let reached = |name: &str| {
        let mut seen = BTreeSet::new();
        let mut at = name.to_owned();
        while classes.get(&at).is_some_and(|c| at == name || !engine(c)) && seen.insert(at.clone())
        {
            at = classes.get(&at).map_or(String::new(), |c| c.parent.clone());
        }
        seen
    };
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for out in by_script.values() {
        for (native, n) in out {
            let row = rows.entry(native.clone()).or_default();
            row.sites += n;
            row.scripts += usize::from(*n > 0);
        }
    }
    for (script, of) in &quests {
        for class in reached(script) {
            for native in by_script[&class].keys() {
                rows.entry(native.clone()).or_default().quests.extend(of);
            }
        }
    }
    for script in &perks {
        for class in reached(script) {
            for native in by_script[&class].keys() {
                rows.entry(native.clone()).or_default().perk_scripts += 1;
            }
        }
    }

    let rt = Runtime::new(world.clone(), Archives(vfs), MemoryLog::default());
    let bound = |native: &str| {
        let (class, name) = native.split_once('.').unwrap_or_default();
        rt.vm().is_native_bound(class, name)
    };
    let mut table: Vec<_> = rows.iter().collect();
    table.sort_by_key(|(name, r)| {
        let order = (r.quests.len(), r.scripts, r.sites);
        (std::cmp::Reverse(order), (*name).clone())
    });
    let called = table.len();
    let unbound: Vec<_> = table.iter().filter(|(n, _)| !bound(n)).collect();
    println!(
        "{} scripts, {called} natives called, {} of them unbound\n",
        scripts.len(),
        unbound.len()
    );
    println!("| Native | Quests | Perk scripts | Scripts | Call sites |");
    println!("|---|---|---|---|---|");
    for (name, r) in &unbound {
        println!(
            "| `{name}` | {} | {} | {} | {} |",
            r.quests.len(),
            r.perk_scripts,
            r.scripts,
            r.sites
        );
    }
    assert!(called > 100, "the walk found the calls");
    assert!(bound("Quest.SetStage"));
}
