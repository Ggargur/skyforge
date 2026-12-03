//! Real-data checks; run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-papyrus --release -- --ignored --nocapture`.

use sky_bsa::Archive;
use sky_papyrus::{Handle, LinkError, MemoryLog, NativeResult, ObjRef, ScriptSource, Value, Vm};
use sky_pex::{Opcode, Pex};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

struct BsaSource(Archive);

impl ScriptSource for BsaSource {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let entry = self
            .0
            .get(&format!("scripts/{}.pex", name.to_ascii_lowercase()))?;
        self.0.read(entry).ok().map(|d| d.into_owned())
    }
}

fn misc_bsa() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA")?);
    Some(dir.join("Skyrim - Misc.bsa"))
}

fn vm(log: MemoryLog) -> Option<(Vm, Archive)> {
    let path = misc_bsa()?;
    let vm = Vm::new(BsaSource(Archive::open(&path).expect("open")), log);
    Some((vm, Archive::open(&path).expect("open")))
}

fn script_names(archive: &Archive) -> Vec<String> {
    archive
        .files()
        .filter_map(|e| {
            e.path()
                .strip_prefix("scripts/")
                .and_then(|p| p.strip_suffix(".pex"))
                .map(str::to_owned)
        })
        .collect()
}

#[test]
#[ignore]
fn links_every_vanilla_script_and_reports_natives() {
    let Some((mut vm, archive)) = vm(MemoryLog::default()) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let names = script_names(&archive);
    let t = Instant::now();
    let mut failures = Vec::new();
    let mut missing_parents = BTreeSet::new();
    for n in &names {
        match vm.link(n) {
            Ok(()) => {}
            Err(LinkError::MissingParent { parent, .. }) => {
                missing_parents.insert(parent);
                failures.push(n.clone());
            }
            Err(e) => failures.push(format!("{n}: {e}")),
        }
    }
    let link_time = t.elapsed();

    // Natives: declarations and call sites (CallStatic resolved exactly;
    // CallMethod by name, since the receiver type is not in the bytecode).
    let declared = vm.declared_natives();
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in &declared {
        by_name
            .entry(f.name.to_ascii_lowercase())
            .or_default()
            .push(format!("{}.{}", f.class, f.name));
    }
    let mut calls: BTreeMap<String, u64> = BTreeMap::new();
    let mut unresolved_static = BTreeSet::new();
    for n in &names {
        let entry = archive.get(&format!("scripts/{n}.pex")).expect("entry");
        let pex = Pex::parse(&archive.read(entry).expect("read")).expect("parse");
        let id = |v: &sky_pex::Value| match v {
            sky_pex::Value::Identifier(i) | sky_pex::Value::String(i) => pex.name(*i).to_string(),
            _ => String::new(),
        };
        for o in &pex.objects {
            let funcs = o
                .states
                .iter()
                .flat_map(|s| s.functions.iter().map(|f| &f.function))
                .chain(
                    o.properties
                        .iter()
                        .flat_map(|p| p.getter().into_iter().chain(p.setter())),
                );
            for f in funcs {
                for i in &f.instructions {
                    match i.op {
                        Opcode::CallStatic => {
                            let (c, m) = (id(&i.args[0]), id(&i.args[1]));
                            match vm.find_function(&c, &m) {
                                Some(info) if info.native => {
                                    *calls
                                        .entry(format!("{}.{}", info.class, info.name))
                                        .or_default() += 1;
                                }
                                Some(_) => {}
                                None => {
                                    unresolved_static.insert(format!("{c}.{m}"));
                                }
                            }
                        }
                        Opcode::CallMethod => {
                            let m = id(&i.args[0]).to_ascii_lowercase();
                            if let Some(owners) = by_name.get(&m) {
                                let key = if owners.len() == 1 {
                                    owners[0].clone()
                                } else {
                                    format!("*.{m} ({} declarations)", owners.len())
                                };
                                *calls.entry(key).or_default() += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let mut ranked: Vec<_> = calls.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (name, count) in &ranked {
        eprintln!("{count:>7} {name}");
    }
    let unique: BTreeSet<String> = declared
        .iter()
        .map(|f| format!("{}.{}", f.class, f.name).to_ascii_lowercase())
        .collect();
    eprintln!(
        "scripts {} linked {} in {link_time:?}; unresolved parents {:?}",
        names.len(),
        vm.linked_scripts().len(),
        missing_parents
    );
    eprintln!(
        "native functions declared {} (unique Class.Name), referenced by call sites {} keys",
        unique.len(),
        ranked.len()
    );
    eprintln!("unresolved CallStatic targets: {unresolved_static:?}");
    for f in failures.iter().take(20) {
        eprintln!("FAIL {f}");
    }
    assert_eq!(names.len(), 14026);
    assert!(missing_parents.is_empty());
    assert!(
        failures.is_empty(),
        "{} scripts failed to link",
        failures.len()
    );
    assert_eq!(vm.linked_scripts().len(), names.len());
}

fn floats(v: &Value) -> Vec<f32> {
    match v {
        Value::Array(a) => a.elements().iter().map(Value::to_float).collect(),
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
#[ignore]
fn runs_pure_vanilla_math_helpers() {
    let log = MemoryLog::default();
    let Some((mut vm, _)) = vm(log.clone()) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut call = |name: &str, args: Vec<Value>| {
        let id = vm.call_static("RPDefault_Math", name, args).expect("link");
        vm.run_ops(1_000_000);
        vm.take_result(id).expect("finished")
    };
    assert!(matches!(
        call("Log2n", vec![Value::Int(1000)]),
        Value::Int(9)
    ));
    assert!(matches!(call("Log2n", vec![Value::Int(1)]), Value::Int(0)));
    let c = call("Clamp", vec![5.0f32.into(), 0.0f32.into(), 3.0f32.into()]);
    assert_eq!(c.to_float(), 3.0);
    let c = call(
        "Clamp",
        vec![(-1.0f32).into(), 0.0f32.into(), 3.0f32.into()],
    );
    assert_eq!(c.to_float(), 0.0);
    let arr = |v: [f32; 4]| Value::Array(sky_papyrus::ArrayRef::new(v.map(Value::Float).to_vec()));
    let sum = call(
        "AddQuaternions",
        vec![arr([1.0, 2.0, 3.0, 4.0]), arr([10.0, 20.0, 30.0, 40.0])],
    );
    assert_eq!(floats(&sum), [11.0, 22.0, 33.0, 44.0]);
    // In-place: the caller's array changes (reference semantics).
    let q = arr([1.0, 2.0, 3.0, 4.0]);
    call("InverseQuaternion", vec![q.clone()]);
    let inv = floats(&q);
    assert_eq!(&inv[..], &[-1.0, -2.0, -3.0, -4.0]);
    assert!(!log.text().contains("error"), "{}", log.text());
}

#[test]
#[ignore]
fn runs_a_quest_stage_fragment_with_mocked_natives() {
    let log = MemoryLog::default();
    let Some((mut vm, _)) = vm(log.clone()) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let stages = Arc::new(Mutex::new(BTreeMap::<u64, i32>::new()));
    let s = stages.clone();
    vm.register_native("Quest", "GetCurrentStageID", move |c| {
        let h = c.this.as_ref().map(|o| o.handle.0).unwrap_or(0);
        NativeResult::Return(Value::Int(*s.lock().unwrap().get(&h).unwrap_or(&0)))
    });
    for name in [
        "SetObjectiveDisplayed",
        "SetCurrentStageID",
        "SetObjectiveCompleted",
        "Stop",
    ] {
        let rec = calls.clone();
        vm.register_native("Quest", name, move |c| {
            let args: Vec<String> = c.args.iter().map(Value::to_pstring).collect();
            let h = c.this.as_ref().map(|o| o.handle.0).unwrap_or(0);
            rec.lock()
                .unwrap()
                .push(format!("{h:X}.{}({})", c.name, args.join(", ")));
            NativeResult::Return(Value::Bool(true))
        });
    }
    let script = "QF_MG01Pointer_00054D0A";
    let me = Handle(0x54D0A);
    let mg01 = Handle(0x1F258);
    vm.set_native_type(me, "Quest").expect("Quest");
    vm.set_native_type(mg01, "Quest").expect("Quest");
    let q = vm.attach(me, script).expect("attach");
    assert!(vm.set_variable(
        me,
        script,
        "::MG01_var",
        Value::Object(ObjRef::new(mg01, "Quest"))
    ));

    stages.lock().unwrap().insert(mg01.0, 10);
    vm.call_method(q.clone(), "Fragment_0", vec![]);
    vm.run_ops(100_000);
    stages.lock().unwrap().insert(mg01.0, 20);
    vm.call_method(q.clone(), "Fragment_0", vec![]);
    vm.run_ops(100_000);
    vm.call_method(q, "Fragment_2", vec![]);
    vm.run_ops(100_000);
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "54D0A.SetObjectiveDisplayed(10, True, False)",
            "54D0A.SetCurrentStageID(255)",
            "54D0A.SetObjectiveCompleted(10, True)",
            "54D0A.Stop()",
        ],
        "{}",
        log.text()
    );
    assert!(!log.text().contains("error"), "{}", log.text());
}
