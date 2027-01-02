//! Mentions of items a `--base` range changed without removing them, in files it left alone.

mod common;

use common::Repo;
use refquiem::{ChangedPart, ItemKind, Range};

/// The scan of `base..HEAD` against the head commit.
fn scan(repo: &Repo, base: &str) -> refquiem::Report {
    let mut options = refquiem::Options::new(repo.path().to_path_buf());
    options.range = Range::Base {
        base: base.to_owned(),
        head: Some(repo.rev("HEAD")),
    };
    refquiem::run(&options).unwrap()
}

/// `(item path, part, file, line)` for every changed item mention, sorted.
fn changed(report: &refquiem::Report) -> Vec<(String, ChangedPart, String, usize)> {
    let mut out: Vec<_> = report
        .changed
        .iter()
        .flat_map(|item| {
            item.mentions
                .iter()
                .map(|m| (item.path.clone(), item.part, m.file.clone(), m.line))
        })
        .collect();
    out.sort();
    out
}

/// A repository whose `fixture::version::PROTOCOL_VERSION` is 1 and whose protocol chapter
/// says so, committed as the base.
fn protocol() -> (Repo, String) {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod version;\n");
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 1;\n");
    repo.write(
        "docs/protocol.md",
        "# Protocol\n\n`PROTOCOL_VERSION` stays frozen at 1 until the first release.\n",
    );
    let base = repo.commit("protocol 1");
    (repo, base)
}

#[test]
fn a_changed_const_value_reports_the_markdown_naming_it() {
    let (repo, base) = protocol();
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    repo.commit("protocol 2");

    let report = scan(&repo, &base);

    assert_eq!(
        changed(&report),
        [(
            "fixture::version::PROTOCOL_VERSION".to_owned(),
            ChangedPart::Value,
            "docs/protocol.md".to_owned(),
            3
        )]
    );
    let declared = report.changed[0].declared_at.as_ref().unwrap();
    assert_eq!(
        (declared.file.as_str(), declared.line),
        ("src/version.rs", 1)
    );
    assert!(report.is_clean(), "a changed item warns without failing");
}

#[test]
fn a_changed_value_reports_only_text_stating_the_old_one() {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub mod version;\n/// Wire protocol version. Must match [`crate::version::PROTOCOL_VERSION`].\npub struct Handshake { pub protocol_version: u32 }\n",
    );
    let version = |protocol: u32, seconds: u32| {
        format!(
            "pub const PROTOCOL_VERSION: u32 = {protocol};\npub const TIMEOUT: std::time::Duration = std::time::Duration::from_secs({seconds});\n"
        )
    };
    repo.write("src/version.rs", &version(1, 30));
    repo.write(
        "docs/protocol.md",
        "# Protocol\n\nBreaking changes increment `PROTOCOL_VERSION`.\n\n# Frozen\n\n`PROTOCOL_VERSION` stays frozen at 1.\n\n# Next\n\n`PROTOCOL_VERSION` goes to 2.\n\n# Timeouts\n\nA session waits `TIMEOUT`, 30 seconds.\n\n# Limits\n\n`TIMEOUT` bounds every wait.\n",
    );
    let base = repo.commit("protocol 1");
    repo.write("src/version.rs", &version(2, 60));
    repo.commit("protocol 2");

    let lines: Vec<(String, usize)> = changed(&scan(&repo, &base))
        .into_iter()
        .map(|(path, _, _, line)| (path, line))
        .collect();
    assert_eq!(
        lines,
        [
            ("fixture::version::PROTOCOL_VERSION".to_owned(), 7),
            ("fixture::version::TIMEOUT".to_owned(), 15),
        ]
    );
}

#[test]
fn a_comment_states_the_value_of_a_static_a_trait_default_or_an_associated_const() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod limits;\npub mod notes;\n");
    let limits = |name: &str, max: u32, depth: u32| {
        format!(
            "pub static RELEASE_NAME: &str = \"{name}\";\npub trait Limits {{\n    const MAX: u32 = {max};\n}}\npub struct Queue;\nimpl Queue {{\n    pub const DEPTH: u32 = {depth};\n}}\n"
        )
    };
    repo.write("src/limits.rs", &limits("v1", 8, 4));
    repo.write(
        "src/notes.rs",
        "// RELEASE_NAME reads v1.\npub fn one() {}\n// RELEASE_NAME names the release.\npub fn two() {}\n/// Stays below [`crate::limits::Limits::MAX`], 8 by default.\npub fn three() {}\n/// Bounded by [`crate::limits::Limits::MAX`].\npub fn four() {}\n/* Queue::DEPTH is 4. */\npub fn five() {}\n/* Queue::DEPTH bounds it. */\npub fn six() {}\n",
    );
    let base = repo.commit("limits");
    repo.write("src/limits.rs", &limits("v2", 16, 5));
    repo.commit("raise the limits");

    let lines: Vec<(String, usize)> = changed(&scan(&repo, &base))
        .into_iter()
        .map(|(path, _, _, line)| (path, line))
        .collect();
    assert_eq!(
        lines,
        [
            ("fixture::limits::Limits::MAX".to_owned(), 5),
            ("fixture::limits::Queue::DEPTH".to_owned(), 9),
            ("fixture::limits::RELEASE_NAME".to_owned(), 1),
        ]
    );
}

#[test]
fn a_value_declared_under_two_cfgs_is_stated_by_either_old_value() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod limit;\n");
    let limit = |unix: u32, floor: u32| {
        format!(
            "#[cfg(unix)]\npub const LIMIT: u32 = {unix};\n#[cfg(not(unix))]\npub const LIMIT: u32 = 4;\nconst _: () = assert!(LIMIT > {floor});\n"
        )
    };
    repo.write("src/limit.rs", &limit(8, 2));
    repo.write(
        "docs/limit.md",
        "# Unix\n\n`LIMIT` is 8 on Unix.\n\n# Elsewhere\n\n`LIMIT` is 4 elsewhere.\n",
    );
    let base = repo.commit("limits");
    repo.write("src/limit.rs", &limit(16, 3));
    repo.commit("raise the Unix limit");

    let lines: Vec<(String, usize)> = changed(&scan(&repo, &base))
        .into_iter()
        .map(|(path, _, _, line)| (path, line))
        .collect();
    assert_eq!(lines, [("fixture::limit::LIMIT".to_owned(), 3)]);
}

#[test]
fn a_range_editing_the_mentioning_file_too_reports_nothing() {
    let (repo, base) = protocol();
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    repo.write(
        "docs/protocol.md",
        "# Protocol\n\n`PROTOCOL_VERSION` is 2.\n",
    );
    repo.commit("protocol 2 with docs");

    assert_eq!(changed(&scan(&repo, &base)), []);
}

#[test]
fn a_full_history_scan_compares_no_definitions() {
    let (repo, _) = protocol();
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    repo.commit("protocol 2");

    let options = refquiem::Options::new(repo.path().to_path_buf());
    assert_eq!(changed(&refquiem::run(&options).unwrap()), []);
}

#[test]
fn a_renamed_field_reports_the_struct_and_a_reformat_reports_nothing() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub struct Hello { pub name: String }\n");
    repo.write("README.md", "Send a `Hello` first.\n");
    let base = repo.commit("hello");
    repo.write(
        "src/lib.rs",
        "/// The greeting.\npub struct Hello {\n    // who\n    pub name: String,\n}\n",
    );
    repo.commit("reformat");
    assert_eq!(changed(&scan(&repo, &base)), []);

    repo.write("src/lib.rs", "pub struct Hello { pub peer: String }\n");
    repo.commit("rename the field");
    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::Hello".to_owned(),
            ChangedPart::Shape,
            "README.md".to_owned(),
            1
        )]
    );
}

#[test]
fn a_body_edit_reports_only_when_bodies_are_compared() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn limit() -> u32 {\n    10\n}\n");
    repo.write("README.md", "Call `fixture::limit` for the cap.\n");
    let base = repo.commit("limit");
    repo.write("src/lib.rs", "pub fn limit() -> u32 {\n    20\n}\n");
    repo.commit("raise the limit");
    assert_eq!(changed(&scan(&repo, &base)), []);

    repo.write(".refquiem.toml", "[changed]\ncompare = \"bodies\"\n");
    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::limit".to_owned(),
            ChangedPart::Body,
            "README.md".to_owned(),
            1
        )]
    );
}

#[test]
fn the_level_fails_the_run_or_turns_the_check_off() {
    let (repo, base) = protocol();
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    repo.commit("protocol 2");

    repo.write(".refquiem.toml", "[changed]\nlevel = \"deny\"\n");
    let denied = scan(&repo, &base);
    assert_eq!(denied.changed.len(), 1);
    assert!(!denied.is_clean());

    repo.write(".refquiem.toml", "[changed]\nlevel = \"allow\"\n");
    assert_eq!(changed(&scan(&repo, &base)), []);

    repo.write(".refquiem.toml", "[changed]\ncompare = \"shapes\"\n");
    assert_eq!(changed(&scan(&repo, &base)), [], "a value is no shape");
}

/// `fixture::client::conf::Config` and `fixture::server::conf::Config`, mentioned by every
/// spelling, committed as the base.
fn two_configs() -> (Repo, String) {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub mod client {\n    pub mod conf {\n        pub struct Config { pub url: String }\n    }\n}\npub mod server {\n    pub mod conf {\n        pub struct Config { pub port: u16 }\n    }\n}\n",
    );
    repo.write(
        "README.md",
        "Set up the `Config`.\n\nRead `conf::Config`.\n\nThe server reads `fixture::server::conf::Config`.\n\nThe client reads `fixture::client::conf::Config`.\n\nBoth hold a `std::vec::Vec` and no `nothing::here`.\n",
    );
    let base = repo.commit("configs");
    (repo, base)
}

#[test]
fn a_spelling_two_items_share_is_skipped_and_a_full_path_still_reports() {
    let (repo, base) = two_configs();
    repo.write(
        "src/lib.rs",
        "pub mod client {\n    pub mod conf {\n        pub struct Config { pub url: String }\n    }\n}\npub mod server {\n    pub mod conf {\n        pub struct Config { pub port: u32 }\n    }\n}\n",
    );
    repo.commit("widen the port");

    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::server::conf::Config".to_owned(),
            ChangedPart::Shape,
            "README.md".to_owned(),
            5
        )]
    );
}

#[test]
fn two_changed_items_sharing_a_spelling_report_only_by_full_path() {
    let (repo, base) = two_configs();
    repo.write(
        "src/lib.rs",
        "pub mod client {\n    pub mod conf {\n        pub struct Config { pub uri: String }\n    }\n}\npub mod server {\n    pub mod conf {\n        pub struct Config { pub port: u32 }\n    }\n}\n",
    );
    repo.commit("change both");

    let lines: Vec<(String, usize)> = changed(&scan(&repo, &base))
        .into_iter()
        .map(|(path, _, _, line)| (path, line))
        .collect();
    assert_eq!(
        lines,
        [
            ("fixture::client::conf::Config".to_owned(), 7),
            ("fixture::server::conf::Config".to_owned(), 5),
        ]
    );
}

#[test]
fn a_bare_name_running_text_claims_reports_only_as_code() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn budget(n: u32) {}\n");
    repo.write(
        "README.md",
        "Mind the budget.\n\nCall `budget` with a `u32`.\n",
    );
    let base = repo.commit("budget");
    repo.write("src/lib.rs", "pub fn budget(n: u64) {}\n");
    repo.commit("widen the budget");

    let report = scan(&repo, &base);
    assert_eq!(
        changed(&report),
        [(
            "fixture::budget".to_owned(),
            ChangedPart::Shape,
            "README.md".to_owned(),
            3
        )]
    );
    assert!(
        report
            .json()
            .contains("\"headline\":\"`fixture::budget` (function), signature changed\""),
        "{}",
        report.json()
    );
}

#[test]
fn a_type_respelled_to_the_same_item_reports_only_once_it_names_another() {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "extern crate alloc;\n/// Bytes of the frame.\npub fn frame() -> alloc::vec::Vec<u8> {\n    alloc::vec::Vec::new()\n}\n",
    );
    repo.write("README.md", "Call `frame` for a `Vec` of bytes.\n");
    let base = repo.commit("alloc");
    repo.write(
        "src/lib.rs",
        "/// Bytes of the frame.\npub fn frame() -> Vec<u8> {\n    Vec::new()\n}\n",
    );
    repo.commit("prelude");

    let report = scan(&repo, &base);
    assert!(changed(&report).is_empty(), "{}", report.json());

    repo.write(
        "src/lib.rs",
        "use smallvec::SmallVec as Vec;\n/// Bytes of the frame.\npub fn frame() -> Vec<u8> {\n    Vec::new()\n}\n",
    );
    repo.commit("smallvec");
    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::frame".to_owned(),
            ChangedPart::Shape,
            "README.md".to_owned(),
            1
        )]
    );
}

#[test]
fn a_rust_comment_resolves_a_bare_name_through_its_module_first() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a;\npub mod b;\npub mod c;\n");
    repo.write("src/a.rs", "pub const MAX_DEPTH: u32 = 1;\n");
    repo.write(
        "src/b.rs",
        "// MAX_DEPTH caps the queue at 1.\npub use crate::a::MAX_DEPTH;\n",
    );
    repo.write("src/c.rs", "pub const MAX_DEPTH: u8 = 1;\n");
    repo.write("README.md", "The `MAX_DEPTH` is 1.\n");
    let base = repo.commit("depths");
    repo.write("src/a.rs", "pub const MAX_DEPTH: u32 = 2;\n");
    repo.commit("raise a");

    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::a::MAX_DEPTH".to_owned(),
            ChangedPart::Value,
            "src/b.rs".to_owned(),
            1
        )],
        "two public carriers leave the README's bare name ambiguous"
    );
}

#[test]
fn a_working_tree_scan_compares_uncommitted_definitions() {
    let (repo, _) = protocol();
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    let mut options = refquiem::Options::new(repo.path().to_path_buf());
    options.range = Range::Base {
        base: "HEAD".to_owned(),
        head: None,
    };

    assert_eq!(
        changed(&refquiem::run(&options).unwrap()),
        [(
            "fixture::version::PROTOCOL_VERSION".to_owned(),
            ChangedPart::Value,
            "docs/protocol.md".to_owned(),
            3
        )]
    );
}

#[test]
fn a_re_exported_path_reports_the_item_it_stands_for() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod limits;\npub use limits::Limit;\n");
    repo.write("src/limits.rs", "pub enum Limit { Soft, Hard }\n");
    repo.write("README.md", "See [`fixture::Limit`].\n");
    let base = repo.commit("limits");
    repo.write("src/limits.rs", "pub enum Limit { Soft, Hard(u8) }\n");
    repo.commit("bound the hard limit");

    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::limits::Limit".to_owned(),
            ChangedPart::Shape,
            "README.md".to_owned(),
            1
        )]
    );
}

#[test]
fn a_comment_reports_and_a_string_literal_does_not() {
    let (repo, _) = protocol();
    repo.write(
        "src/check.rs",
        "// Compare against PROTOCOL_VERSION, which is 1.\npub fn check() -> &'static str {\n    \"PROTOCOL_VERSION 1\"\n}\n",
    );
    repo.write("src/lib.rs", "pub mod check;\npub mod version;\n");
    let base_with_check = repo.commit("check");
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    repo.commit("protocol 2");

    let found = changed(&scan(&repo, &base_with_check));
    assert_eq!(
        found,
        [
            (
                "fixture::version::PROTOCOL_VERSION".to_owned(),
                ChangedPart::Value,
                "docs/protocol.md".to_owned(),
                3
            ),
            (
                "fixture::version::PROTOCOL_VERSION".to_owned(),
                ChangedPart::Value,
                "src/check.rs".to_owned(),
                1
            ),
        ]
    );
}

/// A crate with a public `a::LIMIT` and a crate-private `b::LIMIT`, `b.rs` commenting on its
/// own, `c.rs` on either, and the README on the public one.
fn shared_name() -> (Repo, String) {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a;\nmod b;\nmod c;\n");
    repo.write("src/a.rs", "pub const LIMIT: u32 = 1;\n");
    repo.write(
        "src/b.rs",
        "// LIMIT bounds the queue at 1.\npub(crate) const LIMIT: u16 = 1;\n",
    );
    repo.write(
        "src/c.rs",
        "// Check LIMIT, which is 1.\npub fn check() {}\n",
    );
    repo.write("README.md", "The `LIMIT` is 1.\n");
    let base = repo.commit("limits");
    (repo, base)
}

#[test]
fn a_bare_name_outside_the_crate_picks_its_only_public_carrier() {
    let (repo, base) = shared_name();
    repo.write("src/a.rs", "pub const LIMIT: u32 = 2;\n");
    repo.commit("raise the public limit");

    assert_eq!(
        changed(&scan(&repo, &base)),
        [(
            "fixture::a::LIMIT".to_owned(),
            ChangedPart::Value,
            "README.md".to_owned(),
            1
        )],
        "inside the crate both carriers count, and b.rs reads its own"
    );
}

#[test]
fn a_changed_crate_private_carrier_stays_ambiguous_in_its_crate_and_hidden_outside() {
    let (repo, base) = shared_name();
    repo.write(
        "src/b.rs",
        "// LIMIT bounds the queue at 1.\npub(crate) const LIMIT: u16 = 2;\n",
    );
    repo.commit("raise the private limit");

    assert_eq!(changed(&scan(&repo, &base)), []);
}

#[test]
fn a_bare_name_in_another_crate_never_names_a_private_item() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod inner;\nmod other;\n");
    repo.write("src/inner.rs", "fn refuse_cycle(key: u8) {}\n");
    repo.write(
        "src/other.rs",
        "// Mirrors the `key` of `refuse_cycle()`.\npub fn check() {}\n",
    );
    repo.write(
        "tests/it.rs",
        "/// `refuse_cycle()` refuses a cycle at `key`.\nfn fixture() -> &'static str {\n    \"CREATE FUNCTION refuse_cycle() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$;\"\n}\n",
    );
    repo.write("README.md", "`refuse_cycle()` refuses a cycle at `key`.\n");
    let base = repo.commit("refuse cycles");
    repo.write("src/inner.rs", "fn refuse_cycle(key: u16) {}\n");
    repo.commit("widen the key");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [
            (
                "fixture::inner::refuse_cycle".to_owned(),
                "README.md".to_owned(),
                1
            ),
            (
                "fixture::inner::refuse_cycle".to_owned(),
                "src/other.rs".to_owned(),
                1
            ),
        ]
    );
}

/// The lines of `guide`, a Markdown file, reported once the `is_known` of a crate changes from
/// `before` to `now`.
fn guided_function(before: &str, now: &str, guide: &str, config: &str) -> Vec<usize> {
    let repo = Repo::new();
    repo.write(".refquiem.toml", config);
    repo.write("src/lib.rs", before);
    repo.write("docs/guide.md", guide);
    let base = repo.commit("known names");
    repo.write("src/lib.rs", now);
    repo.commit("change the function");
    lines(&scan(&repo, &base))
        .into_iter()
        .map(|(_, _, line)| line)
        .collect()
}

#[test]
fn a_changed_signature_reports_only_text_speaking_of_it() {
    let before = "pub fn is_known(name: &str) -> bool { !name.is_empty() }\n";
    let now = "pub fn is_known(name: &str, strict: bool) -> Option<u8> { None }\n";
    for (text, reported) in [
        ("Drives the check in `is_known`.", false),
        ("Drives the check in `is_known()` for a `name`.", false),
        ("Compares as is_known(...) does.", false),
        ("Compares as is_known(\"a\") does.", true),
        ("`is_known` answers a `bool`.", true),
        ("`is_known` answers `Result<bool, Error>`.", true),
        ("`is_known` has no `strict` mode.", true),
        ("`is_known` needs `--features strict`.", true),
        ("Pass --features strict to build `is_known`.", false),
        ("`is_known` drives it.\n\n## Modes\n\nPass `strict`.", false),
        ("```text\nfixture::is_known()\n```", true),
        ("```text\nfixture::is_known\n```", false),
    ] {
        let found = guided_function(before, now, text, "");
        assert_eq!(!found.is_empty(), reported, "{text}: {found:?}");
    }
}

#[test]
fn a_rust_comment_reports_a_changed_signature_only_where_it_speaks_of_it() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "mod gate;\nmod known;\n");
    repo.write("src/gate.rs", "pub(crate) fn run_gate(name: &str) {}\n");
    repo.write(
        "src/known.rs",
        "/// Drives the `known(...) && listed(...)` check in `run_gate`.\n\
         fn known(strict: bool) {}\n\
         \n\
         // Mirrors `run_gate`, which has no\n\
         // `strict: bool` of its own.\n\
         fn listed() {}\n\
         \n\
         /* Stands in for `crate::gate::run_gate(\"a\")`. */\n\
         fn stand_in() {}\n\
         \n\
         // The ` key starts run_gate, strict or not.\n\
         fn unclosed() {}\n",
    );
    let base = repo.commit("gate");
    repo.write(
        "src/gate.rs",
        "pub(crate) fn run_gate(name: &str, strict: bool) {}\n",
    );
    repo.commit("add a strict mode");

    let found: Vec<usize> = lines(&scan(&repo, &base))
        .into_iter()
        .map(|(_, _, line)| line)
        .collect();
    assert_eq!(found, [4, 8]);
}

#[test]
fn a_parameter_named_as_its_function_leaves_the_function_named_alone_quiet() {
    assert_eq!(
        guided_function(
            "pub fn is_known(name: u8) {}\n",
            "pub fn is_known(name: u8, is_known: bool) {}\n",
            "Ask `is_known`.\n",
            "",
        ),
        [0_usize; 0]
    );
}

#[test]
fn a_changed_body_beside_a_changed_signature_reports_every_mention_where_bodies_are_compared() {
    let before = "pub fn is_known(name: u8) -> bool { true }\n";
    let now = "pub fn is_known(name: u8, strict: bool) -> bool { false }\n";
    let config = "[changed]\ncompare = \"bodies\"\n";
    assert_eq!(
        guided_function(before, now, "Ask `is_known`.\n", config),
        [1]
    );
}

#[test]
fn a_changed_field_leaves_the_resigned_method_of_its_name_reported_only_where_text_speaks_of_it() {
    let source = |field: &str, parameter: &str| {
        format!(
            "pub struct Name {{ pub is_known: {field} }}\nimpl Name {{ pub fn is_known(&self{parameter}) {{}} }}\n"
        )
    };
    for (text, reported) in [
        ("Ask `Name::is_known`.\n", vec![]),
        (
            "Ask `Name::is_known`, which has no `strict` mode.\n",
            vec![1],
        ),
    ] {
        let found = guided_function(
            &source("bool", ""),
            &source("u8", ", strict: bool"),
            text,
            "",
        );
        assert_eq!(found, reported, "{text}");
    }
}

/// `(line, kind, line declaring it)` for each mention in `src/parser.rs`, whose lines link
/// `Schema::sql` as rustdoc resolves it, as a field and by the page of the field, after
/// `src/lib.rs` goes from `before` to `now`.
fn schema_links(before: &str, now: &str) -> Vec<(usize, ItemKind, usize)> {
    let repo = Repo::new();
    let lib = |items: &str| format!("{items}pub mod parser;\n");
    repo.write("src/lib.rs", &lib(before));
    repo.write(
        "src/parser.rs",
        "use crate::Schema;\n\
         /// Parses the text, [`Schema::sql`] being 1.\n\
         pub fn plain() {}\n\
         /// Parses the text, [`field@Schema::sql`].\n\
         pub fn prefixed() {}\n\
         /// Parses the [text](../struct.Schema.html#structfield.sql).\n\
         pub fn page() {}\n",
    );
    let base = repo.commit("schema");
    repo.write("src/lib.rs", &lib(now));
    repo.commit("change the schema");
    let mut found: Vec<_> = scan(&repo, &base)
        .changed
        .iter()
        .flat_map(|item| {
            let declared = item.declared_at.as_ref().unwrap().line;
            item.mentions
                .iter()
                .map(move |mention| (mention.line, item.kind, declared))
        })
        .collect();
    found.sort_by_key(|&(line, ..)| line);
    found
}

#[test]
fn a_path_a_field_shares_names_the_method_or_constant_and_a_field_link_the_field() {
    let field = |ty: &str| format!("pub struct Schema {{ sql: {ty} }}\n");
    let method =
        |ty: &str| format!("impl Schema {{ pub fn sql(&self) -> Option<{ty}> {{ None }} }}\n");
    let constant = |value: u8| format!("impl Schema {{ pub const sql: u8 = {value}; }}\n");
    let of_field = [(4, ItemKind::Field, 1), (6, ItemKind::Field, 1)];

    let both = |ty: &str, other: &str| format!("{}{other}", field(ty));
    assert_eq!(
        schema_links(&both("u8", &method("u8")), &both("u16", &method("u8"))),
        of_field,
        "only the field changed"
    );
    assert_eq!(
        schema_links(&both("u8", &constant(1)), &both("u16", &constant(1))),
        of_field,
        "only the field beside a constant changed"
    );
    assert_eq!(
        schema_links(&both("u8", &constant(1)), &both("u8", &constant(2))),
        [(2, ItemKind::AssociatedConst, 2)],
        "only the constant changed"
    );
    assert_eq!(
        schema_links(&both("u8", &constant(1)), &both("u16", &constant(2))),
        [(2, ItemKind::AssociatedConst, 2), of_field[0], of_field[1]],
        "both changed"
    );
    assert_eq!(
        schema_links(&field("u8"), &field("u16")),
        [(2, ItemKind::Field, 1), of_field[0], of_field[1]],
        "no item shares the path"
    );
    assert_eq!(
        schema_links(
            &both("u8", &method("u8")),
            &format!("pub struct Schema {{}}\n{}", method("u8"))
        ),
        [],
        "the field is gone and the method stays"
    );
}

#[test]
fn a_changed_variant_sharing_the_name_of_a_method_is_still_reported() {
    let source = |payload: &str| {
        format!("pub enum Name {{ Known({payload}) }}\nimpl Name {{ pub fn Known() {{}} }}\n")
    };
    assert_eq!(
        guided_function(&source("u8"), &source("u16"), "Ask `Name::Known`.\n", ""),
        [1]
    );
}

/// `(item path, file, line)` for every changed item mention, sorted.
fn lines(report: &refquiem::Report) -> Vec<(String, String, usize)> {
    changed(report)
        .into_iter()
        .map(|(path, _, file, line)| (path, file, line))
        .collect()
}

/// A crate whose `Refusal` is `Empty` or `Blank`, described in a guide and in the docs of
/// `parse` and `check`, of which the guide's second section and `check` name one variant and
/// the guide's third section both.
fn refusals() -> (Repo, String) {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub mod parse;\n\n/// What parsing can refuse.\npub enum Refusal {\n    /// The input is empty.\n    Empty,\n    Blank,\n}\n",
    );
    repo.write(
        "src/parse.rs",
        "use crate::Refusal;\n\
         \n\
         /// Parses `text`.\n\
         ///\n\
         /// # Errors\n\
         ///\n\
         /// Returns a [`Refusal`] when `text` is unusable.\n\
         pub fn parse(text: &str) -> Result<(), Refusal> {\n    check(text)\n}\n\
         \n\
         /// Checks `text`.\n\
         ///\n\
         /// # Errors\n\
         ///\n\
         /// Returns a [`Refusal`], [`Refusal::Empty`] when `text` holds nothing.\n\
         pub fn check(text: &str) -> Result<(), Refusal> {\n    if text.is_empty() { Err(Refusal::Empty) } else { Ok(()) }\n}\n",
    );
    repo.write(
        "docs/guide.md",
        "# Parsing\n\nEvery refusal of `parse` is a `Refusal`.\n\n## Kinds\n\nA `Refusal` is `Empty` when the input holds nothing.\n\n## Listing\n\nA `Refusal` is `Empty` or `Blank`.\n",
    );
    let base = repo.commit("refusals");
    (repo, base)
}

#[test]
fn an_added_variant_reports_only_sections_naming_two_variants() {
    let (repo, base) = refusals();
    repo.write(
        "src/lib.rs",
        "pub mod parse;\n\n/// What parsing can refuse.\npub enum Refusal {\n    /// The input is empty.\n    Empty,\n    Blank,\n    /// The input holds a character outside the grammar.\n    Unexpected(char),\n}\n",
    );
    repo.commit("refuse unexpected characters");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [(
            "fixture::Refusal".to_owned(),
            "docs/guide.md".to_owned(),
            11
        )]
    );
}

#[test]
fn a_changed_variant_beside_an_added_one_reports_every_mention() {
    let (repo, base) = refusals();
    repo.write(
        "src/lib.rs",
        "pub mod parse;\n\n/// What parsing can refuse.\npub enum Refusal {\n    /// The input is empty.\n    Empty { at: usize },\n    Blank,\n    Unexpected(char),\n}\n",
    );
    repo.commit("place empty inputs");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [
            ("fixture::Refusal".to_owned(), "docs/guide.md".to_owned(), 3),
            ("fixture::Refusal".to_owned(), "docs/guide.md".to_owned(), 7),
            (
                "fixture::Refusal".to_owned(),
                "docs/guide.md".to_owned(),
                11
            ),
            ("fixture::Refusal".to_owned(), "src/parse.rs".to_owned(), 7),
            ("fixture::Refusal".to_owned(), "src/parse.rs".to_owned(), 16),
            (
                "fixture::Refusal::Empty".to_owned(),
                "src/parse.rs".to_owned(),
                16
            ),
        ]
    );
}

/// A crate whose `Kind` enum has `variants`, and a README naming `Kind`.
fn kinds(variants: &str) -> (Repo, String) {
    let repo = Repo::new();
    repo.write("src/lib.rs", &format!("pub enum Kind {{ {variants} }}\n"));
    repo.write("README.md", "Every value has a `Kind`.\n");
    let base = repo.commit("kinds");
    (repo, base)
}

/// What the scan from `base` reports after `Kind` becomes `variants`.
fn rekinded(repo: &Repo, base: &str, variants: &str) -> Vec<(String, String, usize)> {
    repo.write("src/lib.rs", &format!("pub enum Kind {{ {variants} }}\n"));
    repo.commit(variants);
    lines(&scan(repo, base))
}

#[test]
fn a_variant_inserted_where_no_discriminant_shows_is_an_addition() {
    let (repo, base) = kinds("Text(String), Number(i64)");
    assert_eq!(
        rekinded(&repo, &base, "Text(String), Flag(bool), Number(i64)"),
        []
    );
}

#[test]
fn a_variant_inserted_before_a_castable_one_reports_and_an_appended_one_does_not() {
    let reported = [("fixture::Kind".to_owned(), "README.md".to_owned(), 1)];
    let (repo, base) = kinds("Text, Number");
    assert_eq!(rekinded(&repo, &base, "Text, Number, Flag"), []);
    assert_eq!(rekinded(&repo, &base, "Text, Flag, Number"), reported);

    let (repo, base) = kinds("Text(String), Number = 4");
    assert_eq!(
        rekinded(&repo, &base, "Text(String), Flag, Number = 4"),
        reported
    );
}

#[test]
fn reordered_variants_report_though_one_was_added() {
    let (repo, base) = kinds("Text(String), Number(i64)");
    assert_eq!(
        rekinded(&repo, &base, "Number(i64), Text(String), Flag(bool)"),
        [("fixture::Kind".to_owned(), "README.md".to_owned(), 1)]
    );
}

#[test]
fn an_added_struct_field_reports_only_sections_naming_two_fields() {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub struct Config {\n    pub name: String,\n    pub path: String,\n}\n",
    );
    repo.write(
        "README.md",
        "# Setup\n\nBuild a `Config` first.\n\n## Name\n\nA `Config` holds its `name`.\n\n## Fields\n\nA `Config` holds its `name` and its `path`.\n",
    );
    let base = repo.commit("config");
    repo.write(
        "src/lib.rs",
        "pub struct Config {\n    pub port: u16,\n    pub name: String,\n    pub path: String,\n}\n",
    );
    repo.commit("add a port");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [("fixture::Config".to_owned(), "README.md".to_owned(), 11)]
    );
}

#[test]
fn a_field_added_to_a_struct_declared_under_two_cfgs_counts_its_places_across_both() {
    let configs = |unix: &str, other: &str| {
        format!(
            "#[cfg(unix)]\npub struct Config {{\n{unix}}}\n\n#[cfg(not(unix))]\npub struct Config {{\n{other}}}\n"
        )
    };
    let added = |fields: &str| format!("{fields}    pub port: u16,\n");
    let (same, swapped) = (
        "    pub name: String,\n    pub path: String,\n",
        "    pub path: String,\n    pub name: String,\n",
    );
    let line = |line| ("fixture::Config".to_owned(), "README.md".to_owned(), line);
    for (other, reported) in [(same, vec![line(7)]), (swapped, vec![line(3), line(7)])] {
        let repo = Repo::new();
        repo.write("src/lib.rs", &configs(same, other));
        repo.write(
            "README.md",
            "# Setup\n\nBuild a `Config` first.\n\n## Fields\n\nA `Config` holds its `name` and its `path`.\n",
        );
        let base = repo.commit("config");
        repo.write("src/lib.rs", &configs(&added(same), &added(other)));
        repo.commit("add a port");

        assert_eq!(lines(&scan(&repo, &base)), reported, "fields {other:?}");
    }
}

#[test]
fn an_added_field_beside_an_accessor_sharing_a_field_name_reports_only_sections_naming_two_fields()
{
    let accessor =
        "impl Config {\n    pub fn name(&self) -> &str {\n        &self.name\n    }\n}\n";
    let config = |fields: &str| format!("pub struct Config {{\n{fields}}}\n");
    // The accessor follows the struct in its file, or is read from `lib.rs` before it.
    for (lib, module) in [
        (
            String::new(),
            format!(
                "{}{accessor}",
                config("    name: String,\n    path: String,\n")
            ),
        ),
        (
            format!("pub use config::Config;\n{accessor}"),
            config("    name: String,\n    path: String,\n"),
        ),
    ] {
        let repo = Repo::new();
        repo.write("src/lib.rs", &format!("mod config;\n{lib}"));
        repo.write("src/config.rs", &module);
        repo.write(
            "README.md",
            "# Setup\n\nBuild a `Config` first.\n\n## Fields\n\nA `Config` holds its `name` and its `path`.\n",
        );
        let base = repo.commit("config");
        repo.write(
            "src/config.rs",
            &module.replace("    name: String,\n", "    port: u16,\n    name: String,\n"),
        );
        repo.commit("add a port");

        assert_eq!(
            lines(&scan(&repo, &base)),
            [(
                "fixture::config::Config".to_owned(),
                "README.md".to_owned(),
                7
            )],
            "accessor in lib.rs: {}",
            !lib.is_empty(),
        );
    }
}

#[test]
fn an_added_field_beside_a_changed_accessor_sharing_a_field_name_is_still_an_addition() {
    let config = |fields: &str, accessor: &str| {
        format!(
            "pub struct Config {{\n{fields}}}\n\nimpl Config {{\n    pub fn name(&self) -> {accessor}\n}}\n"
        )
    };
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        &config(
            "    name: String,\n    path: String,\n",
            "&str {\n        &self.name\n    }",
        ),
    );
    repo.write(
        "README.md",
        "# Setup\n\nBuild a `Config` first.\n\n## Fields\n\nA `Config` holds its `name` and its `path`.\n",
    );
    let base = repo.commit("config");
    repo.write(
        "src/lib.rs",
        &config(
            "    port: u16,\n    name: String,\n    path: String,\n",
            "&[u8] {\n        self.name.as_bytes()\n    }",
        ),
    );
    repo.commit("add a port and read the name as bytes");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [("fixture::Config".to_owned(), "README.md".to_owned(), 7)]
    );
}

/// What the scan reports after the `Config` of module `config` goes from `fields` to `now`,
/// where the sibling module `setup` and the child module `config::defaults` both name
/// `Config` beside `port` and `name` in a doc comment.
fn beside_a_port(fields: &str, now: &str) -> Vec<(String, String, usize)> {
    let config = |fields: &str| format!("pub mod defaults;\n\npub struct Config {{\n{fields}}}\n");
    let doc = "/// Builds a [`Config`](crate::config::Config) listening on its `port` under its `name`.\npub fn build() {}\n";
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod config;\npub mod setup;\n");
    repo.write("src/config.rs", &config(fields));
    repo.write("src/config/defaults.rs", doc);
    repo.write("src/setup.rs", doc);
    let base = repo.commit("config");
    repo.write("src/config.rs", &config(now));
    repo.commit(now);
    lines(&scan(&repo, &base))
}

#[test]
fn a_field_hidden_from_a_mentions_module_leaves_the_definition_unchanged_there() {
    let name = "    pub name: String,\n";
    let (child, sibling) = ("src/config/defaults.rs", "src/setup.rs");
    for (fields, now, files) in [
        (
            name.to_owned(),
            format!("{name}    port: u16,\n"),
            &[child][..],
        ),
        (
            format!("{name}    port: u16,\n"),
            format!("{name}    port: u32,\n"),
            &[child],
        ),
        (
            name.to_owned(),
            format!("{name}    pub(crate) port: u16,\n"),
            &[child, sibling],
        ),
        (
            name.to_owned(),
            format!("{name}    pub(super) port: u16,\n"),
            &[child, sibling],
        ),
    ] {
        // The link's text and its destination each name `Config`.
        let reported: Vec<_> = files
            .iter()
            .flat_map(|&file| {
                std::iter::repeat_n(
                    ("fixture::config::Config".to_owned(), file.to_owned(), 1),
                    2,
                )
            })
            .collect();
        assert_eq!(beside_a_port(&fields, &now), reported, "{now:?}");
    }
}

/// What the scan reports of `Target` itself in a guide naming it alone, beside its private
/// `shapes`, beside its public `binding`, and beside the word shapes in prose, after `Target`
/// goes from `fields` to `now`.
fn guided_target(fields: &str, now: &str) -> Vec<(String, String, usize)> {
    let target = |fields: &str| format!("pub struct Target {{\n{fields}}}\n");
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod target;\n\npub use target::Target;\n");
    repo.write("src/target.rs", &target(fields));
    repo.write(
        "docs/guide.md",
        "# Writes\n\n[`fixture::Target`] binds the caller.\n\n\
         ## Cache\n\nA [`fixture::Target`] keeps its `shapes`.\n\n\
         ## Binding\n\nA [`fixture::Target`] reads its `binding`.\n\n\
         ## Prose\n\nA [`fixture::Target`] keeps its shapes.\n",
    );
    let base = repo.commit("target");
    repo.write("src/target.rs", &target(now));
    repo.commit(now);
    let mut reported = lines(&scan(&repo, &base));
    reported.retain(|(path, _, _)| path == "fixture::target::Target");
    reported
}

#[test]
fn markdown_counts_a_change_to_a_field_no_pub_reaches_only_beside_a_field_name() {
    let binding = "    pub binding: u8,\n";
    let guide = |line| {
        (
            "fixture::target::Target".to_owned(),
            "docs/guide.md".to_owned(),
            line,
        )
    };
    let beside = [guide(7), guide(11)];
    for (fields, now) in [
        (format!("    shapes: u16,\n{binding}"), binding.to_owned()),
        (
            format!("    shapes: u16,\n{binding}"),
            format!("    shapes: u32,\n{binding}"),
        ),
        (
            format!("    pub(crate) shapes: u16,\n{binding}"),
            binding.to_owned(),
        ),
    ] {
        assert_eq!(
            guided_target(&fields, &now),
            beside,
            "{fields:?} to {now:?}"
        );
    }
    assert_eq!(
        guided_target(binding, &format!("    shapes: u16,\n{binding}")),
        []
    );
    let every = [guide(3), guide(7), guide(11), guide(15)];
    for (fields, now) in [
        (
            format!("    shapes: u16,\n{binding}"),
            "    shapes: u16,\n".to_owned(),
        ),
        (
            format!("    shapes: u16,\n{binding}"),
            "    shapes: u16,\n    pub binding: u16,\n".to_owned(),
        ),
    ] {
        assert_eq!(guided_target(&fields, &now), every, "{fields:?} to {now:?}");
    }
}

#[test]
fn a_compiled_doctest_naming_a_changed_item_is_left_to_rustdoc() {
    let (repo, _) = protocol();
    repo.write(
        "src/check.rs",
        "//! Checks.\n\
         //!\n\
         //! ```\n\
         //! assert_eq!(fixture::version::PROTOCOL_VERSION, 1);\n\
         //! ```\n\
         //!\n\
         //! ```ignore\n\
         //! assert_eq!(fixture::version::PROTOCOL_VERSION, 1);\n\
         //! ```\n\
         pub fn check() {}\n",
    );
    repo.write("src/lib.rs", "pub mod check;\npub mod version;\n");
    let base = repo.commit("check");
    repo.write("src/version.rs", "pub const PROTOCOL_VERSION: u32 = 2;\n");
    repo.commit("protocol 2");

    let path = "fixture::version::PROTOCOL_VERSION".to_owned();
    assert_eq!(
        lines(&scan(&repo, &base)),
        [
            (path.clone(), "docs/protocol.md".to_owned(), 3),
            (path, "src/check.rs".to_owned(), 8),
        ]
    );
}

/// The `Backend` trait with `items` and its documentation.
fn backend(items: &str) -> String {
    format!(
        "pub mod store;\n\n/// What a store runs queries through.\npub trait Backend {{\n{items}}}\n"
    )
}

/// A crate whose `Backend` trait has `run` alone, named alone by a guide's first section and
/// the docs of `Store`, and beside `run` by the guide's second section.
fn backends() -> (Repo, String) {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        &backend("    /// Runs `query`.\n    fn run(&self, query: &str) -> u32;\n"),
    );
    repo.write(
        "src/store.rs",
        "/// A store, reached through a [`crate::Backend`].\npub struct Store;\n",
    );
    repo.write(
        "docs/guide.md",
        "# Stores\n\nEvery store implements `Backend`.\n\n## Queries\n\nA `Backend` answers `run` with a `u32` of rows.\n",
    );
    let base = repo.commit("backends");
    (repo, base)
}

/// What the scan reports after the `Database` trait, which has `tables` and `views`, gains
/// `items`, where a doc comment and a guide's first section name one of its items and the
/// guide's second section names both.
fn grown_database(items: &str) -> Vec<(String, String, usize)> {
    let database = |items: &str| {
        format!(
            "pub trait Database {{\n    fn tables(&self) -> Vec<String>;\n\n    fn views(&self) -> Vec<String>;\n{items}}}\n"
        )
    };
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod database;\npub mod read;\n");
    repo.write("src/database.rs", &database(""));
    repo.write(
        "src/read.rs",
        "use crate::database::Database;\n\
         \n\
         /// Reads the rows of a [`Database`], skipping the views [`Database::tables`] leaves out.\n\
         pub fn read() {}\n",
    );
    repo.write(
        "docs/guide.md",
        "# Reading\n\nA `Database` lists its tables through `tables`.\n\n## Listing\n\nA `Database` offers `tables` and `views`.\n",
    );
    let base = repo.commit("databases");
    repo.write("src/database.rs", &database(items));
    repo.commit(items);
    let mut reported = lines(&scan(&repo, &base));
    reported.retain(|(path, _, _)| path == "fixture::database::Database");
    reported
}

#[test]
fn items_added_to_a_trait_report_only_sections_naming_two_items() {
    let listing = [(
        "fixture::database::Database".to_owned(),
        "docs/guide.md".to_owned(),
        7,
    )];
    for items in [
        "\n    fn name(&self) -> &str {\n        \"\"\n    }\n\n    const LIMIT: usize = 100;\n",
        "\n    fn name(&self) -> &str;\n\n    const LIMIT: usize;\n\n    type Row;\n",
    ] {
        assert_eq!(grown_database(items), listing, "{items:?}");
    }
}

#[test]
fn a_path_counts_as_a_member_only_qualified_by_its_owner_self_or_a_generic_parameter() {
    let repo = Repo::new();
    let message = |variants: &str| {
        format!(
            "pub mod send;\n\npub struct Ticket;\n\npub struct Grant;\n\npub enum Message {{\n    Ticket(Ticket),\n    Grant(Grant),\n{variants}}}\n"
        )
    };
    repo.write("src/lib.rs", &message(""));
    repo.write(
        "src/send.rs",
        "use crate::Message;\n\
         \n\
         /// A [`Message`] carries a [`crate::Ticket`] or a `wire::Grant`, built by `cargo build --features fast`.\n\
         pub fn carry() {}\n\
         \n\
         /// A [`Message`] is a [`Message::Ticket`] or a [`Message::Grant`].\n\
         pub fn list() {}\n\
         \n\
         /// Sends a [`Message`], an `M::Ticket` or an `M::Grant`.\n\
         pub fn send<M>(message: M) {}\n\
         \n\
         impl Message {\n    \
             /// Whether a [`Message`] is a [`Self::Ticket`] or a [`Self::Grant`].\n    \
             pub fn is_known(&self) -> bool {\n        true\n    }\n\
         }\n",
    );
    let base = repo.commit("messages");
    repo.write("src/lib.rs", &message("    Refused(String),\n"));
    repo.commit("refuse");

    let mut reported = lines(&scan(&repo, &base));
    reported.retain(|(path, _, _)| path == "fixture::Message");
    assert_eq!(
        reported,
        [6, 9, 13].map(|line| (
            "fixture::Message".to_owned(),
            "src/send.rs".to_owned(),
            line
        ))
    );
}

#[test]
fn a_changed_trait_item_reports_only_mentions_naming_it() {
    let (repo, base) = backends();
    repo.write(
        "src/lib.rs",
        &backend("    /// Runs `query`.\n    fn run(&self, query: &str) -> u64;\n"),
    );
    repo.commit("count rows in u64");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [(
            "fixture::Backend::run".to_owned(),
            "docs/guide.md".to_owned(),
            7
        )]
    );
}

#[test]
fn a_bound_gained_by_an_associated_type_reports_no_mention_of_its_trait() {
    let (repo, _) = backends();
    let items = |bound: &str| {
        backend(&format!(
            "    /// What `run` counts in.\n    type Count: {bound};\n\n    /// Runs `query`.\n    fn run(&self, query: &str) -> Self::Count;\n"
        ))
    };
    repo.write("src/lib.rs", &items("Copy"));
    let base = repo.commit("count in any type");
    repo.write("src/lib.rs", &items("Copy + Ord"));
    repo.commit("order counts");

    assert_eq!(lines(&scan(&repo, &base)), Vec::new());
}

#[test]
fn a_changed_trait_item_beside_an_added_one_reports_only_sections_naming_two_items() {
    let (repo, base) = backends();
    repo.write(
        "src/lib.rs",
        &backend(
            "    fn read_only(&self) -> bool {\n        false\n    }\n\n    /// Runs `query`.\n    fn run(&self, query: &str) -> u64;\n",
        ),
    );
    repo.commit("count rows in u64");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [(
            "fixture::Backend::run".to_owned(),
            "docs/guide.md".to_owned(),
            7
        )]
    );
}

#[test]
fn a_trait_item_removed_beside_an_added_one_reports_every_mention() {
    let (repo, base) = backends();
    repo.write(
        "src/lib.rs",
        &backend("    /// Rows `query` reads.\n    fn rows(&self, query: &str) -> u32;\n"),
    );
    repo.commit("rename run");

    let mut reported = lines(&scan(&repo, &base));
    reported.retain(|(path, _, _)| path == "fixture::Backend");
    assert_eq!(
        reported,
        [
            ("fixture::Backend".to_owned(), "docs/guide.md".to_owned(), 3),
            ("fixture::Backend".to_owned(), "docs/guide.md".to_owned(), 7),
            ("fixture::Backend".to_owned(), "src/store.rs".to_owned(), 1),
        ]
    );
}

#[test]
fn a_new_supertrait_beside_an_added_item_reports_every_mention() {
    let (repo, base) = backends();
    repo.write(
        "src/lib.rs",
        &backend(
            "    fn read_only(&self) -> bool {\n        false\n    }\n\n    /// Runs `query`.\n    fn run(&self, query: &str) -> u32;\n",
        )
        .replace("trait Backend", "trait Backend: Send"),
    );
    repo.commit("send backends");

    assert_eq!(
        lines(&scan(&repo, &base)),
        [
            ("fixture::Backend".to_owned(), "docs/guide.md".to_owned(), 3),
            ("fixture::Backend".to_owned(), "docs/guide.md".to_owned(), 7),
            ("fixture::Backend".to_owned(), "src/store.rs".to_owned(), 1),
        ]
    );
}
