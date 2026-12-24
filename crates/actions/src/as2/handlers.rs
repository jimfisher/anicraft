//! Scripts on buttons (ADR 0148, stage 3): `on (release) { … }` cut into one script for each
//! event, in the author's own words.

use super::rules;
use crate::as3::ir::Rules;
use crate::as3::lex::{self, Tok, Token};
use crate::as3::{Pos, Problem};
use crate::{ButtonEvent, EventHandler, Language, MAX_HANDLERS, SourceScript};
use std::sync::Arc;

/// The events of `on (…)` that a button has here. A release over the button it was pressed on is
/// a click. The others (`releaseOutside`, `dragOver`, `dragOut`, `keyPress`) aren't sent.
const EVENTS: [(&str, ButtonEvent); 4] = [("press", ButtonEvent::Press), ("release", ButtonEvent::Click), ("rollOver", ButtonEvent::Over), ("rollOut", ButtonEvent::Out)];

/// One `on (…) { … }`: its events, and the text before it (comments) with the text inside it.
struct Block {
    events: Vec<ButtonEvent>,
    text: String,
}

/// The handlers of a button whose script is `src`, from a movie published for Flash Player
/// `player`; or why they can't all be kept. Whole or not at all: a button that did half of what
/// its author wrote would look finished and be wrong.
pub fn button_handlers(src: &str, player: Option<u8>) -> Result<Vec<EventHandler>, Problem> {
    let toks = lex::tokens(src)?;
    let mut texts: Vec<(ButtonEvent, String)> = Vec::new();
    for b in blocks(src, &toks, rules(player) == Rules::Flash6)? {
        for e in b.events {
            match texts.iter_mut().find(|(x, _)| *x == e) {
                Some((_, t)) => *t = format!("{t}\n{}", b.text),
                None => texts.push((e, b.text.clone())),
            }
        }
    }
    texts.sort_by_key(|(e, _)| *e);
    let script = |t| Arc::new(SourceScript::new(Language::ActionScript1or2, t).for_player(player));
    // An empty `on (release) { }` does nothing.
    Ok(texts.into_iter().filter(|(_, t)| !t.trim().is_empty()).map(|(event, t)| EventHandler { event, actions: Vec::new(), script: Some(script(t)) }).collect())
}

fn blocks(src: &str, toks: &[Token], any_case: bool) -> Result<Vec<Block>, Problem> {
    let same = |a: &str, b: &str| if any_case { a.eq_ignore_ascii_case(b) } else { a == b };
    let mut out = Vec::new();
    let (mut i, mut from) = (0, 0);
    while let Some(t) = toks.get(i).filter(|t| t.tok != Tok::Eof) {
        if !matches!(&t.tok, Tok::Name(n) if same(n, "on")) {
            return Err(Problem::at(t.pos, "a button's script is made of `on (…) { … }`"));
        }
        if out.len() >= MAX_HANDLERS {
            return Err(Problem::at(t.pos, format!("a button has at most {MAX_HANDLERS} `on (…)`")));
        }
        let before = src.get(from..offset(src, t.pos)).unwrap_or("").trim().to_string();
        let mut events = Vec::new();
        i = past(toks, i + 1, "(")?;
        loop {
            let Some(Token { tok: Tok::Name(n), pos, .. }) = toks.get(i) else { return Err(expected(toks, i, "an event")) };
            let known = EVENTS.iter().find(|(k, _)| same(n, k));
            let Some((_, e)) = known else { return Err(Problem::at(*pos, format!("buttons don't have the event `{n}` here"))) };
            if !events.contains(e) {
                events.push(*e);
            }
            i += 1;
            if toks.get(i).is_some_and(|t| t.tok == Tok::Punct(",")) {
                i += 1;
                continue;
            }
            break;
        }
        i = past(toks, i, ")")?;
        let open = i;
        i = past(toks, i, "{")?;
        let close = closing(toks, open)?;
        let inside = |k: usize| toks.get(k).map_or(src.len(), |t| offset(src, t.pos));
        let body = src.get(inside(open) + 1..inside(close)).unwrap_or("").trim_matches(['\r', '\n']).trim_end();
        from = inside(close) + 1;
        i = i.max(close + 1);
        out.push(Block { events, text: if before.is_empty() { body.to_string() } else { format!("{before}\n{body}") } });
    }
    Ok(out)
}

fn expected(toks: &[Token], i: usize, what: &str) -> Problem {
    let pos = toks.get(i).or(toks.last()).map_or(Pos { line: 1, column: 1 }, |t| t.pos);
    Problem::at(pos, format!("{what} is expected here"))
}

/// The index after punctuator `p`, which must be at `i`.
fn past(toks: &[Token], i: usize, p: &'static str) -> Result<usize, Problem> {
    if toks.get(i).is_some_and(|t| t.tok == Tok::Punct(p)) { Ok(i + 1) } else { Err(expected(toks, i, &format!("`{p}`"))) }
}

/// The `}` that closes the `{` at `open`.
fn closing(toks: &[Token], open: usize) -> Result<usize, Problem> {
    let mut depth = 0usize;
    for (k, t) in toks.iter().enumerate().skip(open) {
        match t.tok {
            Tok::Punct("{") => depth += 1,
            Tok::Punct("}") if depth <= 1 => return Ok(k),
            Tok::Punct("}") => depth -= 1,
            _ => {}
        }
    }
    Err(expected(toks, open, "a `}` for this `{`"))
}

/// The byte where `pos` is in `src` (counted as the lexer counts lines and columns).
fn offset(src: &str, pos: Pos) -> usize {
    let (mut line, mut col) = (1u32, 1u32);
    let mut chars = src.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if (line, col) == (pos.line, pos.column) {
            return at;
        }
        match c {
            '\r' if chars.peek().is_some_and(|n| n.1 == '\n') => {}
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => (line, col) = (line + 1, 1),
            _ => col += 1,
        }
    }
    src.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(src: &str, player: Option<u8>) -> Result<Vec<(&'static str, String)>, String> {
        let list = button_handlers(src, player).map_err(|p| p.to_string())?;
        Ok(list.iter().map(|h| (h.event.key(), h.script.as_ref().expect("a script").text.clone())).collect())
    }

    #[test]
    fn a_buttons_script_is_cut_into_its_events_in_the_authors_words() {
        let src = "// é the menu\r\non (release) {\r\n\tif (a) { b = \"}\"; }\r\n}\r\non (rollOver, press) { lit = 1; }\r\non (release) {\r\n\tplay();\r\n}";
        let got = cut(src, Some(7)).unwrap();
        assert_eq!(got.iter().map(|(e, _)| *e).collect::<Vec<_>>(), ["click", "press", "over"]);
        assert_eq!(got[0].1, "// é the menu\n\tif (a) { b = \"}\"; }\n\tplay();", "both `on (release)`, with the comment");
        assert_eq!((got[1].1.trim(), got[2].1.trim()), ("lit = 1;", "lit = 1;"));
        assert_eq!(cut("On (RollOut) { stop(); }", Some(5)).unwrap()[0].0, "out", "older players ignored case");
        assert!(cut("On (rollOut) { stop(); }", Some(7)).is_err());
        assert_eq!(cut("", None).unwrap(), []);
    }

    #[test]
    fn a_script_that_cant_be_kept_whole_isnt_kept_in_part() {
        for (src, why) in [
            ("on (release) { play(); } on (dragOut) { stop(); }", "`dragOut`"),
            ("on (keyPress \"a\") { play(); }", "`keyPress`"),
            ("onClipEvent (load) { stop(); }", "`on (…) { … }`"),
            ("play();", "`on (…) { … }`"),
            ("on (release) { play();", "`}`"),
            ("on release { play(); }", "`(`"),
            ("on () { play(); }", "an event"),
        ] {
            let e = cut(src, None).unwrap_err();
            assert!(e.contains(why), "{src}: {e}");
        }
        assert!(cut(&"on (press) { a(); } ".repeat(MAX_HANDLERS + 1), None).is_err());
    }
}
