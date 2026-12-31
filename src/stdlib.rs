//! The standard library paths and the English, SQL, WASI and WebAssembly words that
//! `cargo xtask vocab` builds.

/// The public paths reachable from one crate root.
pub(crate) struct Layer {
    /// The root the layer's paths start with.
    pub(crate) root: &'static str,
    /// The suffixes, of two or more segments, of every path.
    suffixes: fst::Set<&'static [u8]>,
    /// Every segment of every path.
    names: fst::Set<&'static [u8]>,
}

impl Layer {
    fn new(root: &'static str, suffixes: &'static [u8], names: &'static [u8]) -> Self {
        let set = |bytes| fst::Set::new(bytes).expect("data/std holds fst sets written by xtask");
        Self {
            root,
            suffixes: set(suffixes),
            names: set(names),
        }
    }

    /// Whether `path`, spelled with `::`, ends a public path of this layer.
    pub(crate) fn ends_a_path(&self, path: &str) -> bool {
        self.suffixes.contains(path)
    }

    /// Whether some public path of this layer has a segment `name`.
    pub(crate) fn has_name(&self, name: &str) -> bool {
        self.names.contains(name)
    }
}

/// The traits a type implements without an impl or a derive naming them.
pub(crate) const IMPLICIT_TRAITS: [&str; 7] = [
    "Any",
    "RefUnwindSafe",
    "Send",
    "Sized",
    "Sync",
    "Unpin",
    "UnwindSafe",
];

/// The `core`, `alloc`, `std` and `proc_macro` layers.
pub(crate) fn layers() -> [Layer; 4] {
    [
        Layer::new(
            "core",
            include_bytes!("../data/std/core.fst"),
            include_bytes!("../data/std/core-names.fst"),
        ),
        Layer::new(
            "alloc",
            include_bytes!("../data/std/alloc.fst"),
            include_bytes!("../data/std/alloc-names.fst"),
        ),
        Layer::new(
            "std",
            include_bytes!("../data/std/std.fst"),
            include_bytes!("../data/std/std-names.fst"),
        ),
        Layer::new(
            "proc_macro",
            include_bytes!("../data/std/proc_macro.fst"),
            include_bytes!("../data/std/proc_macro-names.fst"),
        ),
    ]
}

pub(crate) const DERIVED_METHODS: [(&str, &[&str]); 7] = [
    ("Clone", &["clone", "clone_from"]),
    ("Debug", &["fmt"]),
    ("Default", &["default"]),
    ("Hash", &["hash", "hash_slice"]),
    ("Ord", &["cmp", "max", "min", "clamp"]),
    ("PartialEq", &["eq", "ne"]),
    ("PartialOrd", &["partial_cmp", "lt", "le", "gt", "ge"]),
];

/// The standard library paths re-exporting an item defined at another path, which
/// `cargo xtask vocab` builds.
pub(crate) struct Reexports {
    /// Each path mapped to twice the offset of a line of `lines`, plus one when the line is the
    /// path the item is defined at rather than the module defining it under the path's last
    /// segment.
    paths: fst::Map<&'static [u8]>,
    lines: &'static str,
}

impl Reexports {
    pub(crate) fn new() -> Self {
        Self {
            paths: fst::Map::new(&include_bytes!("../data/std/reexports.fst")[..])
                .expect("data/std holds an fst map written by xtask"),
            lines: include_str!("../data/std/reexports.txt"),
        }
    }

    /// The path the item `segments` names is defined at, the definition of its longest
    /// prefix that is a re-export followed by the rest, `None` when no prefix is one.
    pub(crate) fn definition<S: AsRef<str>>(&self, segments: &[S]) -> Option<Vec<String>> {
        let joined = segments
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>()
            .join("::");
        let mut end = joined.len();
        for count in (1..=segments.len()).rev() {
            if let Some(value) = self.paths.get(&joined[..end]) {
                let offset = usize::try_from(value / 2).ok()?;
                let line = self.lines.get(offset..)?.split('\n').next()?;
                let mut path: Vec<String> = line.split("::").map(str::to_owned).collect();
                let kept = if value % 2 == 1 { count } else { count - 1 };
                path.extend(
                    segments[kept..]
                        .iter()
                        .map(|segment| segment.as_ref().to_owned()),
                );
                return Some(path);
            }
            end = end.saturating_sub(segments[count - 1].as_ref().len() + 2);
        }
        None
    }
}

/// Words a bare name may simply be, English words in running text and SQL key words, WASI
/// functions and WebAssembly instructions in running text and code spans.
pub(crate) struct Vocabulary {
    words: fst::Set<&'static [u8]>,
}

impl Vocabulary {
    pub(crate) fn english() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/english/words.fst")[..])
                .expect("data/english holds an fst set written by xtask"),
        }
    }

    /// The reserved key words of SQL:2023, uppercase as the standard spells them.
    pub(crate) fn sql_2023() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/sql/words.fst")[..])
                .expect("data/sql holds an fst set written by xtask"),
        }
    }

    /// The function names of WASI Preview 1.
    pub(crate) fn wasi_preview1() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/wasi/words.fst")[..])
                .expect("data/wasi holds an fst set written by xtask"),
        }
    }

    /// The WebAssembly 3.0 instructions whose text-format name has no dot.
    pub(crate) fn wasm_3() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/wasm/words.fst")[..])
                .expect("data/wasm holds an fst set written by xtask"),
        }
    }

    /// The compound class names and camelCase method names of the public Android 16 API.
    pub(crate) fn android_36() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/android/words.fst")[..])
                .expect("data/android holds an fst set written by xtask"),
        }
    }

    /// The compound Objective-C type names and camelCase selector heads of `UIKit` in the
    /// Xcode 27.1 SDK.
    pub(crate) fn uikit_27_1() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/uikit/words.fst")[..])
                .expect("data/uikit holds an fst set written by xtask"),
        }
    }

    /// The POSIX.1-2017 header constants and functions with an inner underscore, error
    /// numbers and signals.
    pub(crate) fn posix_2017() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/posix/words.fst")[..])
                .expect("data/posix holds an fst set written by xtask"),
        }
    }

    /// The standards-track Web API interface and member names that are compound or camelCase,
    /// from MDN's browser compatibility data of October 2026.
    pub(crate) fn web_api_2026_10() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/bcd/web-api.fst")[..])
                .expect("data/bcd holds fst sets written by xtask"),
        }
    }

    /// The compound and camelCase Python 3.15 built-in and standard-library object names.
    pub(crate) fn python_3_15() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/python/words.fst")[..])
                .expect("data/python holds an fst set written by xtask"),
        }
    }

    /// The mixed-case standards-track JavaScript built-in globals and members, from MDN's
    /// browser compatibility data of October 2026.
    pub(crate) fn javascript_2026_10() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/bcd/javascript.fst")[..])
                .expect("data/bcd holds fst sets written by xtask"),
        }
    }

    /// The camelCase standards-track SVG element and attribute names, from MDN's browser
    /// compatibility data of October 2026.
    pub(crate) fn svg_2026_10() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/bcd/svg.fst")[..])
                .expect("data/bcd holds fst sets written by xtask"),
        }
    }

    /// The PostgreSQL 18 catalog and key-word function names, lowercased configuration
    /// parameter names and catalog table and view names with an inner underscore, or single
    /// words English lacks, such as `set_config`, `interval_in`, `uuidv7`, `search_path`,
    /// `datestyle` and `pg_roles`, and the compound node tags such as `NullTest`.
    pub(crate) fn postgres_18() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/postgres/words.fst")[..])
                .expect("data/postgres holds an fst set written by xtask"),
        }
    }

    /// The SQLite 3.54 built-in function names with an inner underscore, or single words
    /// English lacks, such as `json_extract` and `strftime`.
    pub(crate) fn sqlite_3_54() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/sqlite/words.fst")[..])
                .expect("data/sqlite holds an fst set written by xtask"),
        }
    }

    /// The MySQL 8.4 C API names with an inner underscore, its types, functions, constants and
    /// enumeration members, such as `MYSQL_TIME`, `MYSQL_TYPE_TIMESTAMP` and
    /// `mysql_stmt_execute`.
    pub(crate) fn mysql_8_4() -> Self {
        Self {
            words: fst::Set::new(&include_bytes!("../data/mysql/words.fst")[..])
                .expect("data/mysql holds an fst set written by xtask"),
        }
    }

    /// Whether `word`, spelled as the vocabulary stores it, is one of its words.
    pub(crate) fn contains(&self, word: &str) -> bool {
        self.words.contains(word)
    }
}
