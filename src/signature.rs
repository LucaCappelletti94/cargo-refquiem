//! What the signature of a function says, and the words of a signature or value a range
//! changed.

use ra_ap_rustc_lexer::is_id_continue;
use serde::{Deserialize, Serialize};

use crate::{HashMap, HashSet};

/// The signature of a function or method. Every text holds tokens joined by single spaces,
/// a path respelled to name the same item reading the same outside `types`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Signature {
    /// The parameter types and return type as spelled, `None` in the impl of a trait, whose
    /// signatures are the trait's.
    pub(crate) types: Option<String>,
    pub(crate) params: Vec<Param>,
    /// The return type, empty without one.
    pub(crate) output: String,
    /// The qualifiers, generic parameters and where clause.
    pub(crate) rest: String,
}

/// A parameter of a function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Param {
    /// The names its pattern binds, none for a receiver.
    pub(crate) names: Vec<String>,
    /// Its type, or the whole receiver.
    pub(crate) ty: String,
}

/// What a range changed in a signature.
pub(crate) struct Resigned {
    /// The parameter names and the words of types, bounds and qualifiers the range added,
    /// removed, renamed or retyped.
    pub(crate) words: HashSet<String>,
    /// Whether the parameter types differ, so that a call written for one end of the range
    /// may not fit the other.
    pub(crate) params: bool,
}

impl Signature {
    /// Adds the signature `other` of another declaration of the same path, as under another
    /// `cfg`, whose `types` win.
    pub(crate) fn merge(&mut self, other: &Self) {
        self.types.clone_from(&other.types);
        self.params.extend_from_slice(&other.params);
        for (text, more) in [
            (&mut self.output, &other.output),
            (&mut self.rest, &other.rest),
        ] {
            text.push(' ');
            text.push_str(more);
        }
    }

    /// What differs in `now`, the signature head gives the function, `None` when only the
    /// spelling does.
    pub(crate) fn changed(&self, now: &Self) -> Option<Resigned> {
        if self.params == now.params && self.output == now.output && self.rest == now.rest {
            return None;
        }
        let mut words = HashSet::new();
        let mut before: Vec<&Param> = self.params.iter().collect();
        let mut after: Vec<&Param> = now.params.iter().collect();
        pair(&mut before, &mut after, |one, other| one == other);
        for (one, other) in pair(&mut before, &mut after, |one, other| {
            one.names == other.names
        }) {
            words.extend(one.names.iter().cloned());
            differing(&one.ty, &other.ty, &mut words);
        }
        for param in before.iter().chain(&after) {
            words.extend(param.names.iter().cloned());
        }
        let types = |params: &[&Param]| {
            let types: Vec<&str> = params.iter().map(|param| param.ty.as_str()).collect();
            types.join(" ")
        };
        differing(&types(&before), &types(&after), &mut words);
        differing(&self.output, &now.output, &mut words);
        differing(&self.rest, &now.rest, &mut words);
        let types = self.params.iter().map(|param| &param.ty);
        Some(Resigned {
            words,
            params: types.ne(now.params.iter().map(|param| &param.ty)),
        })
    }
}

/// Takes out of `before` and `after` each two parameters `same` pairs, and returns them.
fn pair<'p>(
    before: &mut Vec<&'p Param>,
    after: &mut Vec<&'p Param>,
    same: impl Fn(&Param, &Param) -> bool,
) -> Vec<(&'p Param, &'p Param)> {
    let mut pairs = Vec::new();
    before.retain(|&one| {
        let Some(at) = after.iter().position(|other| same(one, other)) else {
            return true;
        };
        pairs.push((one, after.remove(at)));
        false
    });
    pairs
}

/// Adds to `out` the words `before` and `after` hold a different number of times, every word
/// of both when they differ in none, as `&'a str` and `&'static str` do.
fn differing(before: &str, after: &str, out: &mut HashSet<String>) {
    if before == after {
        return;
    }
    let counts = counts(before, after);
    let same = counts.values().all(|&count| count == 0);
    out.extend(
        counts
            .into_iter()
            .filter(|&(_, count)| same || count != 0)
            .map(|(word, _)| word.to_owned()),
    );
}

/// The words `before` holds more times than `after`, every word of `before` when it holds none
/// more, as `[1, 2]` does beside `[1, 2, 3]`.
pub(crate) fn dropped(before: &str, after: &str) -> HashSet<String> {
    let counts = counts(before, after);
    let mut out: HashSet<String> = counts
        .into_iter()
        .filter(|&(_, count)| count > 0)
        .map(|(word, _)| word.to_owned())
        .collect();
    if out.is_empty() {
        out.extend(words(before).map(str::to_owned));
    }
    out
}

/// How many more times `before` holds each word of either than `after` does.
fn counts<'c>(before: &'c str, after: &'c str) -> HashMap<&'c str, isize> {
    let mut counts: HashMap<&str, isize> = HashMap::new();
    for word in words(before) {
        *counts.entry(word).or_default() += 1;
    }
    for word in words(after) {
        *counts.entry(word).or_default() -= 1;
    }
    counts
}

/// The words of `code`, its identifiers, keywords and numbers, without lifetimes and without
/// the crates and modules leading to an item, spelled in lowercase before a `::`.
pub(crate) fn words(code: &str) -> impl Iterator<Item = &str> {
    let mut rest = code;
    std::iter::from_fn(move || {
        loop {
            let start = rest.find(is_id_continue)?;
            let lifetime = rest[..start].ends_with('\'');
            let run = &rest[start..];
            let end = run.find(|c| !is_id_continue(c)).unwrap_or(run.len());
            let (word, after) = run.split_at(end);
            rest = after;
            let leads = after
                .trim_start()
                .strip_prefix(':')
                .is_some_and(|after| after.trim_start().starts_with(':'));
            let module = leads && !word.starts_with(char::is_uppercase);
            if !lifetime && !module && word != "_" {
                return Some(word);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{Resigned, dropped, words};
    use crate::parse::parse;

    /// What changes between the signatures of the functions `before` and `after` declare, its
    /// words sorted.
    fn change(before: &str, after: &str) -> Option<(Vec<String>, bool)> {
        let signature = |source: &str| {
            let items = parse(&format!("{source} {{}}")).expect("the source parses");
            items.items[0].signature.clone().expect("a signature")
        };
        let Resigned { words, params } = signature(before).changed(&signature(after))?;
        let mut words: Vec<String> = words.into_iter().collect();
        words.sort();
        Some((words, params))
    }

    #[test]
    fn a_change_names_what_it_touched() {
        for (before, after, expected, params) in [
            // Added, removed, renamed and retyped parameters.
            ("fn f(a: u8)", "fn f(a: u8, b: q::R)", vec!["R", "b"], true),
            ("fn f(a: u8, b: u8)", "fn f(b: u8)", vec!["a", "u8"], true),
            ("fn f(a: u8)", "fn f(b: u8)", vec!["a", "b"], false),
            ("fn f(a: &u8)", "fn f(a: &mut u8)", vec!["a", "mut"], true),
            ("fn f(a: u8, b: i8)", "fn f(b: i8, a: u8)", vec![], true),
            (
                "unsafe extern \"C\" fn f(a: u8)",
                "unsafe extern \"C\" fn f(a: u8, ...)",
                vec![],
                true,
            ),
            // The return type.
            ("fn f() -> u8", "fn f() -> u64", vec!["u64", "u8"], false),
            (
                "fn f() -> Result<A, E>",
                "fn f() -> Result<B, E>",
                vec!["A", "B"],
                false,
            ),
            ("fn f() -> &'a A", "fn f() -> &'static A", vec!["A"], false),
            (
                "fn f() -> [A; 4]",
                "fn f() -> [A; 8]",
                vec!["4", "8"],
                false,
            ),
            // Bounds and qualifiers.
            ("fn f<T: A>()", "fn f<T: B>()", vec!["A", "B"], false),
            ("fn f()", "unsafe fn f()", vec!["unsafe"], false),
        ] {
            let expected = expected.into_iter().map(str::to_owned).collect();
            assert_eq!(
                change(before, after),
                Some((expected, params)),
                "{before} to {after}"
            );
        }
    }

    #[test]
    fn a_respelled_type_changes_nothing() {
        assert_eq!(
            change("fn f(a: Vec<u8>)", "fn f(a: std::vec::Vec<u8>,)"),
            None
        );
    }

    #[test]
    fn a_changed_value_drops_the_words_it_held_more() {
        for (before, after, expected) in [
            ("1", "2", vec!["1"]),
            (
                "std :: time :: Duration :: from_secs ( 30 )",
                "std :: time :: Duration :: from_secs ( 60 )",
                vec!["30"],
            ),
            ("1 << 4", "1 << 5", vec!["4"]),
            ("[ 1 , 2 ]", "[ 1 , 2 , 3 ]", vec!["1", "2"]),
            ("\"v1\"", "\"v2\"", vec!["v1"]),
            ("", "1", vec![]),
        ] {
            let mut found: Vec<String> = dropped(before, after).into_iter().collect();
            found.sort();
            assert_eq!(found, expected, "{before} to {after}");
        }
    }

    #[test]
    fn a_word_is_no_lifetime_and_no_module_before_an_item() {
        let found: Vec<&str> = words("&'a mut store::Mode::Strict, [u8; 4], _").collect();
        assert_eq!(found, ["mut", "Mode", "Strict", "u8", "4"]);
    }
}
