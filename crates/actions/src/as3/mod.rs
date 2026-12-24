//! The ActionScript 3.0 subset (ADR 0013 tiers 2 and 2.5): a hand-written lexer and
//! recursive-descent parser, a lowering to a small typed script IR ([`ir`]), and the evaluator
//! that runs it ([`run`]) over the player.
//!
//! What runs is what Animate frame scripts do: timeline control (`stop()`, `play()`,
//! `gotoAndPlay`/`gotoAndStop` by frame or label and scene, `nextFrame()` … on this timeline or
//! on instance-name paths); **typed variables** (`var n:int = 0;` as Number, int, uint, Boolean,
//! String or untyped), kept per timeline instance across its frame scripts as ActionScript 3.0
//! timelines keep them; **expressions** (arithmetic, comparison, logic, joining text,
//! `Math.min/max/abs/floor/ceil/round/random`, `int(…)` and the other casts); `if`/`else`,
//! `for`, `while` and `do` loops; **reading properties** of named instances and of the
//! timeline (`x`, `y`, `alpha`, `visible`, `rotation`, `scaleX/Y`, `currentFrame`,
//! `totalFrames`, `currentLabel`, `mouseX/Y`, `name`); setting the instance ones; functions
//! with parameters and results, called from any frame script of the same timeline; listeners
//! (`addEventListener` and `removeEventListener`) for mouse events on buttons and movie clips,
//! `Event.ENTER_FRAME`, and `KeyboardEvent.KEY_DOWN`/`KEY_UP` on the stage with `e.keyCode`;
//! `e.target` and `e.currentTarget`; and `trace`.
//!
//! Anything else is a [`Problem`] with its line and column, and the script doesn't run at all.
//! Calls that would reach outside the movie (`navigateToURL`, `fscommand`, `ExternalInterface`)
//! are ignored and listed as notes. A compiled script names the variables and functions it
//! uses from other frames ([`Compiled::free`]); the timeline must declare them
//! ([`Decls::problems`]) or the script doesn't run either.
//!
//! Learned from the ECMAScript 3rd edition standard (ECMA-262) and Adobe's public ActionScript
//! 3.0 language reference; no Adobe code. Everything is bounded: source length, token count,
//! nesting depth, listeners and problems here; fuel, call depth and text length when it runs.

pub mod ir;
pub(crate) mod lex;
pub(crate) mod lower;
pub(crate) mod parse;
pub mod run;

use ir::{Function, Ty};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Longest script that runs, in bytes (far more than frame scripts written by hand).
pub const MAX_RUN_BYTES: usize = 256 * 1024;
/// Most tokens in a script that runs.
pub const MAX_TOKENS: usize = 65_536;
/// Deepest nesting of statements and expressions.
pub const MAX_DEPTH: usize = 64;
/// Most listeners one script adds.
pub const MAX_LISTENERS: usize = 64;
/// Most problems reported for one script.
pub const MAX_PROBLEMS: usize = 32;

/// A place in the script: 1-based line and column (in characters; a tab is one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Pos {
    pub line: u32,
    pub column: u32,
}

/// Why a script doesn't run (or, as a note, what in it is ignored). `line` and `column` are 0
/// when it is about the whole script.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Problem {
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl Problem {
    pub fn at(pos: Pos, message: impl Into<String>) -> Problem {
        Problem { line: pos.line, column: pos.column, message: message.into() }
    }
    pub fn whole(message: impl Into<String>) -> Problem {
        Problem { line: 0, column: 0, message: message.into() }
    }
    pub fn pos(&self) -> Option<Pos> {
        (self.line > 0).then_some(Pos { line: self.line, column: self.column })
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 { write!(f, "line {}, column {}: {}", self.line, self.column, self.message) } else { f.write_str(&self.message) }
    }
}

/// A name a script uses that it doesn't declare: a variable or function of another frame
/// script of the same timeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Free {
    pub name: String,
    pub line: u32,
    pub column: u32,
    /// Called (a function), or read and written (a variable).
    pub call: bool,
}

/// A script that runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Compiled {
    /// The top-level statements, in order.
    pub body: Vec<ir::Stmt>,
    /// Functions written in place at the top level (listeners).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inner: Vec<Arc<Function>>,
    /// The functions it declares (the timeline's, callable from its other frames).
    pub functions: Vec<Arc<Function>>,
    /// The variables it declares (the timeline's), with their types.
    pub vars: Vec<(String, Ty)>,
    /// Names it uses from other frames of the timeline.
    pub free: Vec<Free>,
    /// Calls that are ignored (they would reach outside the movie, or do nothing here).
    pub notes: Vec<Problem>,
    /// Statements it holds, functions included (for "runs, N steps").
    pub steps: usize,
    /// Whose rules it runs by.
    #[serde(default, skip_serializing_if = "ir::Rules::is_as3")]
    pub rules: ir::Rules,
    /// Variables of other timelines it reads (`_root.score`), and the names of those it sets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads_of: Vec<Free>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets_of: Vec<String>,
    /// The frames it asks `ifFrameLoaded` about. Only the link check needs them.
    #[serde(skip)]
    pub loaded: Vec<Loaded>,
}

/// A frame `ifFrameLoaded` names. Its block runs when the script's timeline or the main one has the
/// frame, as the whole movie is there from the start; what a missing one gives isn't in the
/// reference.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub scene: Option<String>,
    pub frame: FrameName,
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FrameName {
    /// Counting from 1.
    Number(f64),
    Label(String),
}

/// What `ifFrameLoaded` can find in one scene, or on a movie clip's timeline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneFrames {
    pub name: String,
    pub frames: u32,
    pub labels: BTreeSet<String>,
}

impl Loaded {
    /// Whether a timeline of these scenes has the frame.
    fn is_in(&self, scenes: &[SceneFrames]) -> bool {
        let mut named = scenes.iter().filter(|s| self.scene.as_ref().is_none_or(|n| *n == s.name));
        match &self.frame {
            FrameName::Label(l) => named.any(|s| s.labels.contains(l)),
            FrameName::Number(n) => n.fract() == 0.0 && *n >= 1.0 && *n <= named.map(|s| f64::from(s.frames)).sum(),
        }
    }

    /// Why the script can't tell whether the frame is loaded, in a movie where it may be on any of
    /// these timelines.
    fn problem(&self, timelines: &[Vec<SceneFrames>]) -> Option<Problem> {
        if timelines.iter().any(|t| self.is_in(t)) {
            return None;
        }
        let message = match (&self.scene, &self.frame) {
            (Some(n), _) if !timelines.iter().flatten().any(|s| s.name == *n) => format!("`ifFrameLoaded` asks for scene “{n}”, which isn't there"),
            (_, FrameName::Number(n)) => format!("`ifFrameLoaded` asks for frame {n}, which isn't there"),
            (_, FrameName::Label(l)) => format!("`ifFrameLoaded` asks for label “{l}”, which isn't there"),
        };
        Some(Problem::at(self.pos, message))
    }
}

/// A timeline's declarations: every function and variable its frame scripts declare (the
/// first one of a name, in frame order, top layer first), as ActionScript 3.0 makes them
/// members of the timeline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decls {
    pub functions: BTreeMap<String, Arc<Function>>,
    pub vars: BTreeMap<String, Ty>,
    /// Every variable some script of the movie sets, when a script here needs to know
    /// ([`Decls::with_movie`]).
    pub movie: Option<Arc<MovieVars>>,
    /// This timeline's frames and the main one's, when a script here asks whether a frame is loaded.
    pub timelines: Option<Vec<Vec<SceneFrames>>>,
}

/// The variables the movie's ActionScript 1.0 and 2.0 scripts set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MovieVars {
    /// On any timeline.
    pub all: BTreeSet<String>,
    /// From another timeline (`_root.score = 1`), so on one that may not set them itself.
    pub from_outside: BTreeSet<String>,
    /// The functions its timelines have.
    pub functions: BTreeSet<String>,
}

impl MovieVars {
    pub fn build<'a>(scripts: impl IntoIterator<Item = &'a Compiled>) -> MovieVars {
        let mut m = MovieVars::default();
        for c in scripts.into_iter().filter(|c| !c.rules.is_as3()) {
            m.all.extend(c.vars.iter().map(|(n, _)| n.clone()));
            m.all.extend(c.sets_of.iter().cloned());
            m.from_outside.extend(c.sets_of.iter().cloned());
            m.functions.extend(c.functions.iter().map(|f| f.name.clone()));
        }
        m
    }

    /// Adds a button's script: it sets the variables of whichever timeline the button is on.
    pub fn add_handler(&mut self, c: &Compiled) {
        let names = || c.vars.iter().map(|(n, _)| n).chain(&c.sets_of).cloned();
        self.all.extend(names());
        self.from_outside.extend(names());
    }

    /// Why a button's script doesn't run in this movie: it reads or calls a name that nothing in
    /// the movie sets or declares. (Which timeline the button is on isn't asked: a symbol that
    /// holds it can be on several.)
    pub fn handler_problems(&self, c: &Compiled) -> Vec<Problem> {
        let at = |f: &Free, m: String| Problem::at(Pos { line: f.line, column: f.column }, m);
        let mut out: Vec<Problem> = c.functions.iter().map(|f| Problem::at(Pos { line: f.line, column: 1 }, "a function declared in a button's script isn't supported yet")).collect();
        for f in &c.free {
            if f.call && !self.functions.contains(&f.name) {
                out.push(at(f, format!("`{}` isn't a function of any frame script of the movie", f.name)));
            } else if !f.call && !self.all.contains(&f.name) {
                out.push(at(f, format!("`{}` is read, but nothing in the movie sets it", f.name)));
            }
        }
        out.extend(c.loaded.iter().map(|l| Problem::at(l.pos, "`ifFrameLoaded` in a button's script isn't supported yet")));
        out.extend(c.reads_of.iter().filter(|f| !self.all.contains(&f.name)).map(|f| at(f, format!("`{}` of another clip is read, but nothing in the movie sets it", f.name))));
        out.truncate(MAX_PROBLEMS);
        out
    }
}

impl Decls {
    /// Whether `c` names a variable these declarations don't settle: the movie's other
    /// timelines may.
    pub fn asks_movie(&self, c: &Compiled) -> bool {
        !c.rules.is_as3() && (!c.reads_of.is_empty() || c.free.iter().any(|f| !f.call && !self.vars.contains_key(&f.name)))
    }

    /// With the whole movie's variables: those set from other timelines are this one's too.
    pub fn with_movie(mut self, movie: Arc<MovieVars>) -> Decls {
        for n in &movie.from_outside {
            self.vars.entry(n.clone()).or_insert(Ty::Any);
        }
        self.movie = Some(movie);
        self
    }

    /// From the timeline's compiled scripts, in frame order (top layer first within a frame).
    pub fn build<'a>(scripts: impl IntoIterator<Item = &'a Compiled>) -> Decls {
        let mut d = Decls::default();
        for c in scripts {
            for f in &c.functions {
                d.functions.entry(f.name.clone()).or_insert_with(|| f.clone());
            }
            for (n, t) in &c.vars {
                d.vars.entry(n.clone()).or_insert(*t);
            }
        }
        d
    }

    /// Why `c` can't run on a timeline with these declarations: a name from another frame that
    /// the timeline doesn't declare, or a declaration another frame already makes differently.
    pub fn problems(&self, c: &Compiled) -> Vec<Problem> {
        let mut out = Vec::new();
        for f in &c.free {
            let pos = Pos { line: f.line, column: f.column };
            let known = if f.call { self.functions.contains_key(&f.name) } else { self.vars.contains_key(&f.name) };
            if !known {
                let msg = match (f.call, self.functions.contains_key(&f.name) || self.vars.contains_key(&f.name)) {
                    (true, true) => format!("`{}` is a variable, not a function", f.name),
                    (false, true) => format!("`{}` is a function; call it, as in `{}()`", f.name, f.name),
                    (true, false) => format!("`{}` isn't a function of this timeline (declare it in one of its frame scripts)", f.name),
                    (false, false) if !c.rules.is_as3() => format!("`{}` is read, but no script of this timeline sets it", f.name),
                    (false, false) => format!("`{}` isn't a variable of this timeline (declare it with `var` in one of its frame scripts)", f.name),
                };
                out.push(Problem::at(pos, msg));
            }
        }
        if let Some(m) = &self.movie {
            let unset = c.reads_of.iter().filter(|f| !m.all.contains(&f.name));
            out.extend(unset.map(|f| Problem::at(Pos { line: f.line, column: f.column }, format!("`{}` of another clip is read, but no frame script of the movie sets it", f.name))));
        }
        if let Some(timelines) = &self.timelines {
            out.extend(c.loaded.iter().filter_map(|l| l.problem(timelines)));
        }
        for f in &c.functions {
            if self.functions.get(&f.name).is_some_and(|g| !Arc::ptr_eq(f, g) && **f != **g) {
                out.push(Problem::at(Pos { line: f.line, column: 1 }, format!("`{}` is also declared on another frame of this timeline", f.name)));
            }
        }
        for (n, t) in &c.vars {
            if self.vars.get(n).is_some_and(|u| u != t) {
                out.push(Problem::whole(format!("`{n}` is declared with another type on another frame of this timeline")));
            }
        }
        out.truncate(MAX_PROBLEMS);
        out
    }
}

/// Compiles ActionScript 3.0 source to the script IR, or says why it doesn't run (the problems
/// sorted by position, at most [`MAX_PROBLEMS`]).
pub fn compile(src: &str) -> Result<Compiled, Vec<Problem>> {
    if src.len() > MAX_RUN_BYTES {
        return Err(vec![Problem::whole(format!("the script is longer than {} KiB, the most that runs", MAX_RUN_BYTES / 1024))]);
    }
    let toks = lex::tokens(src).map_err(|p| vec![p])?;
    let prog = parse::parse(&toks).map_err(|p| vec![p])?;
    lower::lower(&prog)
}

#[cfg(test)]
pub(crate) mod tests;
