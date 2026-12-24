use super::*;
use crate::as3::{Decls, SceneFrames};
use crate::as3::ir::Value;
use crate::as3::run::{self, Stop};
use crate::as3::tests::Mock;

fn ok(src: &str) -> Compiled {
    ok_for(src, None)
}

fn ok_for(src: &str, player: Option<u8>) -> Compiled {
    compile(src, player).unwrap_or_else(|p| panic!("{src:?} didn't compile: {p:?}"))
}

/// The first problem's line and message.
fn err(src: &str) -> (u32, String) {
    match compile(src, None) {
        Ok(c) => panic!("{src:?} compiled to {c:?}"),
        Err(p) => p.first().map(|f| (f.line, f.message.clone())).expect("a problem"),
    }
}

/// Runs a script whose names all link, on a movie where `_x` is 10 and `hero` is half faded.
fn play(src: &str) -> Mock {
    play_for(src, None)
}

fn play_for(src: &str, player: Option<u8>) -> Mock {
    let c = ok_for(src, player);
    let decls = Decls::build([&c]);
    assert_eq!(decls.problems(&c), [], "{src:?}");
    let props = [(("", "x"), 10.0), (("hero", "alpha"), 0.5), (("hero", "scaleX"), 0.55)];
    let mut m = Mock { decls, props: props.map(|((at, p), v)| ((at.to_string(), p), v)).into(), ..Mock::default() };
    let (_, r) = run::run_compiled(&mut m, &c, run::FUEL_PER_RUN);
    assert_eq!(r, Ok::<(), Stop>(()), "{src:?}");
    m
}

/// What the script leaves in the variable `r`.
fn value(src: &str) -> Value {
    play(src).vars.get("r").cloned().unwrap_or_default()
}

/// What the script leaves in `r` in a movie made for Flash Player `player`.
fn value_for(src: &str, player: u8) -> Value {
    play_for(src, Some(player)).vars.get("r").cloned().unwrap_or_default()
}

fn n(v: f64) -> Value {
    Value::Num(v)
}

#[test]
fn timeline_control_reaches_clips_by_the_older_paths() {
    let log = play("stop();\nplay();\n_root.gotoAndPlay(\"go\");\n_parent.stop();\nhero.arm.gotoAndStop(3);\nthis.nextFrame();\n_level0.play();\nhero._parent.play();\n_parent._parent.stop();").log;
    assert_eq!(log, ["This Stop", "This Play", "This Go to “go” and play (root)", "This Stop (parent)", "This Go to frame 3 and stop (hero.arm)", "This Next frame", "This Play (root)", "This Play", "This Stop (parent.parent)"]);
    // The scene comes first, the other way round from ActionScript 3.0.
    assert_eq!(play("gotoAndPlay(\"Menu\", 5);").log, ["This Go to frame 5 in “Menu” and play"]);
    assert_eq!(play("stopAllSounds();").log, ["stop sounds"]);
    assert_eq!(play("ifFrameLoaded (\"end\") {\n  gotoAndPlay(\"loop\");\n}").log, ["This Go to “loop” and play"]);
}

#[test]
fn with_takes_methods_properties_and_names_from_its_clip() {
    let m = play("with (hero) {\n  stop();\n  arm.play();\n  _x = 7;\n  _parent.nextFrame();\n  _root.stop();\n  with (arm) prevFrame();\n}\nstop();");
    assert_eq!(m.log, ["This Stop (hero)", "This Play (hero.arm)", "This Next frame", "This Stop (root)", "This Previous frame (hero.arm)", "This Stop"]);
    assert_eq!(m.props.get(&("hero".into(), "x")), Some(&7.0));
    // Whose variable it is depends on the running movie.
    assert!(err("with (hero) {\n  speed = 1;\n}").1.contains("inside `with`"));
    assert_eq!(value("with (hero) { this.r = 4; }"), n(4.0));
}

#[test]
fn variables_need_no_declaration_and_annotations_change_nothing() {
    assert_eq!(value("n = 2;\nr = n * 3;"), n(6.0));
    assert_eq!(value("var r:Number = \"5\";"), Value::str("5"));
    assert_eq!(value("this.n = 4;\nr = this.n + n;"), n(8.0));
    // `x` is a variable; `_x` is the property.
    assert_eq!(value("x = 1;\nr = x + _x;"), n(11.0));
    // A function's own names stay in it; the others are the timeline's.
    let m = play("function f(a, b) {\n  var t = a;\n  total = t + 1;\n  return b;\n}\nr = f(4);");
    assert_eq!((m.vars.get("total"), m.vars.get("t"), m.vars.get("r")), (Some(&n(5.0)), None, Some(&Value::Undefined)));
}

#[test]
fn a_variable_that_nothing_sets_is_said_not_run() {
    let c = ok("r = speed + 1;\ngo();");
    let said: Vec<String> = Decls::build([&c]).problems(&c).iter().map(ToString::to_string).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().any(|p| p == "line 1, column 5: `speed` is read, but no script of this timeline sets it"), "{said:?}");
    // Another frame of the timeline may set it.
    let other = ok("speed = 3;\nfunction go() {}");
    assert_eq!(Decls::build([&other, &c]).problems(&c), []);
}

#[test]
fn the_older_operators_mean_what_they_did() {
    assert_eq!(value("r = 1 <> 2;"), Value::Bool(true));
    assert_eq!(value("r = (1 < 2) and not (3 > 4);"), Value::Bool(true));
    assert_eq!(value("r = false or 5;"), n(5.0));
    // The word comparisons and `add` take text.
    assert_eq!(value("r = 10 lt 9;"), Value::Bool(true));
    assert_eq!(value("r = 1 add 2;"), Value::str("12"));
    assert_eq!(value("r = \"a\" eq \"a\";"), Value::Bool(true));
    assert_eq!(value("r = \"a\" ne \"b\";"), Value::Bool(true));
    assert_eq!(value("r = int(3.9) + Number(\"2\");"), n(5.0));
    assert_eq!(value("r = \"a\" + newline;"), Value::str("a\r"));
    let Value::Num(v) = value("r = random(6);") else { panic!("a number") };
    assert!((0.0..6.0).contains(&v) && v.fract() == 0.0, "{v}");
}

#[test]
fn alpha_and_scale_are_percentages() {
    assert_eq!(value("r = hero._alpha;"), n(50.0));
    assert_eq!(value("r = hero._xscale;"), n(55.0));
    let alpha = |src: &str| play(src).props.get(&("hero".to_string(), "alpha")).copied();
    assert_eq!(alpha("hero._alpha = 20;"), Some(0.2));
    assert_eq!(alpha("hero._alpha -= 10;"), Some(0.4));
    assert_eq!(alpha("hero._alpha++;"), Some(0.51));
    assert_eq!(value("r = hero._alpha++;"), n(50.0));
    assert_eq!(value("r = ++hero._alpha;"), n(51.0));
    assert_eq!(value("r = hero._alpha = 20;"), n(20.0));
    assert_eq!(play("_rotation = 90;").props.get(&(String::new(), "rotation")), Some(&90.0));
}

#[test]
fn what_is_outside_the_subset_is_said_where_it_is() {
    for (src, line, part) in [
        ("stop();\non (release) { play(); }", 2, "belongs on a button or movie clip"),
        ("tellTarget (\"/a\") { stop(); }", 1, "`tellTarget`"),
        ("r = hero._width;", 1, "`_width`"),
        ("r = getTimer();", 1, "`getTimer` isn't supported yet"),
        ("if (Key.isDown(37)) { stop(); }", 1, "`isDown`"),
        ("loadMovie(\"a.swf\", 1);", 1, "`loadMovie`"),
        ("a = [1, 2];", 1, "arrays"),
        ("r = _root[\"a\" + 1]._x;", 1, "computed name"),
        ("gotoandplay(3);", 1, "is written `gotoAndPlay`"),
        ("Speed = 1;\nr = speed;", 2, "upper and lower case"),
        ("gotoAndPlay(0);", 1, "frame number"),
        ("r = _root._parent._x;", 1, "no `_parent`"),
        ("hero = 1;\nhero._x = 2;", 2, "is a variable"),
        ("switch (a) { }", 1, "`switch`"),
        ("_currentframe = 3;", 1, "only be read"),
    ] {
        let (l, m) = err(src);
        assert!(l == line && m.contains(part), "{src:?}: line {l}: {m}");
    }
    let c = ok("getURL(\"http://example.com\", \"_blank\");\nstop();");
    assert_eq!((c.body.len(), c.notes.len()), (1, 1), "ignored, and noted");
}

#[test]
fn a_call_outside_the_movie_is_ignored_only_with_plain_arguments() {
    for args in ["", "address", "\"page\" + n + \".html\", \"_blank\"", "_root.pages[n]", "big ? \"a\" : -n"] {
        assert_eq!(ok(&format!("getURL({args});\nstop();")).notes.len(), 1, "{args}");
    }
    // Leaving the call out would leave these out too.
    for args in ["makeURL()", "n = 1", "\"page\" + n++", "\"a\", --n", "[pick()]", "big ? go() : \"b\""] {
        for call in ["getURL", "fscommand"] {
            let (l, m) = err(&format!("function makeURL() {{ n = 1; }}\n{call}({args});\nstop();"));
            assert!(l == 2 && m.contains(call) && m.contains("changes a variable"), "{call}({args}): line {l}: {m}");
        }
    }
}

#[test]
fn a_frame_counts_as_loaded_only_when_the_movie_has_it() {
    let scene = |name: &str, frames, labels: &[&str]| SceneFrames { name: name.into(), frames, labels: labels.iter().map(|l| l.to_string()).collect() };
    // A clip's own timeline, then the main one.
    let timelines = vec![vec![scene("", 3, &["half"])], vec![scene("Loader", 10, &["end"]), scene("Main", 40, &["menu"])]];
    let why = |frame: &str| -> Vec<String> {
        let c = ok(&format!("ifFrameLoaded ({frame}) {{ play(); }}"));
        let d = Decls { timelines: Some(timelines.clone()), ..Decls::build([&c]) };
        d.problems(&c).into_iter().map(|p| p.message).collect()
    };
    for there in ["1", "50", "\"half\"", "\"end\"", "\"menu\"", "\"Main\", 40", "\"Main\", \"menu\""] {
        assert_eq!(why(there), Vec::<String>::new(), "{there}");
    }
    for (missing, part) in [("51", "frame 51"), ("0", "frame 0"), ("1.5", "frame 1.5"), ("\"fin\"", "“fin”"), ("\"Loader\", 11", "frame 11"), ("\"Loader\", \"menu\"", "“menu”"), ("\"Credits\", 1", "scene “Credits”")] {
        let m = why(missing);
        assert!(m.len() == 1 && m[0].contains(part), "{missing}: {m:?}");
    }
    // One the script works out can't be checked before it runs.
    for (src, part) in [("ifFrameLoaded (n) { play(); }", "works out"), ("ifFrameLoaded (_totalframes) { play(); }", "works out"), ("ifFrameLoaded (n, 1) { play(); }", "scene by its name"), ("with (hero) { ifFrameLoaded (1) { play(); } }", "inside `with`")] {
        assert!(err(src).1.contains(part), "{src}: {:?}", err(src));
    }
}

/// Adobe, ActionScript 2.0 Language Reference: `undefined`, `Number`, `String` and `Boolean`
/// "changed in Flash Player 7".
#[test]
fn undefined_and_text_convert_as_the_movies_player_version_has_it() {
    for old in [4, 5, 6] {
        assert_eq!(value_for("var u;\nr = u + 1;", old), n(1.0));
        assert_eq!(value_for("var u;\nr = \"a\" + u;", old), Value::str("a"));
        assert_eq!(value_for("var u;\nr = Number(u);", old), n(0.0));
        assert_eq!(value_for("var u;\nr = String(u);", old), Value::str(""));
        assert_eq!(value_for("var u;\nu++;\nr = u;", old), n(1.0));
        assert_eq!(value_for("var u;\nr = u < 5;", old), Value::Bool(true));
        assert_eq!(value_for("r = Boolean(\"yes\");", old), Value::Bool(false));
        assert_eq!(value_for("r = \"2\" ? 1 : 0;", old), n(1.0));
        assert_eq!(value_for("r = !\"yes\";", old), Value::Bool(true));
    }
    for new in [7, 8, 9] {
        assert!(matches!(value_for("var u;\nr = u + 1;", new), Value::Num(v) if v.is_nan()));
        assert_eq!(value_for("var u;\nr = \"a\" + u;", new), Value::str("aundefined"));
        assert_eq!(value_for("var u;\nr = String(u);", new), Value::str("undefined"));
        assert_eq!(value_for("r = Boolean(\"yes\");", new), Value::Bool(true));
    }
    // "The statement undefined == 0 is false in ActionScript after Flash 4."
    for any in [5, 6, 7] {
        assert_eq!(value_for("var u;\nr = u == 0;", any), Value::Bool(false));
        assert_eq!(value_for("var u;\nr = u == null;", any), Value::Bool(true));
    }
}

/// Learning ActionScript 2.0, "About case sensitivity": names differ by case from version 7.
#[test]
fn upper_and_lower_case_matter_from_flash_player_7() {
    assert_eq!(value_for("Speed = 3;\nr = sPEED;", 6), n(3.0));
    assert_eq!(value_for("function Go(A) { return a + 1; }\nr = GO(2);", 5), n(3.0));
    assert_eq!(play_for("GotoAndPlay(3);\n_ROOT.Stop();", Some(5)).log, ["This Go to frame 3 and play", "This Stop (root)"]);
    assert_eq!(value_for("r = MATH.Round(2.6) + _X;", 6), n(13.0));
    // An instance is looked for by the name as written.
    assert_eq!(play_for("Hero.stop();", Some(5)).log, ["This Stop (Hero)"]);
    // Two frames of an older movie share a variable however each writes it.
    let (a, b) = (ok_for("Total = 1;", Some(6)), ok_for("r = total;", Some(6)));
    assert_eq!(Decls::build([&a, &b]).problems(&b), []);
    // From 7 they are two names, and one that isn't set is said.
    assert_eq!(value_for("Speed = 3;\nspeed = 4;\nr = Speed;", 7), n(3.0));
    assert!(compile("gotoandplay(3);", Some(7)).is_err());
}

#[test]
fn variables_of_other_clips_are_read_and_set() {
    let c = ok("hero.speed = 2;\nhero.speed += 3;\nr = hero.speed;\n_root.score++;");
    assert_eq!(c.sets_of, ["score", "speed"]);
    let m = play("hero.speed = 2;\nhero.speed += 3;\nr = hero.speed;\n_root.score = 7;\n_root.score++;\nq = _root.score;");
    assert_eq!((m.vars.get("r"), m.vars.get("q")), (Some(&n(5.0)), Some(&n(8.0))));
    assert_eq!(m.vars.get("speed"), None, "it is the clip's, not the timeline's");
    // "A reference to an undefined value returns the special value undefined."
    assert_eq!(value("r = hero.nothing;"), Value::Undefined);
    assert_eq!(value("with (hero) { this.r = 4; }"), n(4.0));
    assert_eq!(value_for("_root.Score = 7;\nr = _root.score;", 6), n(7.0));
}

#[test]
fn a_clip_that_is_not_there_reads_as_undefined() {
    let m = play("r = ghost._x;\nq = ghost.speed;\ns = 1;");
    assert_eq!((m.vars.get("r"), m.vars.get("s")), (Some(&Value::Undefined), Some(&n(1.0))), "the script went on");
    assert!(m.log.iter().any(|l| l.contains("ghost")), "and Output said so: {:?}", m.log);
}

#[test]
fn a_movie_is_wholly_loaded() {
    assert_eq!(value("r = _root.getBytesLoaded() / _root.getBytesTotal() * 100;"), n(100.0));
    assert_eq!(value("r = this.getBytesLoaded() >= getBytesTotal() && getBytesTotal() > 0;"), Value::Bool(true));
    assert_eq!(value("r = _framesloaded == _totalframes;"), Value::Bool(true));
    assert!(err("r = getBytesLoaded(1);").1.contains("no arguments"));
}

/// "The statement my_mc._rotation = 450 is the same as my_mc._rotation = 90."
#[test]
fn rotation_reads_between_minus_180_and_180() {
    for (set, reads) in [(450.0, 90.0), (180.0, 180.0), (-90.0, -90.0), (270.0, -90.0), (-270.0, 90.0), (10.5, 10.5)] {
        assert_eq!(value(&format!("hero._rotation = {set};\nr = hero._rotation;")), n(reads), "{set}");
    }
}

#[test]
fn int_drops_the_fraction_of_any_number() {
    assert_eq!(value("r = int(-3.9);"), n(-3.0));
    assert_eq!(value("r = int(3000000000.5);"), n(3_000_000_000.0));
}

#[test]
fn a_rebuilt_script_with_a_missing_step_does_not_run() {
    let (line, m) = err(&format!("// Rebuilt.\nstop();\n{UNKNOWN_STEP} type 0x7f, values []\n"));
    assert!(line == 3 && m.contains("a step missing"), "{line}: {m}");
}

#[test]
fn actionscript_3_reads_as_it_did() {
    use crate::as3;
    for src in ["r = 1 <> 2;", "var a:int = 1;\nvar b:Boolean = a and 1;", "with (hero) { stop(); }", "ifFrameLoaded (3) { stop(); }"] {
        assert!(as3::compile(src).is_err(), "{src:?}");
    }
}

#[test]
fn any_text_compiles_or_says_why() {
    const PARTS: [&str; 30] = ["with", "(", ")", "{", "}", "a", "_root", "_parent", ".", "=", "<", ">", "<>", "and", "not", "add", "1", "\"s\"", ";", "\n", "if", "else", "function", "ifFrameLoaded", "_alpha", "++", "this", ",", "gotoAndPlay", "on"];
    let mut seed = 7u32;
    for _ in 0..20_000 {
        let mut src = String::new();
        for _ in 0..12 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            src.push_str(PARTS[(seed >> 16) as usize % PARTS.len()]);
            src.push(' ');
        }
        if let Ok(c) = compile(&src, Some(5)) {
            let mut m = Mock { decls: Decls::build([&c]), ..Mock::default() };
            let _ = run::run_compiled(&mut m, &c, 1000);
        }
    }
    for deep in ["with(a)", "(", "not ", "ifFrameLoaded(1)", "a and "] {
        assert!(compile(&deep.repeat(5000), None).is_err());
    }
}
