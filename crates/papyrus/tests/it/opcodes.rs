//! One test per opcode family, on synthetic scripts.

use sky_papyrus::testutil::*;
use sky_papyrus::{Handle, ObjRef, Value};

fn int(v: Value) -> i32 {
    match v {
        Value::Int(i) => i,
        other => panic!("expected Int, got {other:?}"),
    }
}
fn float(v: Value) -> f32 {
    match v {
        Value::Float(f) => f,
        other => panic!("expected Float, got {other:?}"),
    }
}
fn string(v: Value) -> String {
    match v {
        Value::String(s) => s.to_string(),
        other => panic!("expected String, got {other:?}"),
    }
}
fn boolean(v: Value) -> bool {
    match v {
        Value::Bool(b) => b,
        other => panic!("expected Bool, got {other:?}"),
    }
}

#[test]
fn nop_and_return_literal() {
    assert_eq!(int(eval("Int", &[], "Nop\nReturn 7").0), 7);
}

#[test]
fn falling_off_the_end_returns_none() {
    assert!(matches!(eval("None", &[], "Nop").0, Value::None));
}

#[test]
fn integer_arithmetic_wraps() {
    let l = [("a", "Int")];
    assert_eq!(
        int(eval("Int", &l, "IAdd a 2147483647 1\nReturn a").0),
        i32::MIN
    );
    assert_eq!(
        int(eval("Int", &l, "ISub a -2147483648 1\nReturn a").0),
        i32::MAX
    );
    assert_eq!(int(eval("Int", &l, "IMul a 65536 65536\nReturn a").0), 0);
    assert_eq!(int(eval("Int", &l, "IDiv a -7 2\nReturn a").0), -3);
    assert_eq!(int(eval("Int", &l, "IMod a -7 2\nReturn a").0), -1);
    assert_eq!(
        int(eval("Int", &l, "IDiv a -2147483648 -1\nReturn a").0),
        i32::MIN
    );
    assert_eq!(int(eval("Int", &l, "INeg a 5\nReturn a").0), -5);
}

#[test]
fn integer_division_by_zero_logs_and_yields_zero() {
    let l = [("a", "Int")];
    for op in ["IDiv", "IMod"] {
        let (v, log) = eval("Int", &l, &format!("Assign a 9\n{op} a 5 0\nReturn a"));
        assert_eq!(int(v), 0);
        assert!(
            log.text().contains("error: Cannot divide by zero"),
            "{}",
            log.text()
        );
    }
}

#[test]
fn float_arithmetic() {
    let l = [("f", "Float")];
    assert_eq!(
        float(eval("Float", &l, "FAdd f 1.5 2.25\nReturn f").0),
        3.75
    );
    assert_eq!(float(eval("Float", &l, "FSub f 1.5 2.0\nReturn f").0), -0.5);
    assert_eq!(float(eval("Float", &l, "FMul f 1.5 2.0\nReturn f").0), 3.0);
    assert_eq!(float(eval("Float", &l, "FDiv f 1.0 4.0\nReturn f").0), 0.25);
    assert_eq!(float(eval("Float", &l, "FNeg f 2.5\nReturn f").0), -2.5);
    let (v, log) = eval("Float", &l, "FDiv f 1.0 0.0\nReturn f");
    assert_eq!(float(v), 0.0);
    assert!(log.text().contains("Cannot divide by zero"));
}

#[test]
fn not_assign_and_strcat() {
    assert!(boolean(
        eval("Bool", &[("b", "Bool")], "Not b 0\nReturn b").0
    ));
    assert!(!boolean(
        eval("Bool", &[("b", "Bool")], "Not b \"x\"\nReturn b").0
    ));
    let l = [("s", "String"), ("t", "String")];
    assert_eq!(
        string(eval("String", &l, "Assign t \"n=\"\nStrCat s t 1.0\nReturn s").0),
        "n=1.000000"
    );
    assert_eq!(
        string(eval("String", &l, "StrCat s 3 true\nReturn s").0),
        "3True"
    );
}

#[test]
fn cast_uses_the_destination_type() {
    assert_eq!(
        int(eval("Int", &[("i", "Int")], "Cast i \"12abc\"\nReturn i").0),
        12
    );
    assert_eq!(
        int(eval("Int", &[("i", "Int")], "Cast i -3.7\nReturn i").0),
        -3
    );
    assert_eq!(
        float(eval("Float", &[("f", "Float")], "Cast f 3\nReturn f").0),
        3.0
    );
    assert_eq!(
        string(eval("String", &[("s", "String")], "Cast s 0.5\nReturn s").0),
        "0.500000"
    );
    assert!(boolean(
        eval("Bool", &[("b", "Bool")], "Cast b \"a\"\nReturn b").0
    ));
    assert!(!boolean(
        eval("Bool", &[("b", "Bool")], "Cast b none\nReturn b").0
    ));
}

#[test]
fn comparisons() {
    let l = [("b", "Bool")];
    let t = |code: &str| boolean(eval("Bool", &l, &format!("{code}\nReturn b")).0);
    assert!(t("CmpEq b \"ABC\" \"abc\""));
    assert!(t("CmpEq b 2 2.0"));
    assert!(!t("CmpEq b 1 2"));
    assert!(t("CmpLt b 1 2"));
    assert!(t("CmpLe b 2 2"));
    assert!(!t("CmpGt b 1.5 2"));
    assert!(t("CmpGe b \"b\" \"A\""));
    assert!(t("CmpEq b none none"));
}

#[test]
fn jumps_loop_sums_one_to_ten() {
    let code = "\
        Assign i 1
        Assign sum 0
        CmpLe c i 10
        JmpF c 4
        IAdd sum sum i
        IAdd i i 1
        Jmp -4
        Return sum";
    let l = [("i", "Int"), ("sum", "Int"), ("c", "Bool")];
    assert_eq!(int(eval("Int", &l, code).0), 55);
    // JmpT
    let code = "JmpT true 2\nReturn 1\nReturn 2";
    assert_eq!(int(eval("Int", &[], code).0), 2);
}

#[test]
fn arrays_have_reference_semantics_and_typed_defaults() {
    let l = [("a", "Int[]"), ("b", "Int[]"), ("x", "Int"), ("n", "Int")];
    let code = "\
        ArrayCreate a 3
        Assign b a
        ArraySetElement b 1 42
        ArrayGetElement x a 1
        ArrayGetElement n a 2
        IAdd x x n
        ArrayLength n a
        IMul x x n
        Return x";
    assert_eq!(int(eval("Int", &l, code).0), 126);
    let l = [("a", "String[]"), ("s", "String")];
    let code = "ArrayCreate a 1\nArrayGetElement s a 0\nReturn s";
    assert_eq!(string(eval("String", &l, code).0), "");
}

#[test]
fn array_find_and_rfind() {
    let l = [("a", "String[]"), ("i", "Int"), ("j", "Int"), ("k", "Int")];
    let code = "\
        ArrayCreate a 4
        ArraySetElement a 0 \"x\"
        ArraySetElement a 1 \"Y\"
        ArraySetElement a 2 \"x\"
        ArraySetElement a 3 \"y\"
        ArrayFindElement a i \"y\" 0
        ArrayRFindElement a j \"X\" -1
        ArrayFindElement a k \"z\" 0
        IMul i i 100
        IMul j j 10
        IAdd i i j
        IAdd i i k
        Return i";
    // first "y" (case-insensitive) at 1, last "x" at 2, "z" missing (-1)
    assert_eq!(int(eval("Int", &l, code).0), 119);
    let code = "\
        ArrayCreate a 4
        ArraySetElement a 0 \"x\"
        ArraySetElement a 2 \"x\"
        ArrayFindElement a i \"x\" 1
        ArrayRFindElement a j \"x\" 1
        IMul i i 10
        IAdd i i j
        Return i";
    assert_eq!(int(eval("Int", &l, code).0), 20);
}

#[test]
fn array_bounds_and_size_limits_are_logged() {
    let l = [("a", "Int[]"), ("x", "Int")];
    let (v, log) = eval(
        "Int",
        &l,
        "ArrayCreate a 2\nArrayGetElement x a 5\nReturn x",
    );
    assert!(matches!(v, Value::None | Value::Int(0)));
    assert!(
        log.text().contains("Array index 5 is out of range (0-1)"),
        "{}",
        log.text()
    );
    let (v, log) = eval(
        "Int",
        &l,
        "ArrayCreate a 2\nArraySetElement a -1 3\nArrayLength x a\nReturn x",
    );
    assert_eq!(int(v), 2);
    assert!(log.text().contains("Array index -1 is out of range (0-1)"));
    for n in [0, 129] {
        let (v, log) = eval("Int[]", &l, &format!("ArrayCreate a {n}\nReturn a"));
        assert!(matches!(v, Value::None), "size {n}");
        assert!(
            log.text().contains("Cannot create an array of size"),
            "{}",
            log.text()
        );
    }
    let (v, _) = eval("Int[]", &l, "ArrayCreate a 128\nReturn a");
    assert!(matches!(v, Value::Array(a) if a.len() == 128));
    // Length of a None array is 0.
    assert_eq!(int(eval("Int", &l, "ArrayLength x a\nReturn x").0), 0);
}

#[test]
fn call_static_and_call_method_on_self() {
    let s = Script::new("M")
        .func(
            "",
            "Twice",
            Func::new("Int")
                .params(&[("v", "Int")])
                .locals(&[("r", "Int")])
                .code("IMul r v 2\nReturn r")
                .global(),
        )
        .func(
            "",
            "Plus1",
            Func::new("Int")
                .params(&[("v", "Int")])
                .locals(&[("r", "Int")])
                .code("IAdd r v 1\nReturn r"),
        )
        .func(
            "",
            "Run",
            Func::new("Int")
                .locals(&[("r", "Int")])
                .code("CallStatic M Twice r 20\nCallMethod Plus1 self r r\nReturn r"),
        );
    let (mut vm, log) = vm_with(&[s]);
    let me = vm.attach(Handle(1), "M").expect("attach");
    let id = vm.call_method(me, "run", vec![]);
    vm.run_ops(10_000);
    assert_eq!(int(vm.take_result(id).expect("done")), 41, "{}", log.text());
}

#[test]
fn natives_receive_self_and_args_and_missing_natives_return_none() {
    let s = Script::new("N")
        .func(
            "",
            "Add",
            Func::new("Int")
                .params(&[("a", "Int"), ("b", "Int")])
                .native(),
        )
        .func("", "Missing", Func::new("Int").native().global())
        .func(
            "",
            "Run",
            Func::new("Int")
                .locals(&[("r", "Int"), ("m", "Int")])
                .code("CallMethod Add self r 3 4\nCallStatic N Missing m\nIAdd r r m\nReturn r"),
        );
    let (mut vm, log) = vm_with(&[s]);
    vm.register_native("n", "ADD", |c| {
        let h = c.this.as_ref().map(|o| o.handle.0 as i32).unwrap_or(-100);
        sky_papyrus::NativeResult::Return(Value::Int(c.args[0].to_int() + c.args[1].to_int() + h))
    });
    let me = vm.attach(Handle(10), "N").expect("attach");
    let id = vm.call_method(me, "Run", vec![]);
    vm.run_ops(10_000);
    assert_eq!(int(vm.take_result(id).expect("done")), 17);
    assert!(
        log.text()
            .contains("error: Unbound native function \"Missing\" called"),
        "{}",
        log.text()
    );
}

#[test]
fn call_on_none_object_is_logged_and_continues() {
    let s = Script::new("C").func(
        "",
        "F",
        Func::new("Int")
            .locals(&[("o", "C"), ("r", "Int")])
            .code("Assign r 5\nCallMethod Foo o r\nReturn r")
            .global(),
    );
    let (mut vm, log) = vm_with(&[s]);
    let id = vm.call_static("C", "F", vec![]).expect("call");
    vm.run_ops(1000);
    assert!(matches!(vm.take_result(id), Some(Value::None)));
    assert!(
        log.text()
            .contains("error: Cannot call Foo() on a None object, aborting function call"),
        "{}",
        log.text()
    );
}

#[test]
fn properties_auto_and_function_backed() {
    let target = Script::new("Target")
        .var("::count_var", "Int", "3")
        .var("backing", "Int", "0")
        .auto_prop("Count", "Int", "::count_var")
        .prop(
            "Doubled",
            "Int",
            Some(
                Func::new("Int")
                    .locals(&[("r", "Int")])
                    .code("IMul r backing 2\nReturn r"),
            ),
            Some(
                Func::new("None")
                    .params(&[("v", "Int")])
                    .code("Assign backing v"),
            ),
        );
    let user = Script::new("User").func(
        "",
        "Run",
        Func::new("Int")
            .params(&[("t", "Target")])
            .locals(&[("a", "Int"), ("b", "Int")])
            .code(
                "PropGet Count t a\n\
                 IAdd a a 1\n\
                 PropSet Count t a\n\
                 PropSet Doubled t 5\n\
                 PropGet Doubled t b\n\
                 PropGet count t a\n\
                 IAdd a a b\n\
                 Return a",
            )
            .global(),
    );
    let (mut vm, log) = vm_with(&[target, user]);
    let t = vm.attach(Handle(2), "Target").expect("attach");
    let id = vm
        .call_static("User", "Run", vec![Value::Object(t)])
        .expect("call");
    vm.run_ops(10_000);
    assert_eq!(int(vm.take_result(id).expect("done")), 14, "{}", log.text());
    assert_eq!(
        vm.get_variable(Handle(2), "Target", "::count_var").map(int),
        Some(4)
    );
}

#[test]
fn property_on_none_is_logged() {
    let s = Script::new("P").func(
        "",
        "F",
        Func::new("Int")
            .locals(&[("o", "P"), ("r", "Int")])
            .code("PropGet Thing o r\nReturn r")
            .global(),
    );
    let (mut vm, log) = vm_with(&[s]);
    let id = vm.call_static("P", "F", vec![]).expect("call");
    vm.run_ops(1000);
    let _ = vm.take_result(id);
    assert!(
        log.text()
            .contains("Cannot access property Thing on a None object"),
        "{}",
        log.text()
    );
}

#[test]
fn object_casts_check_the_type() {
    let base = Script::new("Base");
    let child = Script::new("Child").extends("Base");
    let other = Script::new("Other");
    let t = Script::new("T").func(
        "",
        "F",
        Func::new("Int")
            .params(&[("o", "Base")])
            .locals(&[("c", "Child"), ("x", "Other"), ("b", "Bool"), ("r", "Int")])
            .code(
                "Cast c o\n\
                 Cast x o\n\
                 Cast b c\n\
                 JmpF b 2\n\
                 IAdd r r 1\n\
                 Cast b x\n\
                 JmpF b 2\n\
                 IAdd r r 10\n\
                 Return r",
            )
            .global(),
    );
    let (mut vm, _log) = vm_with(&[base, child, other, t]);
    let o = vm.attach(Handle(5), "Child").expect("attach");
    let as_base = Value::Object(ObjRef::new(o.handle, "Base"));
    let id = vm.call_static("T", "F", vec![as_base]).expect("call");
    vm.run_ops(1000);
    assert_eq!(int(vm.take_result(id).expect("done")), 1);
}

#[test]
fn integer_min_over_minus_one_wraps() {
    let l = [("a", "Int")];
    assert_eq!(
        int(eval("Int", &l, "IDiv a -2147483648 -1\nReturn a").0),
        i32::MIN
    );
    assert_eq!(int(eval("Int", &l, "IMod a -2147483648 -1\nReturn a").0), 0);
}

#[test]
fn jumps_use_truthiness_of_strings_objects_and_arrays() {
    let l = [("a", "Int[]"), ("o", "T"), ("r", "Int")];
    // empty string false, non-empty true
    let t = |pre: &str, cond: &str, jt: &str| {
        let code = format!("{pre}\n{jt} {cond} 2\nReturn 0\nReturn 1");
        int(eval("Int", &l, &code).0)
    };
    assert_eq!(t("Nop", "\"\"", "JmpT"), 0);
    assert_eq!(t("Nop", "\"x\"", "JmpT"), 1);
    assert_eq!(t("Nop", "\"\"", "JmpF"), 1);
    assert_eq!(t("Nop", "o", "JmpT"), 0); // None object
    assert_eq!(t("Nop", "a", "JmpF"), 1); // None array
    assert_eq!(t("ArrayCreate a 1", "a", "JmpT"), 1);
    // A real object is true.
    let s = Script::new("T").func(
        "",
        "F",
        Func::new("Int").code("JmpT self 2\nReturn 0\nReturn 1"),
    );
    let (mut vm, _log) = vm_with(&[s]);
    let me = vm.attach(Handle(1), "T").expect("attach");
    let id = vm.call_method(me, "F", vec![]);
    vm.run_ops(100);
    assert_eq!(int(vm.take_result(id).expect("done")), 1);
}

#[test]
fn find_with_start_past_the_end() {
    let l = [("a", "Int[]"), ("i", "Int"), ("j", "Int")];
    let code = "\
        ArrayCreate a 3
        ArraySetElement a 2 5
        ArrayFindElement a i 5 3
        ArrayRFindElement a j 5 10
        IMul i i 10
        IAdd i i j
        Return i";
    // Find from past the end finds nothing (-1); RFind from past the end
    // starts at the last element (2).
    assert_eq!(int(eval("Int", &l, code).0), -8);
}

#[test]
fn arrays_cannot_hold_arrays_and_elements_take_the_array_type() {
    let l = [("a", "Int[]"), ("s", "String"), ("x", "Int")];
    let (v, log) = eval(
        "String",
        &l,
        "ArrayCreate a 2\nArraySetElement a 0 a\nArraySetElement a 1 2.9\nCast s a\nReturn s",
    );
    assert_eq!(string(v), "[0, 2]");
    assert!(
        log.text()
            .contains("error: Cannot store an array in an array"),
        "{}",
        log.text()
    );
    let (v, _) = eval(
        "Int",
        &l,
        "ArrayCreate a 1\nArraySetElement a 0 \"7\"\nArrayGetElement x a 0\nReturn x",
    );
    assert_eq!(int(v), 7);
}

#[test]
fn strcat_output_is_capped() {
    let l = [("s", "String"), ("i", "Int"), ("c", "Bool")];
    let code = "\
        Assign s \"0123456789abcdef\"
        StrCat s s s
        IAdd i i 1
        CmpLt c i 30
        JmpT c -3
        Return s";
    let (v, log) = eval("String", &l, code);
    assert_eq!(string(v).len(), sky_papyrus::MAX_STRING_LEN);
    assert!(
        log.text().contains("warning: String too long"),
        "{}",
        log.text()
    );
}
