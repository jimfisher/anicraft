//! ActionScript 1.0 and 2.0 (ADR 0148): the language of frame and button scripts up to
//! Flash 8. It shares ActionScript 3.0's lexer, parser and script IR ([`crate::as3`]); this
//! module reads what the older language writes differently (`<>`, the word operators, `with`,
//! `ifFrameLoaded`) and [`lower`] gives names the older meanings.
//!
//! What runs: timeline control on this timeline and on dotted paths (`_root`, `_parent`,
//! `this`, instance names, `with (clip)`), `stopAllSounds()`, variables that need no `var`,
//! `if`, loops, functions, `trace`, `random(n)` and the `Math` functions ActionScript 3.0
//! scripts have, and the underscored properties ([`lower`] lists them). As there, a script
//! outside the subset doesn't run at all and says why, and calls that would reach outside the
//! movie are ignored and noted.
//!
//! Checked entry by entry against ECMA-262 (3rd edition), Adobe's *ActionScript 2.0 Language
//! Reference* and *Learning ActionScript 2.0 in Flash* (its notes on earlier players); ADR 0148
//! lists what was read.

mod handlers;
mod lower;

pub use handlers::button_handlers;

use crate::as3::ir::Rules;
use crate::as3::{Compiled, MAX_PROBLEMS, MAX_RUN_BYTES, Problem, lex, parse};
use lex::{Tok, Token};

/// How the `.fla` importer starts the comment that stands for a step it doesn't know
/// (ADR 0147). A script with one has a gap, so it doesn't run.
pub const UNKNOWN_STEP: &str = "// An action AniCraft doesn't know:";

/// The newest Flash Player that ignored upper and lower case and read `undefined` as 0.
const LAST_LOOSE_PLAYER: u8 = 6;

/// The rules of a movie published for Flash Player `player` (`None`: not known, taken for 7 or
/// later).
pub fn rules(player: Option<u8>) -> Rules {
    if player.is_some_and(|p| p <= LAST_LOOSE_PLAYER) { Rules::Flash6 } else { Rules::Flash7 }
}

/// Compiles ActionScript 1.0 or 2.0 source, from a movie published for Flash Player `player`, to
/// the script IR, or says why it doesn't run.
pub fn compile(src: &str, player: Option<u8>) -> Result<Compiled, Vec<Problem>> {
    if src.len() > MAX_RUN_BYTES {
        return Err(vec![Problem::whole(format!("the script is longer than {} KiB, the most that runs", MAX_RUN_BYTES / 1024))]);
    }
    let gaps = unknown_steps(src);
    if !gaps.is_empty() {
        return Err(gaps);
    }
    let mut toks = joined(lex::tokens(src).map_err(|p| vec![p])?);
    if rules(player) == Rules::Flash6 {
        toks = lower::spelled(toks);
    }
    let prog = parse::parse_as2(&toks).map_err(|p| vec![p])?;
    lower::lower(&prog, player)
}

/// The lines that stand for steps the importer didn't know.
fn unknown_steps(src: &str) -> Vec<Problem> {
    (1u32..)
        .zip(src.lines())
        .filter(|(_, l)| l.trim_start().starts_with(UNKNOWN_STEP))
        .map(|(line, _)| Problem { line, column: 1, message: "the file has an action here that AniCraft doesn't know, so the script would run with a step missing".into() })
        .take(MAX_PROBLEMS)
        .collect()
}

/// `<` and `>` side by side are the older "not equal", `<>`.
fn joined(toks: Vec<Token>) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(toks.len());
    for t in toks {
        match out.last_mut() {
            Some(last) if last.tok == Tok::Punct("<") && t.tok == Tok::Punct(">") && last.pos.line == t.pos.line && last.pos.column + 1 == t.pos.column => last.tok = Tok::Punct("!="),
            _ => out.push(t),
        }
    }
    out
}

#[cfg(test)]
mod tests;
