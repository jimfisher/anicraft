//! Text fields that show a variable (ADR 0148).
//!
//! In ActionScript 1.0 and 2.0 a dynamic or input field can name a variable, and the two are one
//! text: setting the variable changes what the field shows, and typing in the field changes the
//! variable. The name may lead to another timeline (`_root.total`, `_parent.score`).

use crate::actions::as3::ir::{Rules, Value};
use crate::actions::{Language, Target};
use crate::{Document, ElementKind, FrameScript, TextField, Timeline};
use std::collections::BTreeSet;

/// The timeline a field's variable is on, from the timeline the field is on, and its name as
/// scripts keep it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub at: Target,
    pub name: String,
}

fn timelines(doc: &Document) -> impl Iterator<Item = &Timeline> {
    doc.scenes.iter().map(|s| &s.timeline).chain(doc.library.iter().map(|s| &s.timeline))
}

/// The rules the movie's variables follow; `None` when it has no ActionScript 1.0 or 2.0
/// (ActionScript 3.0 has no such fields).
pub fn rules(doc: &Document) -> Option<Rules> {
    let scripts = timelines(doc).flat_map(|t| &t.layers).flat_map(|l| &l.keyframes).filter_map(|k| k.script.as_ref().and_then(FrameScript::source));
    scripts.filter(|s| s.language == Language::ActionScript1or2).map(|s| crate::actions::as2::rules(s.player)).next()
}

/// What `field` is bound to; `None` when it names no variable, or in a form that isn't read
/// (the slash syntax of Flash 4, computed names).
pub fn bound(field: &TextField, rules: Rules) -> Option<Bound> {
    let v = field.variable.trim();
    let (path, name) = v.rsplit_once('.').unwrap_or(("", v));
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(word) {
        return None;
    }
    let path = match path.strip_prefix("_level0") {
        Some(rest) if rest.is_empty() || rest.starts_with('.') => format!("_root{rest}"),
        _ => path.to_string(),
    };
    let at = Target::new(path);
    at.segments().ok()?;
    let name = if rules == Rules::Flash6 { name.to_lowercase() } else { name.to_string() };
    Some(Bound { at, name })
}

/// The text a field shows for its variable's value; nothing for `undefined`.
pub fn shown(v: &Value) -> String {
    Rules::Flash6.text(v)
}

/// The variables the movie's fields are bound to: a script may read them though none sets them.
pub fn names(doc: &Document) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(r) = rules(doc) {
        for t in timelines(doc) {
            collect(t, r, 0, &mut out);
        }
    }
    out
}

fn collect(tl: &Timeline, rules: Rules, depth: usize, out: &mut BTreeSet<String>) {
    if depth > crate::MAX_SYMBOL_DEPTH {
        return;
    }
    for el in tl.layers.iter().flat_map(|l| &l.keyframes).flat_map(|k| &k.elements) {
        match &el.kind {
            ElementKind::Text(t) => out.extend(t.field.as_ref().and_then(|f| bound(f, rules)).map(|b| b.name)),
            ElementKind::Group { members } => collect(members, rules, depth + 1, out),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TextKind;

    #[test]
    fn a_fields_variable_is_a_name_on_a_dotted_path() {
        let b = |v: &str, r| bound(&TextField { variable: v.into(), ..TextField::new(TextKind::Dynamic) }, r).map(|b| (b.at.0, b.name));
        let is = |p: &str, n: &str| Some((p.to_string(), n.to_string()));
        assert_eq!(b("Score", Rules::Flash7), is("", "Score"));
        assert_eq!(b(" Score ", Rules::Flash6), is("", "score"), "older players ignored case");
        assert_eq!(b("_root.pad.Score", Rules::Flash7), is("_root.pad", "Score"));
        assert_eq!(b("_level0.n", Rules::Flash7), is("_root", "n"));
        for v in ["", "  ", "/pad:score", "a[0]", "1st", "_root.", "a..b"] {
            assert_eq!(b(v, Rules::Flash7), None, "{v:?}");
        }
    }
}
