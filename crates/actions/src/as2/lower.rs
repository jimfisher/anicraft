//! Lowering ActionScript 1.0 and 2.0 to the script IR. The differences from ActionScript 3.0
//! are settled here, so one evaluator runs both:
//!
//! * A variable needs no `var`: a name a script assigns is a variable of its timeline, unless
//!   the function it is in declares it. Annotations (`:Number`) never change a value.
//! * Properties start with an underscore, so `x` is a variable. `_alpha`, `_xscale` and
//!   `_yscale` are percentages, converted as they are read and set.
//! * `gotoAndPlay` takes the scene first; a call may leave arguments out.
//! * In `with (clip)`, properties, methods and instance names are the clip's. A variable there
//!   could be the clip's or the timeline's, which only the running movie knows, so it is a
//!   problem.
//! * Up to Flash Player 6 upper and lower case are one, so there the language's own names are
//!   respelled ([`spelled`]) and variables and functions go by their lower-case names. From 7
//!   they differ. When the version isn't known, names that differ only in case are a problem.

use crate::as3::ir::{self, BinOp, Expr as X, Function, LValue, MathFn, Method, Param, Place, Prop, Rules, S as IS, Stmt as IStmt, Ty, UnOp, Value};
use crate::as3::lex::{Tok, Token};
use crate::as3::lower::{collect_vars, count, label_ok};
use crate::as3::parse::{E, Expr, Func, S, Stmt};
use crate::as3::{Compiled, FrameName, Free, Loaded, MAX_PROBLEMS, Pos, Problem, run};
use crate::{MAX_FRAME, MAX_LABEL_CHARS, Target, valid_instance_name};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Calls that would reach outside the movie: ignored, and noted, when their arguments are [`plain`].
const OUTSIDE: [&str; 3] = ["getURL", "fscommand", "FSCommand"];
/// Classes and built-in functions that aren't run, so they are never taken for the script's own.
const UNSUPPORTED: [&str; 58] = [
    "Array", "Color", "Date", "Key", "LoadVars", "Math", "Mouse", "MovieClip", "Object", "Selection", "Sound", "Stage", "System", "TextField", "TextFormat", "XML", "attachMovie", "call", "chr", "clearInterval", "duplicateMovieClip", "escape", "eval", "getBounds", "getBytesLoaded", "getBytesTotal", "getProperty", "getTimer", "getVersion", "globalToLocal", "hitTest", "isFinite", "isNaN", "length", "loadMovie", "loadMovieNum", "loadVariables", "loadVariablesNum", "localToGlobal",
    "ord", "parseFloat", "parseInt", "print", "printAsBitmap", "removeMovieClip", "setInterval", "setProperty", "startDrag", "stopDrag", "substring", "swapDepths", "targetPath", "tellTarget", "toggleHighQuality", "unescape", "unloadMovie", "unloadMovieNum", "updateAfterEvent",
];
/// The movie's size as `getBytesTotal` and `getBytesLoaded` give it. The whole movie is here from
/// the start and has no `.swf` to measure, so only that the two are equal means anything.
const MOVIE_BYTES: f64 = 100_000.0;
const BYTES: [&str; 2] = ["getBytesLoaded", "getBytesTotal"];
/// Members clips and text fields have had since Flash Player 6. Kept as variables they would do
/// nothing, so a script that names one of another instance doesn't run.
const MEMBERS: [&str; 40] = [
    "autoSize", "background", "backgroundColor", "blendMode", "border", "borderColor", "bottomScroll", "cacheAsBitmap", "embedFonts", "enabled", "filters", "focusEnabled", "hitArea", "hscroll", "html", "htmlText", "maxChars", "maxhscroll", "maxscroll", "menu", "mouseWheelEnabled", "multiline", "opaqueBackground", "password", "restrict", "scale9Grid", "scroll", "scrollRect", "selectable", "styleSheet", "tabChildren", "tabEnabled", "tabIndex", "text", "textColor",
    "trackAsMenu", "transform", "type", "useHandCursor", "wordWrap",
];
/// The first Flash Player with those members.
const MEMBERS_SINCE: u8 = 6;
/// Properties of the older language that aren't read or set here.
const UNSUPPORTED_PROPS: [&str; 11] = ["_droptarget", "_focusrect", "_global", "_height", "_highquality", "_lockroot", "_quality", "_soundbuftime", "_target", "_url", "_width"];
/// The functions and names every script has.
const BUILTINS: [&str; 16] = ["gotoAndPlay", "gotoAndStop", "nextFrame", "nextScene", "play", "prevFrame", "prevScene", "stop", "stopAllSounds", "trace", "random", "int", "Number", "String", "Boolean", "newline"];
const PROPS: [(&str, Prop, bool); 13] = [
    ("_x", Prop::X, false),
    ("_y", Prop::Y, false),
    ("_rotation", Prop::Rotation, false),
    ("_visible", Prop::Visible, false),
    ("_name", Prop::Name, false),
    ("_xmouse", Prop::MouseX, false),
    ("_ymouse", Prop::MouseY, false),
    ("_currentframe", Prop::CurrentFrame, false),
    ("_totalframes", Prop::TotalFrames, false),
    // The whole movie is here from the start.
    ("_framesloaded", Prop::TotalFrames, false),
    ("_alpha", Prop::Alpha, true),
    ("_xscale", Prop::ScaleX, true),
    ("_yscale", Prop::ScaleY, true),
];
const PATH_WORDS: [&str; 3] = ["_root", "_parent", "_level0"];

/// A property by its underscored name, and whether it is a percentage.
fn property(n: &str) -> Option<(Prop, bool)> {
    PROPS.iter().find(|(k, ..)| *k == n).map(|(_, p, percent)| (*p, *percent))
}

/// Script text for the players that ignore case: the language's own names as it writes them.
/// A function's name is one only where it is called, so an instance keeps its spelling.
pub(super) fn spelled(toks: Vec<Token>) -> Vec<Token> {
    let next: Vec<Tok> = toks.iter().skip(1).map(|t| t.tok.clone()).chain([Tok::Eof]).collect();
    let mut math = 0u8;
    let mut out = Vec::with_capacity(toks.len());
    for (t, after) in toks.into_iter().zip(next) {
        let called = after == Tok::Punct("(");
        // 2: the last token was `Math`; 1: it was the `.` after it.
        let of_math = math == 1;
        math = if math == 2 && t.tok == Tok::Punct(".") { 1 } else { 0 };
        let Tok::Name(n) = &t.tok else {
            out.push(t);
            continue;
        };
        let word = own_name(n, called, after == Tok::Punct("."), of_math).unwrap_or(n).to_string();
        if word == "Math" {
            math = 2;
        }
        out.push(Token { tok: Tok::Name(word), ..t });
    }
    out
}

/// The language's own name that `n` is, whatever its case.
fn own_name(n: &str, called: bool, dotted: bool, of_math: bool) -> Option<&'static str> {
    const MATH: [&str; 9] = ["PI", "E", "min", "max", "abs", "floor", "ceil", "round", "random"];
    const VALUES: [&str; 7] = ["this", "undefined", "NaN", "Infinity", "newline", "true", "false"];
    let find = |list: &[&'static str]| list.iter().copied().find(|k| k.eq_ignore_ascii_case(n));
    if of_math {
        return find(&MATH);
    }
    let props = PROPS.iter().map(|(k, ..)| *k).find(|k| k.eq_ignore_ascii_case(n));
    let always = props.or_else(|| find(&PATH_WORDS)).or_else(|| find(&UNSUPPORTED_PROPS)).or_else(|| find(&VALUES));
    let when_used = || if called || dotted { find(&UNSUPPORTED) } else { None };
    let when_called = || if called { find(&BUILTINS).or_else(|| find(&OUTSIDE)) } else { None };
    always.or_else(when_called).or_else(when_used)
}

/// Whether leaving `e` out leaves nothing undone: it calls nothing and changes nothing.
fn plain(e: &Expr) -> bool {
    match &e.kind {
        E::Num(_) | E::Str(_) | E::Bool(_) | E::Null | E::This | E::Name(_) => true,
        E::Unary("++" | "--", _) => false,
        E::Member(x, _) | E::Unary(_, x) => plain(x),
        E::Index(a, b) | E::Binary(_, a, b) => plain(a) && plain(b),
        E::Cond(a, b, c) => plain(a) && plain(b) && plain(c),
        _ => false,
    }
}

fn num(n: f64) -> X {
    X::lit(Value::Num(n))
}

fn bin(op: BinOp, a: X, b: X) -> X {
    X::Bin { op, a: Box::new(a), b: Box::new(b) }
}

/// A fraction as a percentage, to a ten-thousandth of a percent (so 0.55 is 55, not 55.00…01).
fn percent(x: X) -> X {
    bin(BinOp::Div, X::Math { f: MathFn::Round, args: vec![bin(BinOp::Mul, x, num(1e6))] }, num(1e4))
}

/// A property read. A rotation reads from -180 to 180, whatever it was set to.
fn read(at: Place, p: Prop, pc: bool) -> X {
    let get = X::Get { at, p };
    if pc {
        return percent(get);
    }
    if p != Prop::Rotation {
        return get;
    }
    let turns = X::Math { f: MathFn::Ceil, args: vec![bin(BinOp::Div, bin(BinOp::Sub, get.clone(), num(180.0)), num(360.0))] };
    bin(BinOp::Sub, get, bin(BinOp::Mul, turns, num(360.0)))
}

/// `x` as text.
fn text(x: X) -> X {
    bin(BinOp::Add, X::lit(Value::str("")), x)
}

/// What a function's (or the script's top level's) code knows.
#[derive(Default)]
struct Unit {
    /// The function's own variables, by slot.
    locals: BTreeMap<String, u16>,
    in_function: bool,
    loops: usize,
    /// The clips of the `with` blocks it is inside, innermost last.
    with: Vec<Place>,
}

struct Lower<'a> {
    /// The Flash Player the movie was published for, when it is known.
    player: Option<u8>,
    /// Its functions, by [`Lower::key`].
    funcs: BTreeMap<String, &'a Func>,
    /// Timeline variables the script writes.
    vars: BTreeMap<String, Pos>,
    /// Names it reads or calls (`true`) without a declaration of its own, first use each.
    uses: BTreeMap<(String, bool), Pos>,
    /// Variables of other timelines it reads, first use each, and those it sets.
    reads_of: BTreeMap<String, Pos>,
    sets_of: BTreeSet<String>,
    /// The frames it asks `ifFrameLoaded` about.
    loaded: Vec<Loaded>,
    /// Names it takes for instances.
    instances: BTreeMap<String, Pos>,
    problems: Vec<Problem>,
    notes: Vec<Problem>,
}

type O<T> = Option<T>;

/// An assignment's place: a slot the IR writes as it is, or a percentage.
struct Dest {
    to: LValue,
    read: X,
    percent: bool,
}

impl<'a> Lower<'a> {
    /// The name a variable or function goes by.
    fn key(&self, n: &str) -> String {
        key(self.player, n)
    }

    fn problem<T>(&mut self, pos: Pos, msg: impl Into<String>) -> O<T> {
        if self.problems.len() < MAX_PROBLEMS * 4 {
            self.problems.push(Problem::at(pos, msg));
        }
        None
    }

    /// A call that reaches outside the movie: ignored, unless its arguments do something the
    /// movie may depend on.
    fn outside(&mut self, pos: Pos, n: &str, args: &[Expr]) -> O<IS> {
        if !args.iter().all(plain) {
            return self.problem(pos, format!("`{n}` would be ignored, but what is between its brackets calls a function or changes a variable"));
        }
        if self.notes.len() < MAX_PROBLEMS * 4 {
            self.notes.push(Problem::at(pos, format!("`{n}` is ignored: a movie here can't open web pages or reach outside itself")));
        }
        None
    }

    /// The frame an `ifFrameLoaded` names, kept for the link check: which frames there are is the
    /// timeline's to say. One the script works out can't be checked before it runs.
    fn if_loaded(&mut self, pos: Pos, args: &[Expr], u: &Unit) {
        if u.with.last().is_some_and(|at| !at.path.is_this()) {
            let _: O<()> = self.problem(pos, "`ifFrameLoaded` inside `with` isn't supported yet");
            return;
        }
        let (scene, frame) = match args {
            [f] => (None, f),
            [Expr { kind: E::Str(s), .. }, f] => (Some(s.clone()), f),
            _ => {
                let _: O<()> = self.problem(pos, "`ifFrameLoaded` takes a scene by its name");
                return;
            }
        };
        let frame = match &frame.kind {
            E::Num(n) => FrameName::Number(*n),
            E::Str(l) => FrameName::Label(l.clone()),
            _ => {
                let _: O<()> = self.problem(pos, "`ifFrameLoaded` takes a frame number or a label here, not one the script works out");
                return;
            }
        };
        self.loaded.push(Loaded { scene, frame, pos });
    }

    // ----- statements ----------------------------------------------------------------------

    fn body(&mut self, list: &'a [Stmt], u: &mut Unit) -> Vec<IStmt> {
        let mut out = Vec::new();
        for s in list {
            self.stmt(s, u, &mut out);
        }
        out
    }

    fn stmt(&mut self, s: &'a Stmt, u: &mut Unit, out: &mut Vec<IStmt>) {
        let l = s.pos.line;
        let made = match &s.kind {
            S::Empty | S::Import => None,
            S::Function(_) if u.in_function => self.problem(s.pos, "functions declared inside functions aren't supported yet"),
            // Declared functions run where they are called.
            S::Function(_) => None,
            S::Block(b) => return out.extend(self.body(b, u)),
            S::Var(_, list) => {
                for d in list {
                    let n = self.key(&d.name);
                    if !u.in_function {
                        self.declare(&n, d.pos);
                    }
                    let Some(v) = d.init.as_ref().and_then(|x| self.expr(x, u)) else { continue };
                    let to = u.locals.get(&n).map_or_else(|| LValue::Var { n: n.clone() }, |i| LValue::Local { i: *i });
                    out.push(IStmt { l, s: IS::Do { x: X::Set { to, op: None, v: Box::new(v) } } });
                }
                None
            }
            S::If(c, a, b) => {
                let (c, a, b) = (self.expr(c, u), self.body(a, u), self.body(b, u));
                c.map(|c| IS::If { c, a, b })
            }
            S::For(init, c, next, body) => {
                if let Some(init) = init {
                    self.stmt(init, u, out);
                }
                let c = c.as_ref().and_then(|c| self.expr(c, u));
                let next = next.as_ref().and_then(|n| self.expr(n, u));
                Some(IS::Loop { c, body: self.loop_body(body, u), next, first: true })
            }
            S::While(c, body) | S::DoWhile(body, c) => {
                let c = self.expr(c, u);
                Some(IS::Loop { c, body: self.loop_body(body, u), next: None, first: matches!(s.kind, S::While(..)) })
            }
            S::Break | S::Continue if u.loops == 0 => self.problem(s.pos, "`break` and `continue` are only for loops here"),
            S::Break => Some(IS::Break),
            S::Continue => Some(IS::Continue),
            S::With(clip, body) => {
                if let Some(at) = self.place(clip, u) {
                    u.with.push(at);
                    out.extend(self.body(body, u));
                    u.with.pop();
                }
                None
            }
            S::IfLoaded(args, body) => {
                self.if_loaded(s.pos, args, u);
                return out.extend(self.body(body, u));
            }
            S::Other(w, _) => self.problem(s.pos, format!("`{w}` statements aren't supported yet")),
            S::Return(None) => Some(IS::Return { v: None }),
            S::Return(Some(e)) => self.expr(e, u).map(|v| IS::Return { v: Some(v) }),
            S::Expr(e) => return self.expr_stmt(e, u, out, l),
        };
        out.extend(made.map(|s| IStmt { l, s }));
    }

    fn loop_body(&mut self, body: &'a [Stmt], u: &mut Unit) -> Vec<IStmt> {
        u.loops += 1;
        let out = self.body(body, u);
        u.loops -= 1;
        out
    }

    fn expr_stmt(&mut self, e: &'a Expr, u: &mut Unit, out: &mut Vec<IStmt>, l: u32) {
        let made = match &e.kind {
            E::Comma(list) => {
                for x in list {
                    self.expr_stmt(x, u, out, l);
                }
                None
            }
            // A literal alone does nothing.
            E::Num(_) | E::Str(_) | E::Bool(_) | E::Null => None,
            E::Call(callee, args) => self.call_stmt(e.pos, callee, args, u),
            _ => self.expr(e, u).map(|x| IS::Do { x }),
        };
        out.extend(made.map(|s| IStmt { l, s }));
    }

    /// A call as a statement: timeline methods, `trace`, and any call with a value.
    fn call_stmt(&mut self, pos: Pos, callee: &'a Expr, args: &'a [Expr], u: &mut Unit) -> O<IS> {
        match &callee.kind {
            E::Name(n) if self.funcs.contains_key(&self.key(n)) => {}
            E::Name(n) if OUTSIDE.contains(&n.as_str()) => {
                return self.outside(pos, n, args);
            }
            E::Name(n) if n == "trace" => {
                let [a] = args else { return self.problem(pos, "`trace` takes one value") };
                return self.expr(a, u).map(|x| IS::Trace { args: vec![x] });
            }
            E::Name(n) if n == "stopAllSounds" => {
                return if args.is_empty() { Some(IS::StopSounds) } else { self.problem(pos, "`stopAllSounds()` takes no arguments") };
            }
            E::Name(n) => {
                if let Some(m) = Method::from_name(n) {
                    let at = u.with.last().cloned().unwrap_or_default();
                    return self.method(pos, at, m, args, u);
                }
            }
            E::Member(_, m) if OUTSIDE.contains(&m.as_str()) => {
                return self.outside(pos, m, args);
            }
            E::Member(o, n) => {
                if let Some(m) = Method::from_name(n) {
                    let at = self.place(o, u)?;
                    return self.method(pos, at, m, args, u);
                }
            }
            _ => {}
        }
        self.call(pos, callee, args, u).map(|x| IS::Do { x })
    }

    /// A timeline method on the clip at `at`. Scenes are the main timeline's, whatever the clip.
    fn method(&mut self, pos: Pos, at: Place, m: Method, args: &'a [Expr], u: &mut Unit) -> O<IS> {
        let n = m.name();
        if matches!(m, Method::NextScene | Method::PrevScene) && !at.path.is_this() {
            return self.problem(pos, format!("call `{n}()` in the main timeline's own script: scenes belong to the main timeline"));
        }
        let (scene, frame) = match (matches!(m, Method::GotoAndPlay | Method::GotoAndStop), args) {
            (false, []) => return Some(IS::Act { at, m, args: Vec::new() }),
            (false, _) => return self.problem(pos, format!("`{n}()` takes no arguments")),
            (true, [frame]) => (None, frame),
            (true, [scene, frame]) => (Some(scene), frame),
            (true, _) => return self.problem(pos, format!("`{n}` takes a frame, or a scene and a frame")),
        };
        // Frames and scenes written out are checked now; computed ones when they run.
        match &frame.kind {
            E::Num(f) if !(f.fract() == 0.0 && (1.0..=f64::from(MAX_FRAME) + 1.0).contains(f)) => return self.problem(frame.pos, format!("a frame number is a whole number from 1 to {}", u64::from(MAX_FRAME) + 1)),
            E::Str(s) if !label_ok(s) => return self.problem(frame.pos, format!("a frame label is 1 to {MAX_LABEL_CHARS} printable characters")),
            E::Bool(_) | E::Null => return self.problem(frame.pos, "the frame is a number or a label"),
            _ => {}
        }
        if let Some(s) = scene
            && !matches!(&s.kind, E::Str(t) if label_ok(t))
        {
            return self.problem(s.pos, "the scene is its name, as a string");
        }
        let mut out = vec![self.expr(frame, u)?];
        if let Some(s) = scene {
            out.push(self.expr(s, u)?);
        }
        Some(IS::Act { at, m, args: out })
    }

    // ----- functions -----------------------------------------------------------------------

    fn function(&mut self, name: &str, f: &'a Func) -> O<Arc<Function>> {
        let before = self.problems.len();
        let mut u = Unit { in_function: true, ..Unit::default() };
        for p in &f.params {
            if p.rest || p.default.is_some() {
                self.problem::<()>(p.pos, "ActionScript 1.0 and 2.0 parameters are plain names");
            }
            let slot = u.locals.len() as u16;
            if u.locals.insert(self.key(&p.name), slot).is_some() {
                self.problem::<()>(p.pos, format!("the parameter `{}` is named twice", p.name));
            }
        }
        let mut decls = Vec::new();
        collect_vars(&f.body, &mut decls);
        for d in decls {
            let (slot, n) = (u.locals.len(), self.key(&d.name));
            if slot >= 1024 && !u.locals.contains_key(&n) {
                return self.problem(d.pos, "a function has at most 1024 variables");
            }
            u.locals.entry(n).or_insert(slot as u16);
        }
        let body = self.body(&f.body, &mut u);
        if self.problems.len() > before {
            return None;
        }
        // A call may leave any argument out; it is undefined.
        let params = f.params.iter().map(|_| Param { t: Ty::Any, d: Some(Value::Undefined), ev: false }).collect();
        Some(Arc::new(Function { name: name.to_string(), line: f.pos.line, params, locals: vec![Ty::Any; u.locals.len()], ret: Some(Ty::Any), body, inner: Vec::new() }))
    }

    // ----- names and places ----------------------------------------------------------------

    fn declare(&mut self, n: &str, pos: Pos) {
        self.vars.entry(n.to_string()).or_insert(pos);
    }

    /// The clip a script names; `None` after reporting why it isn't one.
    fn place(&mut self, e: &Expr, u: &Unit) -> O<Place> {
        let (from, name) = match &e.kind {
            E::This => return Some(Place::this()),
            E::Name(n) if u.locals.contains_key(&self.key(n)) => return self.problem(e.pos, format!("`{n}` is a variable, not an instance")),
            E::Name(n) if UNSUPPORTED.contains(&n.as_str()) => return self.problem(e.pos, format!("`{n}` isn't supported yet")),
            E::Name(n) => {
                if u.with.is_empty() && !PATH_WORDS.contains(&n.as_str()) {
                    self.instances.entry(n.clone()).or_insert(e.pos);
                }
                (u.with.last().cloned().unwrap_or_default(), n)
            }
            E::Member(o, m) => (self.place(o, u)?, m),
            E::Index(..) | E::Call(..) => return self.problem(e.pos, "instances named by a computed name aren't supported"),
            _ => return self.problem(e.pos, "this isn't an instance (a path such as `hero.arm`, `_parent` or `_root`)"),
        };
        self.child(e.pos, &from, name)
    }

    /// `name` seen from the clip at `from`.
    fn child(&mut self, pos: Pos, from: &Place, name: &str) -> O<Place> {
        let path = from.path.0.as_str();
        let to = match name {
            "_root" | "_level0" => "root".to_string(),
            "_parent" => match path.rsplit_once('.') {
                _ if path == "root" => return self.problem(pos, "the main timeline has no `_parent`"),
                _ if path.is_empty() => "parent".to_string(),
                // A named clip's parent is where it was named from.
                Some((head, last)) if last != "parent" => head.to_string(),
                None if path != "parent" => String::new(),
                _ => format!("{path}.parent"),
            },
            n if !valid_instance_name(n) || property(n).is_some() || UNSUPPORTED_PROPS.contains(&n) || n.starts_with("_level") => return self.problem(pos, format!("`{n}` isn't an instance name AniCraft can address (1-64 letters, digits, `_` or `$`)")),
            n if path.is_empty() => n.to_string(),
            n => format!("{path}.{n}"),
        };
        let at = Place { base: from.base, path: Target::new(to) };
        match at.path.segments() {
            Ok(_) => Some(at),
            Err(m) => self.problem(pos, m),
        }
    }

    fn is_instance(e: &Expr) -> bool {
        match &e.kind {
            E::This => true,
            E::Name(n) | E::Member(_, n) => PATH_WORDS.contains(&n.as_str()),
            _ => false,
        }
    }

    /// A name that isn't one of the script's own: `true` after reporting it.
    fn refused(&mut self, pos: Pos, n: &str) -> bool {
        let same = |k: &&str| *k != n && k.eq_ignore_ascii_case(n);
        let known = BUILTINS.iter().chain(&PATH_WORDS).chain(&UNSUPPORTED).chain(&UNSUPPORTED_PROPS).copied().chain(PROPS.iter().map(|(k, ..)| *k));
        let why = if UNSUPPORTED.contains(&n) || UNSUPPORTED_PROPS.contains(&n) || n.starts_with("_level") {
            format!("`{n}` isn't supported yet")
        } else if BUILTINS.contains(&n) || PATH_WORDS.contains(&n) {
            format!("`{n}` isn't a variable")
        } else if let Some(k) = known.into_iter().find(same) {
            format!("`{n}` is written `{k}`: Flash Player 7 and later tell upper and lower case apart")
        } else {
            return false;
        };
        self.problem::<()>(pos, why);
        true
    }

    /// A variable of the timeline, once its name is known to be one.
    fn variable(&mut self, pos: Pos, n: &str, u: &Unit) -> O<()> {
        if self.refused(pos, n) {
            return None;
        }
        if self.funcs.contains_key(&self.key(n)) {
            return self.problem(pos, format!("`{n}` is a function; call it, as in `{n}()`"));
        }
        if !u.with.is_empty() {
            return self.problem(pos, format!("`{n}` inside `with` could be the clip's variable or the timeline's; name it outside the `with`, or as `this.{n}`"));
        }
        Some(())
    }

    /// Where an assignment writes, and how it reads back.
    fn dest(&mut self, e: &Expr, u: &Unit) -> O<Dest> {
        let (at, n) = match &e.kind {
            E::Name(n) => {
                if let Some(i) = u.locals.get(&self.key(n)) {
                    return Some(Dest { to: LValue::Local { i: *i }, read: X::Local { i: *i }, percent: false });
                }
                if property(n).is_none() {
                    self.variable(e.pos, n, u)?;
                    return Some(self.own(e.pos, n));
                }
                (u.with.last().cloned().unwrap_or_default(), n)
            }
            E::Member(o, n) if matches!(o.kind, E::This) && property(n).is_none() => {
                self.variable(e.pos, n, &Unit::default())?;
                return Some(self.own(e.pos, n));
            }
            E::Member(o, n) => (self.place(o, u)?, n),
            _ => return self.problem(e.pos, "only variables and properties can be assigned to"),
        };
        let Some((p, percent)) = property(n) else {
            if self.is_own(&at, u) {
                self.variable(e.pos, n, &Unit::default())?;
                return Some(self.own(e.pos, n));
            }
            let n = self.outer(e.pos, n)?;
            self.sets_of.insert(n.clone());
            return Some(Dest { to: LValue::VarOf { at: at.clone(), n: n.clone() }, read: X::VarOf { at, n }, percent: false });
        };
        let Some(to) = p.settable() else { return self.problem(e.pos, format!("`{n}` can only be read")) };
        Some(Dest { to: LValue::Prop { at: at.clone(), p: to }, read: read(at, p, false), percent })
    }

    /// Whether `at` is the script's own timeline.
    fn is_own(&self, at: &Place, u: &Unit) -> bool {
        u.with.is_empty() && *at == Place::this()
    }

    /// The name a variable of another clip goes by, once it is known to be one.
    fn outer(&mut self, pos: Pos, n: &str) -> O<String> {
        if self.refused(pos, n) {
            return None;
        }
        let member = MEMBERS.iter().any(|m| m.eq_ignore_ascii_case(n)) || n.strip_prefix("on").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_uppercase()));
        if member && self.player.is_none_or(|p| p >= MEMBERS_SINCE) {
            return self.problem(pos, format!("`{n}` of a clip or text field isn't supported yet"));
        }
        Some(self.key(n))
    }

    /// The timeline's own variable `n`, which this assignment makes.
    fn own(&mut self, pos: Pos, n: &str) -> Dest {
        let n = self.key(n);
        self.declare(&n, pos);
        Dest { to: LValue::Var { n: n.clone() }, read: X::Var { n }, percent: false }
    }

    /// `d = v` or `d op= v`, as the older units have it.
    fn set(d: Dest, op: Option<BinOp>, v: X) -> X {
        if !d.percent {
            return X::Set { to: d.to, op, v: Box::new(v) };
        }
        let v = match op {
            Some(op) => bin(op, percent(d.read), v),
            None => v,
        };
        percent(X::Set { to: d.to, op: None, v: Box::new(bin(BinOp::Div, v, num(100.0))) })
    }

    // ----- expressions ---------------------------------------------------------------------

    fn expr(&mut self, e: &'a Expr, u: &mut Unit) -> O<X> {
        match &e.kind {
            E::Num(n) => Some(num(*n)),
            E::Str(s) if ir::text_len(s) > run::MAX_TEXT => self.problem(e.pos, "this text is too long"),
            E::Str(s) => Some(X::lit(Value::str(s))),
            E::Bool(b) => Some(X::lit(Value::Bool(*b))),
            E::Null => Some(X::lit(Value::Null)),
            E::Name(n) => self.name(e.pos, n, u),
            E::Member(o, m) => self.member(e.pos, o, m, u),
            E::Unary(op @ ("++" | "--"), x) | E::Postfix(op, x) => {
                let (d, by) = (self.dest(x, u)?, if *op == "++" { 1.0 } else { -1.0 });
                let post = matches!(e.kind, E::Postfix(..));
                if !d.percent {
                    return Some(X::Step { to: d.to, d: if by > 0.0 { 1 } else { -1 }, post });
                }
                let new = Self::set(d, Some(BinOp::Sub), num(-by));
                Some(if post { bin(BinOp::Sub, new, num(by)) } else { new })
            }
            E::Unary(op, x) => {
                let op = match *op {
                    "-" => UnOp::Neg,
                    "+" => UnOp::Plus,
                    "!" => UnOp::Not,
                    other => return self.problem(e.pos, format!("`{other}` isn't supported yet")),
                };
                Some(X::Un { op, x: Box::new(self.expr(x, u)?) })
            }
            E::Binary("==" | "!=" | "===" | "!==", a, b) if Self::is_instance(a) || Self::is_instance(b) => {
                let (pa, pb) = (self.place(a, u), self.place(b, u));
                Some(X::Same { a: pa?, b: pb?, ne: matches!(e.kind, E::Binary("!=" | "!==", ..)) })
            }
            E::Binary(op, a, b) => {
                let (a, b) = (self.expr(a, u), self.expr(b, u));
                self.binary(e.pos, op, a?, b?)
            }
            E::Assign(op, lhs, rhs) => {
                let op = match *op {
                    "=" => None,
                    o => match BinOp::from_token(o.trim_end_matches('=')) {
                        Some(b @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod)) => Some(b),
                        _ => return self.problem(e.pos, format!("`{o}` isn't supported yet (`=`, `+=`, `-=`, `*=`, `/=` and `%=` are)")),
                    },
                };
                let (d, v) = (self.dest(lhs, u), self.expr(rhs, u));
                Some(Self::set(d?, op, v?))
            }
            E::Cond(c, a, b) => {
                let (c, a, b) = (self.expr(c, u), self.expr(a, u), self.expr(b, u));
                Some(X::Cond { c: Box::new(c?), a: Box::new(a?), b: Box::new(b?) })
            }
            E::Call(callee, args) => self.call(e.pos, callee, args, u),
            E::Comma(_) => self.problem(e.pos, "`,` between expressions isn't supported here"),
            E::This => self.problem(e.pos, "`this` is the timeline; read a property of it, as in `this._currentframe`"),
            E::Function(_) => self.problem(e.pos, "functions written in place aren't supported yet"),
            E::Array(_) => self.problem(e.pos, "arrays aren't supported yet"),
            E::Object(_) => self.problem(e.pos, "objects (`{…}`) aren't supported yet"),
            E::New(..) => self.problem(e.pos, "`new` isn't supported yet"),
            E::Index(..) => self.problem(e.pos, "`[…]` access isn't supported yet"),
        }
    }

    /// An operator on two values. The word comparisons compare text, whatever the values.
    fn binary(&mut self, pos: Pos, op: &str, a: X, b: X) -> O<X> {
        let word = match op {
            "&&" => return Some(X::And { a: Box::new(a), b: Box::new(b) }),
            "||" => return Some(X::Or { a: Box::new(a), b: Box::new(b) }),
            "add" => return Some(bin(BinOp::Add, text(a), b)),
            "eq" => BinOp::Eq,
            "ne" => BinOp::Ne,
            "lt" => BinOp::Lt,
            "gt" => BinOp::Gt,
            "le" => BinOp::Le,
            "ge" => BinOp::Ge,
            _ => {
                return match BinOp::from_token(op) {
                    Some(op) => Some(bin(op, a, b)),
                    None => self.problem(pos, format!("the `{op}` operator isn't supported yet")),
                };
            }
        };
        Some(bin(word, text(a), text(b)))
    }

    /// A bare name as a value.
    fn name(&mut self, pos: Pos, n: &str, u: &Unit) -> O<X> {
        if let Some(i) = u.locals.get(&self.key(n)) {
            return Some(X::Local { i: *i });
        }
        match n {
            "undefined" => return Some(X::lit(Value::Undefined)),
            "NaN" => return Some(num(f64::NAN)),
            "Infinity" => return Some(num(f64::INFINITY)),
            "newline" => return Some(X::lit(Value::str("\r"))),
            _ => {}
        }
        if let Some((p, pc)) = property(n) {
            return Some(read(u.with.last().cloned().unwrap_or_default(), p, pc));
        }
        self.variable(pos, n, u)?;
        Some(self.own_read(pos, n))
    }

    /// The timeline's own variable `n` as a value.
    fn own_read(&mut self, pos: Pos, n: &str) -> X {
        let n = self.key(n);
        self.uses.entry((n.clone(), false)).or_insert(pos);
        X::Var { n }
    }

    /// `o.m` as a value: a property, a constant of `Math`, or this timeline's own variable.
    fn member(&mut self, pos: Pos, o: &Expr, m: &str, u: &Unit) -> O<X> {
        if matches!(&o.kind, E::Name(c) if c == "Math") {
            return match m {
                "PI" => Some(num(std::f64::consts::PI)),
                "E" => Some(num(std::f64::consts::E)),
                _ => self.problem(pos, format!("`Math.{m}` isn't supported yet")),
            };
        }
        if let Some((p, pc)) = property(m) {
            return Some(read(self.place(o, u)?, p, pc));
        }
        let at = self.place(o, u)?;
        if matches!(o.kind, E::This) || self.is_own(&at, u) {
            self.variable(pos, m, &Unit::default())?;
            return Some(self.own_read(pos, m));
        }
        let n = self.outer(pos, m)?;
        self.reads_of.entry(n.clone()).or_insert(pos);
        Some(X::VarOf { at, n })
    }

    /// A call with a value: the timeline's functions, `Math`, `random` and conversions.
    fn call(&mut self, pos: Pos, callee: &'a Expr, args: &'a [Expr], u: &mut Unit) -> O<X> {
        let n = match &callee.kind {
            E::Member(o, m) if matches!(&o.kind, E::Name(c) if c == "Math") => {
                let Some(f) = MathFn::from_name(m) else { return self.problem(pos, format!("`Math.{m}` isn't supported yet (min, max, abs, floor, ceil, round and random are)")) };
                if let Some(n) = f.arity().filter(|n| *n != args.len()) {
                    return self.problem(pos, format!("`Math.{m}` takes {n} argument{}", if n == 1 { "" } else { "s" }));
                }
                return Some(X::Math { f, args: self.args(args, u)? });
            }
            E::Member(o, m) if BYTES.contains(&m.as_str()) => {
                self.place(o, u)?;
                return self.bytes(pos, m, args);
            }
            E::Name(n) if BYTES.contains(&n.as_str()) => return self.bytes(pos, n, args),
            E::Member(o, m) if matches!(o.kind, E::This) => m.as_str(),
            E::Member(_, m) => return self.problem(pos, format!("calling `{m}` isn't supported (timeline methods such as `play()` and `gotoAndStop()` are)")),
            E::Name(n) => n.as_str(),
            _ => return self.problem(pos, "only named functions and methods can be called"),
        };
        let own = self.key(n);
        if let Some(f) = self.funcs.get(&own).copied() {
            if args.len() > f.params.len() {
                return self.problem(pos, format!("`{n}` takes {} argument{}, not {}", f.params.len(), if f.params.len() == 1 { "" } else { "s" }, args.len()));
            }
            return Some(X::Call { f: own, args: self.args(args, u)? });
        }
        if let "random" | "int" | "Number" | "String" | "Boolean" = n {
            let [a] = args else { return self.problem(pos, format!("`{n}(…)` takes one value")) };
            let x = self.expr(a, u)?;
            let cast = |t, x| X::Cast { t, x: Box::new(x) };
            return Some(match n {
                // A whole number from 0 up to, not including, the one given.
                "random" => X::Math { f: MathFn::Floor, args: vec![bin(BinOp::Mul, X::Math { f: MathFn::Random, args: Vec::new() }, x)] },
                "int" => X::Math { f: MathFn::Trunc, args: vec![x] },
                "Number" => cast(Ty::Number, x),
                "String" => text(x),
                _ => cast(Ty::Boolean, x),
            });
        }
        if BUILTINS.contains(&n) {
            return self.problem(pos, format!("`{n}()` gives no value; call it as a statement"));
        }
        if self.refused(pos, n) {
            return None;
        }
        if u.locals.contains_key(&own) {
            return self.problem(pos, format!("`{n}` is a variable, not a function"));
        }
        if !u.with.is_empty() {
            return self.problem(pos, format!("`{n}()` inside `with` could be the clip's function or the timeline's; call it outside the `with`"));
        }
        self.uses.entry((own.clone(), true)).or_insert(pos);
        Some(X::Call { f: own, args: self.args(args, u)? })
    }

    /// `getBytesLoaded()` and `getBytesTotal()`: a movie that is wholly loaded.
    fn bytes(&mut self, pos: Pos, n: &str, args: &[Expr]) -> O<X> {
        if args.is_empty() { Some(num(MOVIE_BYTES)) } else { self.problem(pos, format!("`{n}()` takes no arguments")) }
    }

    fn args(&mut self, args: &'a [Expr], u: &mut Unit) -> O<Vec<X>> {
        // Every argument is read, so each problem is reported.
        let all: Vec<O<X>> = args.iter().map(|a| self.expr(a, u)).collect();
        all.into_iter().collect()
    }

    // ----- the whole script ----------------------------------------------------------------

    /// Problems that need every name the script uses.
    fn check_names(&mut self) {
        let clash: Vec<(String, Pos)> = self.instances.iter().filter(|(n, _)| self.vars.contains_key(&self.key(n))).map(|(n, p)| (n.clone(), *p)).collect();
        for (n, pos) in clash {
            self.problem::<()>(pos, format!("`{n}` is a variable, not an instance"));
        }
        for (n, pos) in self.vars.clone() {
            if self.funcs.contains_key(&n) || PATH_WORDS.contains(&n.as_str()) || property(&n).is_some() {
                self.problem::<()>(pos, format!("`{n}` is already a name of the timeline; choose another name for the variable"));
            }
        }
        if self.player.is_some() {
            return;
        }
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut differ = Vec::new();
        let used = self.uses.iter().map(|((n, _), p)| (n.clone(), *p));
        let funcs = self.funcs.iter().map(|(n, f)| (n.clone(), f.pos));
        for (n, pos) in self.vars.clone().into_iter().chain(funcs).chain(used) {
            let first = seen.entry(n.to_lowercase()).or_insert_with(|| n.clone());
            if *first != n {
                differ.push((pos, format!("`{n}` and `{first}` differ only in upper and lower case: older players take them for one name")));
            }
        }
        for (pos, m) in differ {
            self.problem::<()>(pos, m);
        }
    }
}

/// The name a variable or function goes by: up to Flash Player 6, whatever its case.
fn key(player: Option<u8>, n: &str) -> String {
    if super::rules(player) == Rules::Flash6 { n.to_lowercase() } else { n.to_string() }
}

/// The script's functions by name (also those in plain blocks).
fn functions<'a>(list: &'a [Stmt], player: Option<u8>, funcs: &mut BTreeMap<String, &'a Func>, problems: &mut Vec<Problem>) {
    for s in list {
        match &s.kind {
            S::Function(f) => {
                let Some(n) = f.name.as_deref() else { continue };
                if BUILTINS.contains(&n) || UNSUPPORTED.contains(&n) || PATH_WORDS.contains(&n) || property(n).is_some() {
                    problems.push(Problem::at(s.pos, format!("a function named `{n}` would hide ActionScript's own `{n}`")));
                } else if funcs.insert(key(player, n), f).is_some() {
                    problems.push(Problem::at(s.pos, format!("`{n}` is declared twice")));
                }
            }
            S::Block(b) | S::IfLoaded(_, b) => functions(b, player, funcs, problems),
            _ => {}
        }
    }
}

fn tidy(mut v: Vec<Problem>) -> Vec<Problem> {
    v.sort();
    v.dedup();
    v.truncate(MAX_PROBLEMS);
    v
}

pub(super) fn lower(prog: &[Stmt], player: Option<u8>) -> Result<Compiled, Vec<Problem>> {
    let (mut funcs, mut problems) = (BTreeMap::new(), Vec::new());
    functions(prog, player, &mut funcs, &mut problems);
    let mut l = Lower { player, reads_of: BTreeMap::new(), sets_of: BTreeSet::new(), loaded: Vec::new(), funcs, vars: BTreeMap::new(), uses: BTreeMap::new(), instances: BTreeMap::new(), problems, notes: Vec::new() };
    let listed: Vec<(String, &Func)> = l.funcs.iter().map(|(n, f)| (n.clone(), *f)).collect();
    let functions: Vec<Arc<Function>> = listed.into_iter().filter_map(|(n, f)| l.function(&n, f)).collect();
    let body = l.body(prog, &mut Unit::default());
    l.check_names();
    if !l.problems.is_empty() {
        return Err(tidy(l.problems));
    }
    let steps = count(&body) + functions.iter().map(|f| count(&f.body)).sum::<usize>();
    let reads_of = l.reads_of.iter().map(|(n, p)| Free { name: n.clone(), line: p.line, column: p.column, call: false }).collect();
    let free = l.uses.iter().filter(|((n, call), _)| *call || !l.vars.contains_key(n)).map(|((n, call), p)| Free { name: n.clone(), line: p.line, column: p.column, call: *call }).collect();
    let vars = l.vars.into_keys().map(|n| (n, Ty::Any)).collect();
    Ok(Compiled { body, inner: Vec::new(), functions, vars, free, notes: tidy(l.notes), steps, rules: super::rules(player), reads_of, sets_of: l.sets_of.into_iter().collect(), loaded: l.loaded })
}
