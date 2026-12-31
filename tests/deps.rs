//! The dependency layer, removed dependencies at their locked version, and what a mention names.

mod common;
#[path = "common/context.rs"]
mod context;
#[path = "common/found.rs"]
mod found;
#[path = "common/found_by_path.rs"]
mod found_by_path;
#[path = "common/lock.rs"]
mod lock;
#[path = "common/vendor.rs"]
mod vendor;

use common::{PACKAGE, Repo};
use context::context;
use found_by_path::found_by_path;
use refquiem::{Context, ItemKind, Kind, Source};

#[test]
fn a_removed_dependency_is_read_from_the_registry_its_manifest_named() {
    let repo = Repo::new();
    let dir = "vendor/locked-hdep-0.2.0";
    repo.write(
        &format!("{dir}/Cargo.toml"),
        "[package]\nname = \"locked-hdep\"\nversion = \"0.2.0\"\nedition = \"2021\"\n",
    );
    repo.write(&format!("{dir}/src/lib.rs"), "pub struct LockedItem;\n");
    repo.write(&format!("{dir}/.cargo-checksum.json"), "{\"files\":{}}");
    repo.write(
        ".cargo/config.toml",
        "[registries.myreg]\nindex = \"sparse+https://index.example/\"\n\n[source.myreg]\nregistry = \"sparse+https://index.example/\"\nreplace-with = \"vendored\"\n\n[source.vendored]\ndirectory = \"vendor\"\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nlocked-hdep = {{ version = \"0.2\", registry = \"myreg\" }}\n"),
    );
    repo.write(
        "Cargo.lock",
        "version = 3\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\ndependencies = [\n \"locked-hdep 0.2.0 (registry+https://index.example/)\",\n]\n\n[[package]]\nname = \"locked-hdep\"\nversion = \"0.2.0\"\nsource = \"registry+https://index.example/\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.commit("locked on myreg");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    repo.write("README.md", "The `locked_hdep::LockedItem` item.\n");
    repo.commit("drop locked-hdep");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<(String, String)> = report
        .groups
        .iter()
        .flat_map(|g| g.mentions.iter().map(|m| (g.path.clone(), m.text.clone())))
        .collect();
    assert_eq!(
        rows,
        [(
            "locked_hdep::LockedItem".to_owned(),
            "locked_hdep::LockedItem".to_owned(),
        )]
    );
    assert_eq!(report.skipped, []);
}

#[test]
fn a_removed_dependency_is_pinned_to_the_version_its_member_locked() {
    let repo = Repo::new();
    repo.vendor("helper", "0.1.0", "pub struct OldThing;\n");
    repo.vendor("helper", "0.2.0", "pub struct NewThing;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"0\"\n"),
    );
    repo.write(
        "Cargo.lock",
        "version = 3\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\ndependencies = [\n \"helper 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)\",\n]\n\n[[package]]\nname = \"helper\"\nversion = \"0.1.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"helper\"\nversion = \"0.2.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.commit("helper locked at 0.1.0");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    repo.write("README.md", "`helper::OldThing` and `helper::NewThing`.\n");
    repo.commit("drop helper");

    let rows: Vec<(String, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.5))
        .collect();
    assert_eq!(
        rows,
        [
            ("helper".to_owned(), "helper::NewThing".to_owned()),
            ("helper::OldThing".to_owned(), "helper::OldThing".to_owned()),
        ]
    );
}

#[test]
fn a_removed_dependency_is_read_at_the_version_locked_by_its_member_not_siblings() {
    let repo = Repo::new();
    repo.vendor("helper", "0.1.0", "pub struct OldThing;\n");
    repo.vendor("helper", "0.2.0", "pub struct NewThing;\n");
    repo.write(
        "Cargo.toml",
        &format!(
            "{PACKAGE}\n[workspace]\nmembers = [\"widget\"]\n\n[dependencies]\nhelper = \"0.1\"\n"
        ),
    );
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"0.2\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.write("widget/src/lib.rs", "");
    repo.lock();
    repo.commit("two helpers");
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.lock();
    repo.write("README.md", "The `NewThing` and `OldThing` items.\n");
    repo.commit("drop the widget helper");

    let rows: Vec<(String, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.5))
        .collect();
    assert_eq!(
        rows,
        [("helper::NewThing".to_owned(), "NewThing".to_owned())]
    );
}

#[test]
fn two_removed_members_read_their_own_locked_versions_of_a_shared_dependency() {
    let repo = Repo::new();
    repo.vendor("helper", "0.1.0", "pub struct OldThing;\n");
    repo.vendor("helper", "0.2.0", "pub struct NewThing;\n");
    let member = |name: &str, dependency: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{dependency}"
        )
    };
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"a\", \"b\"]\n"),
    );
    repo.write(
        "a/Cargo.toml",
        &member("a", "\n[dependencies]\nhelper = \"0.1\"\n"),
    );
    repo.write(
        "b/Cargo.toml",
        &member("b", "\n[dependencies]\nhelper = \"0.2\"\n"),
    );
    for file in ["src/lib.rs", "a/src/lib.rs", "b/src/lib.rs"] {
        repo.write(file, "");
    }
    repo.lock();
    repo.commit("both use their helper");
    repo.write("a/Cargo.toml", &member("a", ""));
    repo.write("b/Cargo.toml", &member("b", ""));
    repo.lock();
    repo.write(
        "README.md",
        "The `helper::OldThing` and `helper::NewThing` items.\n",
    );
    repo.commit("both drop helper");

    let rows: Vec<(String, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.5))
        .collect();
    assert_eq!(
        rows,
        [
            ("helper::NewThing".to_owned(), "helper::NewThing".to_owned()),
            ("helper::OldThing".to_owned(), "helper::OldThing".to_owned()),
        ]
    );
}

#[test]
fn items_of_a_dependency_head_no_longer_has_match_only_from_its_crate_root() {
    let repo = Repo::new();
    repo.vendor(
        "gone_dep",
        "1.0.0",
        "pub struct Widget;\nimpl Widget {\n    pub fn build() {}\n}\n",
    );
    repo.vendor("helper", "0.1.0", "pub struct OldThing;\n");
    repo.vendor("helper", "0.2.0", "pub struct NewThing;\n");
    repo.write(
        "Cargo.toml",
        &format!(
            "{PACKAGE}\n[workspace]\nmembers = [\"app\"]\n\n[dependencies]\nhelper = \"0.2\"\n"
        ),
    );
    repo.write(
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ngone_dep = \"1\"\nhelper = \"0.1\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.write("app/src/lib.rs", "");
    repo.lock();
    repo.commit("app with gone_dep and the old helper");
    repo.write(
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.lock();
    repo.write(
        "README.md",
        "`Widget`, `Widget::build`, `gone_dep::Widget::build`, `OldThing` and `helper::OldThing`.\n",
    );
    repo.commit("app drops both");

    let rows: Vec<(String, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.5))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "gone_dep::Widget::build".to_owned(),
                "gone_dep::Widget::build".to_owned()
            ),
            ("helper::OldThing".to_owned(), "OldThing".to_owned()),
            ("helper::OldThing".to_owned(), "helper::OldThing".to_owned())
        ]
    );
}

#[test]
fn a_live_dependency_built_as_an_rlib_or_dylib_keeps_its_names_alive() {
    for crate_type in ["rlib", "dylib"] {
        let repo = Repo::new();
        repo.write(
            "vendor/helper/Cargo.toml",
            &format!("[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\nname = \"helper\"\npath = \"src/lib.rs\"\ncrate-type = [\"{crate_type}\"]\n"),
        );
        repo.write("vendor/helper/src/lib.rs", "pub struct frame_tag;\n");
        // Marked as vendored, so only the dependency layer, not the tree's own index, reads it.
        repo.write("vendor/helper/.cargo-checksum.json", "{\"files\":{}}");
        repo.write(
            "Cargo.toml",
            &format!("{PACKAGE}\n[dependencies]\nhelper = {{ path = \"vendor/helper\" }}\n"),
        );
        repo.write(
            "src/lib.rs",
            "pub struct Frame {\n    pub frame_tag: u8,\n}\n",
        );
        repo.lock();
        repo.commit("own frame_tag");
        repo.write("src/lib.rs", "");
        repo.write("README.md", "`frame_tag`\n");
        repo.commit("drop Frame");

        assert_eq!(found_by_path(&repo), [], "{crate_type}");
    }
}

#[test]
fn a_dependency_keeps_the_names_of_a_file_it_includes_from_its_manifest_dir() {
    let repo = Repo::new();
    repo.write(
        "vendor/helper/Cargo.toml",
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write(
        "vendor/helper/src/lib.rs",
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/tag.rs\"));\n",
    );
    repo.write("vendor/helper/src/tag.rs", "pub struct frame_tag;\n");
    repo.write("vendor/helper/.cargo-checksum.json", "{\"files\":{}}");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = {{ path = \"vendor/helper\" }}\n"),
    );
    repo.write(
        "src/lib.rs",
        "pub struct Frame {\n    pub frame_tag: u8,\n}\n",
    );
    repo.lock();
    repo.commit("own frame_tag");
    repo.write("src/lib.rs", "");
    repo.write("README.md", "`frame_tag`\n");
    repo.commit("drop Frame");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_bare_name_in_a_data_example_names_only_serialized_spellings() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn gone() {}\n");
    repo.commit("start");
    repo.write("src/lib.rs", "pub fn kept() {}\n");
    repo.write("README.md", "```json\n{\"gone\": 1}\n```\n");
    repo.commit("drop gone");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_removed_entry_is_named_by_its_toml_key_not_its_bare_name() {
    let repo = Repo::new();
    repo.write(
        "vendor/helper/Cargo.toml",
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write("vendor/helper/src/lib.rs", "pub struct Thing;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = {{ path = \"vendor/helper\" }}\n"),
    );
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("with helper");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    std::fs::remove_dir_all(repo.path().join("vendor/helper")).unwrap();
    repo.write(
        "README.md",
        "The `helper` crate.\n\n```json\n{\"helper\": 1}\n```\n\n```toml\n[dependencies]\nhelper = \"1\"\n```\n",
    );
    repo.commit("drop helper");

    let rows: Vec<(String, String, usize)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.1, m.2))
        .collect();
    assert_eq!(rows, [("helper".to_owned(), "README.md".to_owned(), 9)]);
}

#[test]
fn a_rustdoc_page_link_to_a_single_item_names_nothing() {
    let repo = Repo::new();
    repo.vendor("Tool", "1.0.0", "pub struct Tool;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nTool = \"1\"\n"),
    );
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("with Tool");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    repo.write("README.md", "[Tool](struct.Tool.html)\n");
    repo.commit("drop Tool");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_path_spelled_from_a_live_crate_name_names_nothing_removed() {
    let repo = Repo::new();
    repo.vendor("widget", "1.0.0", "pub struct DepThing;\n");
    repo.write(
        "Cargo.toml",
        &format!(
            "{PACKAGE}\n[workspace]\nmembers = [\"widget\"]\n\n[dependencies]\nwidget = \"1\"\n"
        ),
    );
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.write("widget/src/lib.rs", "");
    repo.lock();
    repo.commit("with the widget dep");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"widget\"]\n"),
    );
    repo.write(
        "src/lib.rs",
        "/// Was `widget::Brandnew`.\npub fn kept() {}\n",
    );
    repo.lock();
    repo.commit("drop the widget dep");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_toml_dependency_key_naming_a_head_package_is_alive() {
    let repo = Repo::new();
    repo.vendor("widget", "0.1.0", "");
    let app = |dependency: &str, features: &str| {
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\n{features}\n\n[dev-dependencies]\n{dependency}\n"
        )
    };
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"widget\", \"app\"]\n",
    );
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.2.0\"\nedition = \"2021\"\n",
    );
    repo.write("widget/src/lib.rs", "");
    repo.write("app/Cargo.toml", &app("widget = \"0.1\"", "widget = []"));
    repo.write("app/src/lib.rs", "");
    repo.lock();
    repo.commit("app depends on a published widget");
    repo.write("app/Cargo.toml", &app("", ""));
    repo.lock();
    repo.write(
        "app/README.md",
        "```toml\n[dependencies]\nwidget = \"0.1\"\n```\n\nRun `cargo build --features widget`.\n",
    );
    repo.commit("app drops widget");

    let rows: Vec<(String, usize)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.2))
        .collect();
    assert_eq!(rows, [("widget".to_owned(), 6)]);
}

#[test]
fn a_rustdoc_url_is_read_from_its_item_not_its_directory() {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub struct Thing;\nimpl Thing {\n    pub fn old(&self) {}\n}\n",
    );
    repo.commit("start");
    repo.write("src/lib.rs", "pub fn kept() {}\n");
    repo.write("README.md", "[m](something/struct.Thing.html#method.old)\n");
    repo.commit("drop Thing");

    let rows: Vec<(String, String, usize, usize, Context)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.1, m.2, m.3, m.4))
        .collect();
    assert_eq!(
        rows,
        [(
            "fixture::Thing::old".to_owned(),
            "README.md".to_owned(),
            1,
            5,
            context(Source::Markdown, Kind::Link)
        )]
    );
}

#[test]
fn a_crate_relative_path_reads_only_from_its_own_crate() {
    let repo = Repo::new();
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"widget\"]\n"),
    );
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write("src/lib.rs", "pub fn gone() {}\n");
    repo.write("widget/src/lib.rs", "pub fn gone() {}\n");
    repo.commit("two gones");
    repo.write("src/lib.rs", "/// Was `crate::gone`.\npub fn kept() {}\n");
    repo.commit("drop the fixture gone");

    let rows: Vec<(String, String, usize, usize)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.1, m.2, m.3))
        .collect();
    assert_eq!(
        rows,
        [("fixture::gone".to_owned(), "src/lib.rs".to_owned(), 1, 10)]
    );
}

#[test]
fn an_item_a_head_macro_still_generates_is_not_reported() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub struct Bar;\n");
    repo.commit("start");
    let lib =
        "macro_rules! gen {\n    ($n:ident) => {\n        pub struct $n;\n    };\n}\ngen!(Bar);\n";
    repo.write(
        "src/lib.rs",
        &format!("{lib}/// Was `crate::Bar`.\npub fn kept() {{}}\n"),
    );
    repo.commit("drop Bar");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_field_of_a_struct_an_unknown_head_macro_may_generate_is_not_reported() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub struct A {\n    pub B: u8,\n}\n");
    repo.commit("start");
    repo.write(
        "src/lib.rs",
        "gen!(A);\npub struct A {\n}\n/// Was `crate::A::B`.\npub fn kept() {}\n",
    );
    repo.commit("drop B");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_member_a_workspace_proc_macro_applied_to_its_type_declares_is_not_reported() {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub struct Conn;\nimpl Conn {\n    pub fn establish() {}\n    pub fn gone() {}\n}\n\
         pub enum Wrapped {}\nimpl Wrapped {\n    pub fn inner() {}\n}\n\
         pub struct Plain;\nimpl Plain {\n    pub fn establish() {}\n}\n",
    );
    repo.commit("start");
    repo.write(
        "src/lib.rs",
        "#[proc_macro_derive(Connection, attributes(conn))]\n\
         pub fn derive_connection(input: TokenStream) -> TokenStream {\n    \
         quote! { impl Connection for #name { fn establish() {} } }.into()\n}\n\
         #[proc_macro_attribute]\npub fn wrap(input: TokenStream) -> TokenStream {\n    \
         quote! { impl #name { fn inner() {} } }.into()\n}\n\
         #[derive(Debug, crate::Connection)]\npub struct Conn;\n#[wrap]\npub enum Wrapped {}\n\
         pub struct Plain;\n\
         /// Was `crate::Conn::establish`, `crate::Conn::gone`, `crate::Wrapped::inner` and\n\
         /// `crate::Plain::establish`.\npub fn kept() {}\n",
    );
    repo.commit("derive Connection");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["fixture::Conn::gone", "fixture::Plain::establish"]);
}

#[test]
fn a_member_a_dependency_proc_macro_generates_is_not_reported() {
    let repo = Repo::new();
    repo.vendor("errs", "1.0.0", "pub use errs_impl::*;\n");
    repo.write(
        "vendor/errs-1.0.0/Cargo.toml",
        "[package]\nname = \"errs\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n\
         [dependencies]\nerrs-impl = \"1\"\n",
    );
    repo.vendor(
        "errs-impl",
        "1.0.0",
        "mod expand;\n#[proc_macro_derive(Error, attributes(error))]\n\
         pub fn derive_error(input: TokenStream) -> TokenStream { expand::derive(input) }\n",
    );
    repo.write(
        "vendor/errs-impl-1.0.0/src/expand.rs",
        "pub fn derive(input: TokenStream) -> TokenStream {\n    \
         quote! { impl Display for #name { fn fmt() {} } impl From<#source> for #name { fn from() {} } }\n}\n",
    );
    repo.vendor(
        "wrapping",
        "1.0.0",
        "#[proc_macro_attribute]\npub fn wrap(_: TokenStream, input: TokenStream) -> TokenStream {\n    \
         quote! { impl #name { fn inner() {} } }\n}\n",
    );
    for name in ["errs-impl", "wrapping"] {
        repo.write(
            &format!("vendor/{name}-1.0.0/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n\
                 [lib]\nproc-macro = true\n"
            ),
        );
    }
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nerrs = \"1\"\nwrapping = \"1\"\n"),
    );
    repo.write(
        "src/lib.rs",
        "pub enum Failure {}\nimpl Failure {\n    pub fn fmt() {}\n    pub fn from() {}\n    \
         pub fn inner() {}\n}\n\
         pub struct Wrapped;\nimpl Wrapped {\n    pub fn inner() {}\n}\n\
         pub struct Plain;\nimpl Plain {\n    pub fn fmt() {}\n}\n",
    );
    repo.lock();
    repo.commit("by hand");
    repo.write(
        "src/lib.rs",
        "#[derive(Debug, errs::Error)]\npub enum Failure {}\n\
         #[wrapping::wrap]\npub struct Wrapped;\npub struct Plain;\n\
         /// Was `Failure::fmt`, `Failure::from`, `Failure::inner`, `Wrapped::inner` and\n\
         /// `Plain::fmt`.\npub fn kept() {}\n",
    );
    repo.commit("generate them");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["fixture::Failure::inner", "fixture::Plain::fmt"]);
}

#[test]
fn a_method_a_dependency_blanket_impl_gives_a_type_is_not_reported() {
    let repo = Repo::new();
    repo.vendor(
        "streams-core",
        "1.0.0",
        "pub trait Stream {}\nmod ext {\n    use crate::Stream;\n    \
         pub trait StreamExt { fn merge(); }\n    \
         impl<T: ?Sized> StreamExt for T where T: Stream { fn merge() {} }\n}\n\
         pub use ext::StreamExt;\n",
    );
    repo.vendor(
        "streams",
        "1.0.0",
        "pub use streams_core::{Stream, StreamExt as Merging};\n",
    );
    repo.write(
        "vendor/streams-1.0.0/Cargo.toml",
        "[package]\nname = \"streams\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n\
         [dependencies]\nstreams-core = \"1\"\n",
    );
    repo.vendor(
        "tools",
        "1.0.0",
        "pub trait StreamExt { fn throttle(); }\n\
         impl<S: streams::Stream> StreamExt for S { fn throttle() {} }\n\
         pub trait Sorting { fn sorted(); }\nimpl<T: Iterator> Sorting for T { fn sorted() {} }\n\
         pub trait Chained { fn chained(); }\nimpl<T: Sorting> Chained for T { fn chained() {} }\n\
         pub trait Tap { fn tap(); }\nimpl<T: Sized> Tap for T { fn tap() {} }\n\
         pub trait Parallel { fn parallel(); }\n\
         impl<'a, T: 'a + ?Sized> Parallel for T where &'a T: Iterator { fn parallel() {} }\n\
         pub trait Turned<U> { fn turned(); }\n\
         impl<T, U: From<T>> Turned<U> for T { fn turned() {} }\n\
         trait Sealed { fn sealed(); }\nimpl<T> Sealed for T { fn sealed() {} }\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nstreams = \"1\"\ntools = \"1\"\n"),
    );
    let types = "pub struct Flow;\nimpl streams::Stream for Flow {}\n\
        pub struct Count;\nimpl Iterator for Count { type Item = u8; fn next(&mut self) -> Option<u8> { None } }\n";
    let methods = [
        "merge", "throttle", "sorted", "chained", "tap", "parallel", "turned", "sealed",
    ];
    let by_hand = methods.join("() {}\n    pub fn ");
    repo.write(
        "src/lib.rs",
        &format!(
            "{types}impl Flow {{\n    pub fn {by_hand}() {{}}\n}}\n\
             impl Count {{\n    pub fn {by_hand}() {{}}\n}}\n"
        ),
    );
    repo.lock();
    repo.commit("by hand");
    repo.write("src/lib.rs", types);
    let flow = methods.join("` and `Flow::");
    let count = methods.join("` and `Count::");
    repo.write(
        "README.md",
        &format!("`Flow::{flow}`\n\n`Count::{count}`\n"),
    );
    repo.commit("leave them to the dependencies");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(
        rows,
        [
            "fixture::Count::merge",
            "fixture::Count::parallel",
            "fixture::Count::sealed",
            "fixture::Count::throttle",
            "fixture::Count::turned",
            "fixture::Flow::chained",
            "fixture::Flow::parallel",
            "fixture::Flow::sealed",
            "fixture::Flow::sorted",
            "fixture::Flow::turned",
        ]
    );
}

/// The manifest of package `name` at 1.0.0 followed by `rest`.
fn manifest(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n{rest}")
}

/// A library quoting an impl with the method `name`.
fn quoting(name: &str) -> String {
    format!("pub fn expand() -> TokenStream {{ quote! {{ impl #name {{ fn {name}() {{}} }} }} }}\n")
}

/// The root of a proc-macro crate whose derive `Made` leaves its code to another library.
const DELEGATING: &str = "#[proc_macro_derive(Made)]\npub fn derive(_: TokenStream) -> TokenStream { helper::expand() }\n";

/// What is reported once `derive` replaces the hand-written `methods` of a type in `repo`.
fn reported_after_deriving(repo: &Repo, derive: &str, methods: &[&str]) -> Vec<String> {
    let by_hand = methods.join("() {}\n    pub fn ");
    repo.write(
        "src/lib.rs",
        &format!("pub struct Made;\nimpl Made {{\n    pub fn {by_hand}() {{}}\n}}\n"),
    );
    repo.lock();
    repo.commit("by hand");
    repo.write(
        "src/lib.rs",
        &format!("#[derive({derive})]\npub struct Made;\n"),
    );
    let mentions = methods.join("` and `Made::");
    repo.write("README.md", &format!("`Made::{mentions}`\n"));
    repo.commit("derive them");
    found_by_path(repo).into_iter().map(|m| m.0).collect()
}

#[test]
fn a_member_a_dependency_macro_leaves_to_a_helper_library_is_not_reported() {
    let repo = Repo::new();
    repo.vendor("quote", "1.0.0", "");
    let quote = "[dependencies]\nquote = \"1\"\n";
    let outside = repo.path().join("elsewhere.rs");
    let elsewhere = format!("[lib]\npath = {outside:?}\n{quote}");
    for (name, lib, rest) in [
        ("inner-core", quoting("nested"), quote),
        (
            "outer-core",
            quoting("direct"),
            "[dependencies]\nquote = \"1\"\ninner-core = \"1\"\n",
        ),
        ("runtime", quoting("unquoted"), ""),
        ("building", quoting("built"), quote),
        ("elsewhere", String::new(), elsewhere.as_str()),
        (
            "outer-macro",
            DELEGATING.to_owned(),
            "[lib]\nproc-macro = true\n[dependencies]\nelsewhere = \"1\"\nouter-core = \"1\"\nruntime = \"1\"\n\
             [build-dependencies]\nbuilding = \"1\"\n",
        ),
    ] {
        repo.vendor(name, "1.0.0", &lib);
        repo.write(
            &format!("vendor/{name}-1.0.0/Cargo.toml"),
            &manifest(name, rest),
        );
    }
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nouter-macro = \"1\"\n"),
    );
    repo.write("elsewhere.rs", &quoting("outside"));

    assert_eq!(
        reported_after_deriving(
            &repo,
            "outer_macro::Made",
            &["direct", "nested", "unquoted", "built", "outside"]
        ),
        [
            "fixture::Made::built",
            "fixture::Made::outside",
            "fixture::Made::unquoted"
        ]
    );
}

#[test]
fn a_member_a_workspace_macro_leaves_to_a_helper_library_is_not_reported() {
    let repo = Repo::new();
    repo.vendor("quote", "1.0.0", "");
    repo.vendor("shared-core", "1.0.0", &quoting("shared"));
    repo.write(
        "vendor/shared-core-1.0.0/Cargo.toml",
        &manifest("shared-core", "[dependencies]\nquote = \"1\"\n"),
    );
    repo.write(
        "Cargo.toml",
        &format!(
            "{PACKAGE}\n[workspace]\nmembers = [\"local-macro\", \"local-core\", \"unrelated\"]\n\n\
             [dependencies]\nlocal-macro = {{ path = \"local-macro\" }}\n"
        ),
    );
    for (name, lib, rest) in [
        (
            "local-macro",
            DELEGATING.to_owned(),
            "[lib]\nproc-macro = true\n[dependencies]\nlocal-core = { path = \"../local-core\" }\n\
             shared-core = \"1\"\n",
        ),
        (
            "local-core",
            quoting("local"),
            "[dependencies]\nquote = \"1\"\n",
        ),
        (
            "unrelated",
            quoting("other"),
            "[dependencies]\nquote = \"1\"\n",
        ),
    ] {
        repo.write(&format!("{name}/Cargo.toml"), &manifest(name, rest));
        repo.write(&format!("{name}/src/lib.rs"), &lib);
    }

    assert_eq!(
        reported_after_deriving(&repo, "local_macro::Made", &["local", "shared", "other"]),
        ["fixture::Made::other"]
    );
}

#[test]
fn a_member_a_standard_derive_provides_is_not_reported() {
    let repo = Repo::new();
    repo.write(
        "src/lib.rs",
        "pub struct Both;\nimpl Default for Both {\n    fn default() -> Self { Both }\n}\n\
         impl PartialEq for Both {\n    fn eq(&self, _: &Self) -> bool { true }\n    \
         fn ne(&self, _: &Self) -> bool { false }\n}\nimpl Both {\n    pub fn gone() {}\n}\n\
         pub enum Gated { A }\nimpl Clone for Gated {\n    fn clone(&self) -> Self { Gated::A }\n}\n\
         pub struct Plain;\nimpl Default for Plain {\n    fn default() -> Self { Plain }\n}\n\
         #[derive(Hash)]\npub struct Block {\n    pub hash: u64,\n}\n",
    );
    repo.commit("start");
    repo.write(
        "src/lib.rs",
        "#[derive(Debug, Default, std::cmp::PartialEq)]\npub struct Both;\n\
         #[cfg_attr(not(test), derive(Clone))]\npub enum Gated { A }\n\
         #[derive(Debug)]\npub struct Plain;\n#[derive(Hash)]\npub struct Block {}\n\
         /// Calls `Both::default().sql(...)`, `Both::eq`, `Both::ne`, `Both::gone`,\n\
         /// `Gated::clone`, `Plain::default` and the field `Block::hash`.\npub fn kept() {}\n",
    );
    repo.commit("derive the impls");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(
        rows,
        [
            "fixture::Block::hash",
            "fixture::Both::gone",
            "fixture::Plain::default"
        ]
    );
}

#[test]
fn a_generated_member_is_not_reported_through_an_alias_of_its_type() {
    let repo = Repo::new();
    let aliases = "pub use inner::{Conn, Seed as Renamed};\npub mod all {\n    \
                   pub use crate::inner::*;\n}\npub type Alias = inner::Seed;\n";
    repo.write(
        "src/lib.rs",
        &format!(
            "mod inner {{\n    pub struct Seed;\n    impl Default for Seed {{\n        \
             fn default() -> Self {{ Seed }}\n    }}\n    \
             impl Seed {{\n        pub fn gone() {{}}\n    }}\n    \
             pub struct Conn;\n    impl Conn {{\n        pub fn establish() {{}}\n    }}\n}}\n{aliases}"
        ),
    );
    repo.commit("start");
    repo.write(
        "src/lib.rs",
        &format!(
            "#[proc_macro_derive(Connection)]\n\
             pub fn derive_connection(input: TokenStream) -> TokenStream {{\n    \
             quote! {{ impl Connection for #name {{ fn establish() {{}} }} }}.into()\n}}\n\
             mod inner {{\n    #[derive(Default)]\n    pub struct Seed;\n    \
             #[derive(Connection)]\n    pub struct Conn;\n}}\n{aliases}\
             /// Calls `crate::Conn::establish`, `crate::Renamed::default`,\n\
             /// `crate::all::Seed::default`, `crate::Alias::default` and `crate::Alias::gone`.\n\
             pub fn kept() {{}}\n"
        ),
    );
    repo.commit("derive the impls");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["fixture::Alias::gone"]);
}

#[test]
fn a_relative_path_to_a_generated_member_is_alive_after_its_crate_was_renamed() {
    let repo = Repo::new();
    repo.write(
        "Cargo.toml",
        "[package]\nname = \"old_name\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write(
        "src/lib.rs",
        "pub struct Conn;\nimpl Conn {\n    pub fn establish() {}\n}\n",
    );
    repo.commit("start");
    repo.write("Cargo.toml", PACKAGE);
    repo.commit("rename the crate");
    repo.write(
        "src/lib.rs",
        "#[proc_macro_derive(Connection)]\n\
         pub fn derive_connection(input: TokenStream) -> TokenStream {\n    \
         quote! { impl Connection for #name { fn establish() {} } }.into()\n}\n\
         #[derive(Connection)]\npub struct Conn;\n/// Calls `Conn::establish`.\npub fn kept() {}\n",
    );
    repo.commit("derive Connection");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_module_a_dependency_macro_declares_is_indexed() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "#[macro_export]\nmacro_rules! declare {\n    ($name:ident) => {\n        pub mod $name;\n    };\n}\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
    );
    repo.write(
        "src/lib.rs",
        "pub mod old {\n    pub struct Mutex;\n}\n\nhelper::declare!(sync);\n",
    );
    repo.lock();
    repo.write("src/sync.rs", "pub struct Mutex;\npub struct Gone;\n");
    repo.commit("declared module");
    repo.write("src/lib.rs", "helper::declare!(sync);\n");
    repo.write("src/sync.rs", "pub struct Mutex;\n");
    repo.write("README.md", "`Mutex` and `fixture::sync::Gone`\n");
    repo.commit("drop old and Gone");

    let paths: Vec<String> = found_by_path(&repo).into_iter().map(|row| row.0).collect();
    assert_eq!(paths, ["fixture::sync::Gone"]);
}

/// The two spellings of `behavior`'s call to `flagmac`'s macro, by path and through an import.
const FLAGS_CALLS: [&str; 2] = [
    "flagmac::flags! {\n    pub struct Flags {\n        const INNOCUOUS;\n        const RETIRED;\n    }\n}\n",
    "use flagmac::flags;\n\nflags! {\n    pub struct Flags {\n        const INNOCUOUS;\n        const RETIRED;\n    }\n}\n",
];

/// A workspace whose members `a` and `b` depend on `behavior`, a vendored crate whose `Flags`
/// and its constants exist only as the expansion of `call`, a macro `behavior` takes from its
/// own dependency `flagmac`, as `bitflags::bitflags!` generates diesel's flags.
fn macro_generated_dependency(call: &str) -> Repo {
    let repo = Repo::new();
    repo.vendor(
        "flagmac",
        "1.0.0",
        "#[macro_export]\nmacro_rules! flags {\n    (pub struct $name:ident { $(const $flag:ident;)* }) => {\n        pub struct $name;\n        impl $name {\n            $(pub const $flag: u8 = 0;)*\n        }\n    };\n}\n",
    );
    repo.vendor("behavior", "1.0.0", call);
    repo.write(
        "vendor/behavior-1.0.0/Cargo.toml",
        "[package]\nname = \"behavior\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nflagmac = \"1\"\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"a\", \"b\"]\n"),
    );
    // `a` also names `flagmac` itself, so head's own dependencies define `flags!`.
    for (member, extra) in [("a", "flagmac = \"1\"\n"), ("b", "")] {
        repo.write(
            &format!("{member}/Cargo.toml"),
            &format!("[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nbehavior = \"1\"\n{extra}"),
        );
        repo.write(&format!("{member}/src/lib.rs"), "");
    }
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("both members use behavior");
    repo
}

#[test]
fn an_item_a_dependency_macro_generates_stays_alive_while_a_member_keeps_its_crate() {
    for call in FLAGS_CALLS {
        let repo = macro_generated_dependency(call);
        repo.write(
            "b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        repo.lock();
        repo.write(
            "README.md",
            "Register it with `behavior::Flags::INNOCUOUS`.\n",
        );
        repo.commit("b drops behavior");

        assert_eq!(found_by_path(&repo), [], "{call}");
    }
}

#[test]
fn an_item_a_removed_dependency_macro_generated_is_reported() {
    for call in FLAGS_CALLS {
        let repo = macro_generated_dependency(call);
        for member in ["a", "b"] {
            repo.write(
                &format!("{member}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"
                ),
            );
        }
        repo.lock();
        repo.write(
            "README.md",
            "Register it with `behavior::Flags::RETIRED`.\n",
        );
        repo.commit("drop behavior");

        let paths: Vec<String> = found_by_path(&repo).into_iter().map(|row| row.0).collect();
        assert!(
            paths.contains(&"behavior::Flags::RETIRED".to_owned()),
            "{call} {paths:?}"
        );
    }
}

/// Two versions of `helper` each define `make!` to call their own `inner!` through `$crate`,
/// and `user` calls `make!` of the version it depends on. Head's layer holds both versions
/// under the one crate name, and nothing `inner!` of the other version emits is `user`'s.
#[test]
fn a_crate_macro_calls_only_the_macros_of_its_own_package() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "#[macro_export]\nmacro_rules! make {\n    ($n:ident) => {\n        $crate::inner!(one $n);\n    };\n}\n\n#[macro_export]\nmacro_rules! inner {\n    (one $n:ident) => {\n        pub struct $n;\n    };\n    (two $n:ident) => {\n        pub struct Phantom;\n    };\n}\n",
    );
    repo.vendor(
        "helper",
        "2.0.0",
        "#[macro_export]\nmacro_rules! make {\n    ($n:ident) => {\n        $crate::inner!(two $n);\n    };\n}\n\n#[macro_export]\nmacro_rules! inner {\n    (two $n:ident) => {\n        pub struct $n;\n    };\n    (one $n:ident) => {\n        pub struct Phantom;\n    };\n}\n",
    );
    repo.vendor("user", "0.9.0", "pub struct Phantom;\n");
    repo.vendor("user", "1.0.0", "helper::make!(Thing);\n");
    repo.write(
        "vendor/user-1.0.0/Cargo.toml",
        "[package]\nname = \"user\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1\"\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"a\", \"b\", \"c\"]\n"),
    );
    let member = |name: &str, dependencies: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}"
        )
    };
    repo.write("a/Cargo.toml", &member("a", "user = \"1\"\n"));
    repo.write("b/Cargo.toml", &member("b", "helper = \"2\"\n"));
    repo.write("c/Cargo.toml", &member("c", "user = \"0.9\"\n"));
    for file in ["src/lib.rs", "a/src/lib.rs", "b/src/lib.rs", "c/src/lib.rs"] {
        repo.write(file, "");
    }
    repo.lock();
    repo.commit("c uses the old user");
    repo.write("c/Cargo.toml", &member("c", ""));
    repo.lock();
    repo.write("README.md", "`user::Thing` and `user::Phantom`\n");
    repo.commit("c drops user");

    let paths: Vec<String> = found_by_path(&repo).into_iter().map(|row| row.0).collect();
    assert_eq!(paths, ["user::Phantom"]);
}

#[test]
fn a_dependency_without_a_library_target_leaves_its_siblings_indexed() {
    let repo = Repo::new();
    repo.vendor("helper", "1.0.0", "pub struct Thing;\n");
    // Named to sort after `helper`, so the traversal reaches the proc-macro crate first.
    repo.vendor("zz_derive", "1.0.0", "");
    repo.write(
        "vendor/zz_derive-1.0.0/Cargo.toml",
        "[package]\nname = \"zz_derive\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[lib]\nproc-macro = true\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"a\", \"b\"]\n"),
    );
    let member = |name: &str, dependencies: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{dependencies}"
        )
    };
    repo.write(
        "a/Cargo.toml",
        &member("a", "\n[dependencies]\nhelper = \"1\"\nzz_derive = \"1\"\n"),
    );
    repo.write(
        "b/Cargo.toml",
        &member("b", "\n[dependencies]\nhelper = \"1\"\n"),
    );
    for file in ["src/lib.rs", "a/src/lib.rs", "b/src/lib.rs"] {
        repo.write(file, "");
    }
    repo.lock();
    repo.commit("both members use helper");
    repo.write("b/Cargo.toml", &member("b", ""));
    repo.lock();
    repo.write("README.md", "`helper::Thing`\n");
    repo.commit("b drops helper");

    assert_eq!(found_by_path(&repo), []);
}

#[test]
fn a_removed_entry_is_labeled_by_the_package_that_owned_it() {
    let repo = Repo::new();
    repo.vendor("helper", "1.0.0", "pub struct Thing;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"widget\"]\n"),
    );
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.write("widget/src/lib.rs", "");
    repo.lock();
    repo.commit("widget with helper");
    repo.write(
        "widget/Cargo.toml",
        "[package]\nname = \"widget\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.lock();
    repo.write(
        "widget/README.md",
        "Run `cargo add helper` for `helper::Thing`.\n",
    );
    repo.commit("drop helper");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let entry = report.groups.iter().find(|g| g.path == "helper").unwrap();
    assert_eq!(entry.kind, ItemKind::Dependency);
    assert_eq!(entry.member, Some("widget".to_owned()));
}

#[test]
fn an_item_several_removed_dependencies_provided_is_blamed_on_the_last_removal() {
    let repo = Repo::new();
    repo.vendor("helper", "1.0.0", "pub struct Thing;\n");
    let member = |name: &str, dependency: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{dependency}"
        )
    };
    let with_helper = "\n[dependencies]\nhelper = \"1\"\n";
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"a\", \"b\"]\n"),
    );
    repo.write("a/Cargo.toml", &member("a", with_helper));
    repo.write("b/Cargo.toml", &member("b", with_helper));
    for file in ["src/lib.rs", "a/src/lib.rs", "b/src/lib.rs"] {
        repo.write(file, "");
    }
    repo.lock();
    repo.commit("both use helper");
    repo.write("a/Cargo.toml", &member("a", ""));
    repo.lock();
    repo.commit("a drops helper");
    repo.write("b/Cargo.toml", &member("b", ""));
    repo.lock();
    repo.write("README.md", "`helper::Thing`\n");
    let last = repo.commit("b drops helper");

    for _ in 0..6 {
        let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
        let group = report
            .groups
            .iter()
            .find(|g| g.path == "helper::Thing")
            .unwrap();
        assert_eq!(
            group.removed_in,
            Some(refquiem::RemovedIn::Commit(last.clone()))
        );
    }
}

#[test]
fn a_path_the_workspace_removed_after_a_dependency_on_it_went_is_blamed_on_its_own_removal() {
    let repo = Repo::new();
    let app = |dependency: &str| {
        format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{dependency}")
    };
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"core_lib\", \"app\"]\nresolver = \"2\"\n",
    );
    repo.write(
        "core_lib/Cargo.toml",
        "[package]\nname = \"core_lib\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write("core_lib/src/lib.rs", "pub struct Thing;\n");
    repo.write(
        "app/Cargo.toml",
        &app("\n[dependencies]\ncore_lib = { path = \"../core_lib\" }\n"),
    );
    repo.write("app/src/lib.rs", "");
    repo.lock();
    repo.commit("app uses core_lib");
    repo.write("app/Cargo.toml", &app(""));
    repo.lock();
    repo.commit("app drops core_lib");
    repo.write("core_lib/src/lib.rs", "");
    repo.write("README.md", "`core_lib::Thing`\n");
    let last = repo.commit("core_lib drops Thing");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let group = report
        .groups
        .iter()
        .find(|g| g.path == "core_lib::Thing")
        .unwrap();
    assert_eq!(group.removed_in, Some(refquiem::RemovedIn::Commit(last)));
}

#[test]
fn a_module_public_on_one_cfg_branch_stays_public() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "macro_rules! cfg_a {\n    ($($i:item)*) => { $($i)* };\n}\nmacro_rules! cfg_b {\n    ($($i:item)*) => { $($i)* };\n}\ncfg_a! {\n    pub mod runtime {\n        pub struct Runtime;\n    }\n}\ncfg_b! {\n    pub(crate) mod runtime {\n        pub struct Runtime;\n    }\n}\nmod deep {\n    pub struct Deep;\n}\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
    );
    repo.write("src/lib.rs", "pub struct Runtime;\npub struct Deep;\n");
    repo.lock();
    repo.commit("start");
    repo.write("src/lib.rs", "");
    repo.write("README.md", "`Runtime` and `Deep`.\n");
    repo.commit("drop both");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["fixture::Deep"]);
}

#[test]
fn a_hyphenated_spelling_matches_a_name_with_underscores() {
    let repo = Repo::new();
    repo.vendor("helper_lib", "1.0.0", "pub struct Thing;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper_lib = \"1\"\n"),
    );
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("with helper_lib");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    repo.write("README.md", "Run `cargo add helper-lib`.\n");
    repo.commit("drop helper_lib");

    let rows: Vec<(String, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.5))
        .collect();
    assert_eq!(rows, [("helper_lib".to_owned(), "helper-lib".to_owned())]);
}

#[test]
fn a_public_reexport_keeps_the_path_it_shares_with_a_private_module() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "mod blank_out {\n    pub fn blank_out() {}\n    pub fn hidden_fn() {}\n}\npub use self::blank_out::blank_out;\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
    );
    repo.write(
        "src/lib.rs",
        "pub fn blank_out() {}\npub fn hidden_fn() {}\n",
    );
    repo.lock();
    repo.commit("start");
    repo.write("src/lib.rs", "");
    repo.write("README.md", "`blank_out` and `hidden_fn`.\n");
    repo.commit("drop both");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["fixture::hidden_fn"]);
}

#[test]
fn a_renamed_dependency_also_reads_under_its_crate_name() {
    let repo = Repo::new();
    repo.vendor("helper", "0.1.0", "pub struct OldThing;\n");
    repo.vendor(
        "helper",
        "0.2.0",
        "pub struct OldThing;\npub struct NewThing;\n",
    );
    let root = |dependency: &str| {
        format!("{PACKAGE}\n[workspace]\nmembers = [\"app\"]\n\n[dependencies]\n{dependency}\n")
    };
    repo.write("Cargo.toml", &root(""));
    repo.write(
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"0.2\"\n",
    );
    repo.write("src/lib.rs", "");
    repo.write("app/src/lib.rs", "");
    repo.lock();
    repo.commit("app with helper 0.2");
    repo.write(
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write(
        "Cargo.toml",
        &root("helper_01 = { package = \"helper\", version = \"0.1\" }"),
    );
    repo.lock();
    repo.write("README.md", "`helper::OldThing` and `helper::NewThing`.\n");
    repo.commit("the root renames the old helper");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["helper::NewThing"]);
}

#[test]
fn a_renamed_old_version_of_a_workspace_crate_keeps_nothing_of_it_alive() {
    let repo = Repo::new();
    repo.vendor("helper", "0.1.0", "pub struct Gone;\n");
    let app = |dependency: &str| {
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependency}\n"
        )
    };
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"helper\", \"app\"]\n",
    );
    repo.write(
        "helper/Cargo.toml",
        "[package]\nname = \"helper\"\nversion = \"0.2.0\"\nedition = \"2021\"\n",
    );
    repo.write("helper/src/lib.rs", "pub struct Gone;\n");
    repo.write("app/Cargo.toml", &app(""));
    repo.write("app/src/lib.rs", "");
    repo.lock();
    repo.commit("helper has Gone");
    repo.write("helper/src/lib.rs", "");
    repo.write(
        "app/Cargo.toml",
        &app("helper_old = { package = \"helper\", version = \"0.1\" }"),
    );
    repo.lock();
    repo.write("README.md", "`helper::Gone`.\n");
    repo.commit("Gone goes, an old helper stays");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["helper::Gone"]);
}

#[test]
fn a_scan_succeeds_when_a_default_target_directory_is_a_file() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn gone() {}\n");
    repo.write("examples", "not a directory\n");
    repo.commit("start");
    repo.write("src/lib.rs", "/// Was `fixture::gone`.\npub fn kept() {}\n");
    repo.commit("drop gone");

    let rows: Vec<(String, String, usize, usize)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.1, m.2, m.3))
        .collect();
    assert_eq!(
        rows,
        [("fixture::gone".to_owned(), "src/lib.rs".to_owned(), 1, 10)]
    );
}

#[test]
fn files_under_the_target_directory_of_the_working_tree_are_not_scanned() {
    let repo = Repo::new();
    repo.write(".gitignore", "");
    repo.write("src/lib.rs", "pub fn gone() {}\n");
    repo.commit("start");
    repo.write("src/lib.rs", "/// Was `fixture::gone`.\npub fn kept() {}\n");
    repo.write("target/debug/note.rs", "// `fixture::gone`.\n");
    repo.commit("drop gone");

    let rows: Vec<(String, String, usize, usize)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.1, m.2, m.3))
        .collect();
    assert_eq!(
        rows,
        [("fixture::gone".to_owned(), "src/lib.rs".to_owned(), 1, 10)]
    );
}

#[test]
fn files_under_the_target_directory_of_a_committed_head_are_not_scanned() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn gone() {}\n");
    let base = repo.commit("start");
    repo.write("src/lib.rs", "/// Was `fixture::gone`.\npub fn kept() {}\n");
    repo.write("target/debug/note.rs", "// `fixture::gone`.\n");
    // The fixture ignores `/target`, so the file is added explicitly to sit in the head commit.
    repo.git(&["add", "-f", "target/debug/note.rs"]);
    let head = repo.commit("drop gone");

    let mut options = refquiem::Options::new(repo.path().to_path_buf());
    options.range = refquiem::Range::Base {
        base,
        head: Some(head),
    };
    let report = refquiem::run(&options).unwrap();
    let rows: Vec<(String, String, usize, usize)> = report
        .groups
        .iter()
        .flat_map(|g| {
            g.mentions
                .iter()
                .map(|m| (g.path.clone(), m.file.clone(), m.line, m.column))
        })
        .collect();
    assert_eq!(
        rows,
        [("fixture::gone".to_owned(), "src/lib.rs".to_owned(), 1, 10)]
    );
}

#[test]
fn a_vocabulary_word_in_prose_is_not_reported_as_removed() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub struct Config;\n");
    repo.commit("start");
    repo.write("src/lib.rs", "pub struct Kept;\n");
    repo.write("README.md", "The Config was dropped. See `Config`.\n");
    repo.commit("drop Config");

    let rows: Vec<(String, String, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.1, m.5))
        .collect();
    assert_eq!(
        rows,
        [(
            "fixture::Config".to_owned(),
            "README.md".to_owned(),
            "Config".to_owned()
        )]
    );
}

#[test]
fn a_scan_from_a_subdirectory_resolves_the_workspace_at_the_repository_root() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub fn gone() {}\n");
    repo.commit("start");
    repo.write("src/lib.rs", "/// Was `fixture::gone`.\npub fn kept() {}\n");
    repo.write("sub/keep.txt", "kept\n");
    repo.commit("drop gone");

    let options = refquiem::Options::new(repo.path().join("sub"));
    let report = refquiem::run(&options).unwrap();
    let rows: Vec<(String, String, usize, usize)> = report
        .groups
        .iter()
        .flat_map(|g| {
            g.mentions
                .iter()
                .map(|m| (g.path.clone(), m.file.clone(), m.line, m.column))
        })
        .collect();
    assert_eq!(
        rows,
        [("fixture::gone".to_owned(), "src/lib.rs".to_owned(), 1, 10)]
    );
}

#[test]
fn a_workspace_in_a_subdirectory_is_exported_at_the_export_root() {
    let repo = Repo::new();
    repo.vendor("helper", "1.0.0", "pub struct mac;\n");
    repo.write(
        "ws/Cargo.toml",
        "[package]\nname = \"ws\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1\"\n",
    );
    repo.write("ws/src/lib.rs", "pub struct Frame {\n    pub mac: u8,\n}\n");
    repo.commit("ws with helper");
    repo.write("ws/src/lib.rs", "");
    repo.write("ws/README.md", "`mac`\n");
    repo.commit("drop Frame");

    let options = refquiem::Options::new(repo.path().join("ws"));
    let report = refquiem::run(&options).unwrap();
    assert_eq!(report.groups.len(), 0);
}

#[test]
fn a_removed_crate_name_counts_only_where_it_acts_as_a_dependency() {
    let repo = Repo::new();
    repo.vendor("tower", "0.4.0", "pub struct Service;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\ntower = \"0.4\"\n"),
    );
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("with tower");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    repo.write(
        "README.md",
        "[docs](https://docs.rs/tower), the `tower` crate, `cargo add tower`, `cargo update -p tower`.\n[page](https://docs.rs/tower/0.4.0/tower/fn.gone.html)\n\n```toml\n[dependencies]\ntower = \"0.4\"\n```\n",
    );
    repo.commit("drop tower");

    let rows: Vec<(String, usize, usize, String)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.0, m.2, m.3, m.5))
        .collect();
    let row = |line, column| ("tower".to_owned(), line, column, "tower".to_owned());
    let page = (
        "tower".to_owned(),
        2,
        8,
        "https://docs.rs/tower/0.4.0/tower/fn.gone.html".to_owned(),
    );
    assert_eq!(rows, [row(1, 62), row(1, 87), page, row(6, 1)]);
    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let kinds: Vec<ItemKind> = report.groups.iter().map(|g| g.kind).collect();
    assert_eq!(kinds, [ItemKind::Dependency]);
}

#[test]
fn cargo_add_names_every_crate_up_to_its_first_flag_or_punctuation() {
    let repo = Repo::new();
    repo.vendor("tower", "0.4.0", "pub struct Service;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\ntower = \"0.4\"\n"),
    );
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("with tower");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    repo.write(
        "README.md",
        "`cargo add tower@0.4 tower -F x tower`\n\nRun cargo add tower, then tower.\n\n`cargo address tower`\n",
    );
    repo.commit("drop tower");

    let rows: Vec<(usize, usize)> = found_by_path(&repo)
        .into_iter()
        .map(|m| (m.2, m.3))
        .collect();
    assert_eq!(rows, [(1, 12), (1, 22), (3, 15)]);
}

#[test]
fn a_reexported_dependency_item_keeps_its_members_alive_under_the_alias() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "pub struct Request;\nimpl Request {\n    pub fn new() {}\n}\npub mod shapes {\n    pub struct Circle;\n    impl Circle {\n        pub fn area() {}\n    }\n}\n",
    );
    let manifest = format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n");
    repo.write("Cargo.toml", &manifest);
    repo.write(
        "src/lib.rs",
        "pub struct Request;\nimpl Request {\n    pub fn new() {}\n    pub fn gone() {}\n}\npub mod shapes {\n    pub struct Circle;\n    impl Circle {\n        pub fn area() {}\n    }\n}\n",
    );
    repo.lock();
    repo.commit("own request and shapes");
    repo.write(
        "src/lib.rs",
        "pub use helper;\npub use helper::{Request};\npub mod shapes {\n    pub use helper::shapes::*;\n}\n",
    );
    repo.write(
        "README.md",
        "`fixture::Request::new`, `fixture::shapes::Circle::area` and `fixture::Request::gone`.\n",
    );
    repo.commit("re-export the helper's");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.5).collect();
    assert_eq!(rows, ["fixture::Request::gone"]);
}

#[test]
fn a_renamed_reexport_of_a_dependency_enum_keeps_its_variants_alive_from_any_module() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "pub enum GeneratedPath {\n    Direct,\n    Courier,\n}\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
    );
    repo.write(
        "src/lib.rs",
        "//! Settles as [`SettlePath::Courier`](crate::paths::SettlePath::Courier).\n\npub mod paths;\n",
    );
    repo.write(
        "src/paths.rs",
        "pub enum SettlePath {\n    Direct,\n    Courier,\n    Restore,\n}\n",
    );
    repo.lock();
    repo.commit("own settle path");
    repo.write(
        "src/paths.rs",
        "pub use helper::GeneratedPath as SettlePath;\n",
    );
    repo.write(
        "README.md",
        "`paths::SettlePath::Direct` and `SettlePath::Restore`\n",
    );
    repo.commit("re-export the helper's");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.5).collect();
    assert_eq!(rows, ["SettlePath::Restore"]);
}

/// The paths `readme` names that a crate dropping `base` for `head`, which re-exports the
/// items of a `helper` dependency, reports.
fn reported_after_reexporting_helper(base: &str, head: &str, readme: &str) -> Vec<String> {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "pub enum GeneratedPath {\n    Direct,\n    Courier,\n}\nimpl GeneratedPath {\n    pub fn label(&self) {}\n}\npub mod shapes {\n    pub struct Circle;\n    impl Circle {\n        pub fn area() {}\n    }\n    pub mod deep {\n        pub struct Square;\n    }\n}\n",
    );
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
    );
    repo.write("src/lib.rs", base);
    repo.lock();
    repo.commit("own items");
    repo.write("src/lib.rs", head);
    repo.write("README.md", readme);
    repo.commit("re-export the helper's");
    found_by_path(&repo).into_iter().map(|m| m.5).collect()
}

const OWN_SETTLE_PATH: &str = "pub enum SettlePath {\n    Direct,\n    Courier,\n    Restore,\n}\nimpl SettlePath {\n    pub fn label(&self) {}\n}\n";

#[test]
fn a_glob_over_a_module_renaming_a_dependency_item_keeps_its_members_alive() {
    let rows = reported_after_reexporting_helper(
        OWN_SETTLE_PATH,
        "//! [`SettlePath::Courier`](crate::SettlePath::Courier)\nmod paths {\n    pub use helper::GeneratedPath as SettlePath;\n}\npub use paths::*;\n",
        "`fixture::SettlePath::label` and `fixture::SettlePath::Restore`\n",
    );
    assert_eq!(rows, ["fixture::SettlePath::Restore"]);
}

#[test]
fn a_chained_rename_of_a_dependency_item_keeps_its_members_alive() {
    let rows = reported_after_reexporting_helper(
        OWN_SETTLE_PATH,
        "mod inner {\n    pub use helper::GeneratedPath as Inner;\n}\npub use inner::Inner as SettlePath;\n",
        "`fixture::SettlePath::Courier`, `SettlePath::label` and `SettlePath::Restore`\n",
    );
    assert_eq!(rows, ["SettlePath::Restore"]);
}

#[test]
fn a_renamed_module_holding_a_dependency_reexport_keeps_its_members_alive() {
    let rows = reported_after_reexporting_helper(
        &format!("pub mod m {{\n{OWN_SETTLE_PATH}}}\n"),
        "mod inner {\n    pub use helper::GeneratedPath as SettlePath;\n}\npub use inner as m;\n",
        "`fixture::m::SettlePath::Courier`, `m::SettlePath::label` and `m::SettlePath::Restore`\n",
    );
    assert_eq!(rows, ["m::SettlePath::Restore"]);
}

#[test]
fn a_glob_of_a_reexported_dependency_module_keeps_its_items_alive() {
    let rows = reported_after_reexporting_helper(
        "pub struct Circle;\nimpl Circle {\n    pub fn area() {}\n    pub fn radius() {}\n}\npub mod deep {\n    pub struct Square;\n}\n",
        "mod a {\n    pub use helper::shapes as forms;\n}\npub use a::forms::*;\n",
        "`fixture::Circle::area`, `fixture::deep::Square` and `fixture::Circle::radius`\n",
    );
    assert_eq!(rows, ["fixture::Circle::radius"]);
}

#[test]
fn a_glob_reexport_of_a_dependency_keeps_its_items_alive_from_any_module() {
    let rows = reported_after_reexporting_helper(
        "pub mod paths {\n    pub enum GeneratedPath {\n        Direct,\n        Courier,\n        Restore,\n    }\n    impl GeneratedPath {\n        pub fn label(&self) {}\n    }\n    pub mod shapes {\n        pub mod deep {\n            pub struct Square;\n        }\n    }\n}\n",
        "pub mod paths {\n    pub use helper::*;\n}\n",
        "`paths::GeneratedPath::Courier`, `paths::GeneratedPath::label`, `paths::shapes::deep::Square` and `paths::GeneratedPath::Restore`\n",
    );
    assert_eq!(rows, ["paths::GeneratedPath::Restore"]);
}

#[test]
fn a_bare_name_goes_to_a_workspace_item_before_a_dependency_item() {
    let repo = Repo::new();
    repo.vendor("able", "0.1.0", "pub struct Gadget;\n");
    repo.vendor("able", "0.2.0", "");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[workspace]\nmembers = [\"app\"]\n\n[dependencies]\nable = \"0.2\"\n"),
    );
    let app = |dependency: &str| {
        format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{dependency}")
    };
    repo.write("app/Cargo.toml", &app("\n[dependencies]\nable = \"0.1\"\n"));
    repo.write("app/src/lib.rs", "");
    repo.write("src/lib.rs", "pub struct Gadget;\n");
    repo.lock();
    repo.commit("both have a Gadget");
    repo.write("src/lib.rs", "");
    repo.commit("fixture drops Gadget");
    repo.write("app/Cargo.toml", &app(""));
    repo.lock();
    // A member owning neither candidate leaves the choice to the workspace rule.
    repo.write("app/README.md", "`Gadget`\n");
    repo.commit("app drops the old able");

    let rows: Vec<String> = found_by_path(&repo).into_iter().map(|m| m.0).collect();
    assert_eq!(rows, ["fixture::Gadget"]);
}

#[test]
fn a_removed_dependency_and_its_items_are_reported_from_qualified_and_toml_names() {
    let repo = Repo::new();
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = {{ path = \"vendor/helper\" }}\n"),
    );
    repo.write(
        "vendor/helper/Cargo.toml",
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    repo.write("vendor/helper/src/lib.rs", "pub struct Thing;\n");
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("with helper");
    repo.write("Cargo.toml", PACKAGE);
    repo.lock();
    std::fs::remove_dir_all(repo.path().join("vendor/helper")).unwrap();
    repo.write("README.md", "The `helper` crate and its `helper::Thing` item.\n\n```toml\n[dependencies]\nhelper = \"1\"\n```\n");
    repo.commit("drop helper");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let groups: Vec<(&str, ItemKind)> = report
        .groups
        .iter()
        .map(|g| (g.path.as_str(), g.kind))
        .collect();
    assert_eq!(
        groups,
        [
            ("helper", ItemKind::Dependency),
            ("helper::Thing", ItemKind::Struct),
        ]
    );
}

#[test]
fn dependency_trait_members_follow_the_traits_public_reachability() {
    let method = "fn retired_probe_842(&self);";
    for (declaration, inherent, stale) in [
        (format!("trait Hidden {{ {method} }}"), "", true),
        (
            format!("trait Hidden {{ {method} }}\npub fn Hidden() {{}}"),
            "",
            true,
        ),
        (format!("pub trait Hidden {{ {method} }}"), "", false),
        (
            format!("mod inner {{ pub trait Hidden {{ {method} }} }}\nuse inner::Hidden;"),
            "",
            true,
        ),
        (
            format!("mod inner {{ pub trait Hidden {{ {method} }} }}\npub use inner::Hidden;"),
            "",
            false,
        ),
        (
            format!(
                "mod inner {{ pub trait Original {{ {method} }} }}\npub use inner::Original as Exported;\nuse Exported as Hidden;"
            ),
            "",
            false,
        ),
        (
            format!(
                "mod inner {{ pub trait Original {{ {method} }} }}\npub use inner::*;\nuse Original as Hidden;"
            ),
            "",
            false,
        ),
        (
            format!("trait Hidden {{ {method} }}"),
            "impl Widget { pub fn retired_probe_842(&self) {} }",
            false,
        ),
    ] {
        let repo = Repo::new();
        repo.vendor(
            "helper",
            "1.0.0",
            &format!("pub struct Widget;\n{declaration}\nimpl Hidden for Widget {{ fn retired_probe_842(&self) {{}} }}\n{inherent}\n"),
        );
        repo.write(
            "Cargo.toml",
            &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
        );
        repo.write(
            "src/lib.rs",
            "pub struct Local;\nimpl Local { pub fn retired_probe_842(&self) {} }\n",
        );
        repo.lock();
        repo.commit("method");
        repo.write("src/lib.rs", "pub struct Local;\n");
        repo.write("README.md", "`retired_probe_842`\n");
        repo.commit("remove method");

        let rows: Vec<String> = found_by_path(&repo).into_iter().map(|row| row.0).collect();
        let expected = if stale {
            vec!["fixture::Local::retired_probe_842".to_owned()]
        } else {
            Vec::new()
        };
        assert_eq!(rows, expected, "{declaration}");
    }
}

#[test]
fn explicit_package_identity_keeps_a_custom_library_under_the_dependency_key() {
    let repo = Repo::new();
    let manifest = format!("{PACKAGE}\n[workspace]\nexclude = [\"vendor/helper\"]\n");
    repo.write(
        "Cargo.toml",
        &format!("{manifest}\n[dependencies]\nhelper = {{ package = \"helper\", path = \"vendor/helper\" }}\n"),
    );
    repo.write(
        "vendor/helper/Cargo.toml",
        "[package]\nname = \"helper\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[lib]\nname = \"custom_helper\"\n\n[workspace]\n",
    );
    repo.write("vendor/helper/src/lib.rs", "pub struct RetiredProbe842;\n");
    repo.write("src/lib.rs", "");
    repo.lock();
    repo.commit("explicit package with a custom library name");
    repo.write("Cargo.toml", &manifest);
    std::fs::remove_dir_all(repo.path().join("vendor")).unwrap();
    repo.lock();
    repo.write("README.md", "`helper::RetiredProbe842`\n");
    repo.commit("drop the dependency");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let groups: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(groups, [("helper::RetiredProbe842", ItemKind::Struct)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn only_public_dependency_fields_claim_removed_local_names() {
    for (visibility, expected) in [("", vec!["fixture::retired_probe_842"]), ("pub ", vec![])] {
        let repo = Repo::new();
        repo.vendor(
            "helper",
            "1.0.0",
            &format!("pub struct Live {{ {visibility}retired_probe_842: u8 }}\n"),
        );
        repo.write(
            "Cargo.toml",
            &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
        );
        repo.write("src/lib.rs", "pub fn retired_probe_842() {}\n");
        repo.lock();
        repo.commit("local function and dependency fields");
        repo.write("src/lib.rs", "");
        repo.write("README.md", "`retired_probe_842`\n");
        repo.commit("drop the local function");

        let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
        let paths: Vec<_> = report
            .groups
            .iter()
            .map(|group| group.path.as_str())
            .collect();
        assert_eq!(paths, expected, "{visibility:?}");
    }
}

#[test]
fn a_known_library_root_is_not_attributed_to_a_removed_dependency() {
    let repo = Repo::new();
    repo.vendor("helper", "0.1.0", "");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}[lib]\nname = \"live_root\"\n[dependencies]\nlive_root = {{ package = \"helper\", version = \"0.1\" }}\n"),
    );
    repo.write("src/lib.rs", "pub fn retired_probe842() {}\n");
    repo.lock();
    repo.commit("dependency");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}[lib]\nname = \"live_root\"\n"),
    );
    repo.write("src/lib.rs", "");
    repo.write(
        "README.md",
        "`live_root::unknown_in_the_index` and `live_root::retired_probe842`.\n",
    );
    repo.lock();
    repo.commit("remove dependency and function");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("live_root::retired_probe842", ItemKind::Function)]);
}

#[test]
fn an_excluded_path_dependency_shares_workspace_package_identity() {
    let repo = Repo::new();
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"client\", \"app\"]\nexclude = [\"web\"]\nresolver = \"2\"\n",
    );
    repo.write(
        "client/Cargo.toml",
        "[package]\nname = \"fixture-client\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    repo.write("client/src/lib.rs", "pub struct RetiredProbe;\n");
    repo.write(
        "app/Cargo.toml",
        "[package]\nname = \"fixture-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-client = { path = \"../client\" }\nfixture-web = { path = \"../web\" }\n",
    );
    repo.write("app/src/lib.rs", "");
    repo.write(
        "web/Cargo.toml",
        "[package]\nname = \"fixture-web\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nfixture-client = { path = \"../client\" }\n",
    );
    repo.write("web/src/lib.rs", "pub struct WebMarker;\n");
    repo.lock();
    repo.commit("workspace and excluded web crate");
    repo.write("client/src/lib.rs", "pub struct Kept;\n");
    repo.write(
        "README.md",
        "`fixture_client::RetiredProbe` and `fixture_web::WebMarker`.\n",
    );
    repo.commit("remove client probe");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture_client::RetiredProbe", ItemKind::Struct)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn an_absolute_path_dependency_shares_the_member_package_identity() {
    let repo = Repo::new();
    let core = toml::Value::String(repo.path().join("fixture-core").display().to_string());
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"fixture-core\", \"fixture-app\"]\nresolver = \"2\"\n",
    );
    repo.write(
        "fixture-core/Cargo.toml",
        "[package]\nname = \"fixture-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    repo.write("fixture-core/src/lib.rs", "pub struct RetiredProbe;\n");
    repo.write(
        "fixture-app/Cargo.toml",
        &format!(
            "[package]\nname = \"fixture-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-core = {{ path = {core} }}\n"
        ),
    );
    repo.write("fixture-app/src/lib.rs", "");
    repo.lock();
    repo.commit("an absolute path to the core member");
    repo.write("fixture-core/src/lib.rs", "pub struct Kept;\n");
    repo.write("README.md", "`fixture_core::RetiredProbe`.\n");
    repo.commit("drop the probe");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture_core::RetiredProbe", ItemKind::Struct)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn an_excluded_dependency_preserves_a_transitive_reexport() {
    let repo = Repo::new();
    repo.vendor(
        "helper",
        "1.0.0",
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} }\n",
    );
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"fixture-core\", \"fixture-app\"]\nexclude = [\"fixture-web\"]\nresolver = \"2\"\n",
    );
    repo.write(
        "fixture-core/Cargo.toml",
        "[package]\nname = \"fixture-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    repo.write("fixture-core/src/lib.rs", "pub struct CoreMarker;\n");
    repo.write(
        "fixture-app/Cargo.toml",
        "[package]\nname = \"fixture-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-web = { path = \"../fixture-web\" }\n",
    );
    repo.write(
        "fixture-app/src/lib.rs",
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} pub fn gone() {} }\n",
    );
    repo.write(
        "fixture-web/Cargo.toml",
        "[package]\nname = \"fixture-web\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nfixture-core = { path = \"../fixture-core\" }\nhelper = \"1\"\n",
    );
    repo.write("fixture-web/src/lib.rs", "pub use helper::SharedProbe;\n");
    repo.lock();
    repo.commit("local methods");
    repo.write(
        "fixture-app/src/lib.rs",
        "pub use fixture_web::SharedProbe;\n",
    );
    repo.write(
        "README.md",
        "`fixture_app::SharedProbe::kept` and `fixture_app::SharedProbe::gone`.\n",
    );
    repo.commit("public dependency methods");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture_app::SharedProbe::gone", ItemKind::Method)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn a_sibling_crate_pointing_back_at_a_subdirectory_workspace_member() {
    let repo = Repo::new();
    repo.write(
        "ws/Cargo.toml",
        "[workspace]\nmembers = [\"fixture-core\", \"fixture-app\"]\n",
    );
    repo.write(
        "ws/fixture-core/Cargo.toml",
        "[package]\nname = \"fixture-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    repo.write("ws/fixture-core/src/lib.rs", "pub struct RetiredProbe;\n");
    repo.write(
        "ws/fixture-app/Cargo.toml",
        "[package]\nname = \"fixture-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-core = { path = \"../fixture-core\" }\nfixture-side = { path = \"../../side\" }\n",
    );
    repo.write("ws/fixture-app/src/lib.rs", "");
    repo.write(
        "side/Cargo.toml",
        "[package]\nname = \"fixture-side\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nfixture-core = { path = \"../ws/fixture-core\" }\n",
    );
    repo.write("side/src/lib.rs", "");
    assert!(
        std::process::Command::new("cargo")
            .args([
                "generate-lockfile",
                "--offline",
                "--quiet",
                "--manifest-path",
                "ws/Cargo.toml",
            ])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    repo.commit("the workspace and its sibling crate");
    repo.write("ws/fixture-core/src/lib.rs", "pub struct Kept;\n");
    repo.write("ws/README.md", "`fixture_core::RetiredProbe`.\n");
    repo.commit("drop the probe");

    let report = refquiem::run(&refquiem::Options::new(repo.path().join("ws"))).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture_core::RetiredProbe", ItemKind::Struct)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn an_external_workspace_preserves_transitive_apis_inheritance_and_member_identity() {
    let repo = Repo::new();
    let outer = tempfile::tempdir().unwrap();
    let core = toml::Value::String(repo.path().join("fixture-core").display().to_string());
    let owner = toml::Value::String(outer.path().display().to_string());
    let outer_path = toml::Value::String(outer.path().join("wrapper").display().to_string());
    let owner_manifest = format!(
        "[workspace]\nmembers = [\"wrapper\", \"leaf\"]\nresolver = \"2\"\n\n[workspace.package]\nversion = \"0.0.0\"\n\n[workspace.dependencies]\nfixture-core = {{ path = {core} }}\n",
    );
    let outer_manifest = format!(
        "[package]\nname = \"fixture-outer\"\nversion.workspace = true\nedition = \"2021\"\nworkspace = {owner}\n\n[dependencies]\nfixture-core.workspace = true\nfixture-leaf = {{ path = \"../leaf\" }}\n",
    );
    let leaf_manifest =
        "[package]\nname = \"fixture-leaf\"\nversion.workspace = true\nedition = \"2021\"\n";
    std::fs::create_dir_all(outer.path().join("wrapper/src")).unwrap();
    std::fs::create_dir_all(outer.path().join("leaf/src")).unwrap();
    std::fs::write(outer.path().join("Cargo.toml"), &owner_manifest).unwrap();
    std::fs::write(outer.path().join("wrapper/Cargo.toml"), &outer_manifest).unwrap();
    std::fs::write(
        outer.path().join("wrapper/src/lib.rs"),
        "pub use fixture_leaf::SharedProbe;\n",
    )
    .unwrap();
    std::fs::write(outer.path().join("leaf/Cargo.toml"), leaf_manifest).unwrap();
    std::fs::write(
        outer.path().join("leaf/src/lib.rs"),
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} }\n",
    )
    .unwrap();
    let root_manifest =
        "[workspace]\nmembers = [\"fixture-core\", \"fixture-app\"]\nresolver = \"2\"\n";
    let app_manifest = format!(
        "[package]\nname = \"fixture-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-outer = {{ path = {outer_path} }}\n",
    );
    repo.write("Cargo.toml", root_manifest);
    repo.write(
        "fixture-core/Cargo.toml",
        "[package]\nname = \"fixture-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    repo.write("fixture-core/src/lib.rs", "pub struct CoreMarker;\n");
    repo.write("fixture-app/Cargo.toml", &app_manifest);
    repo.write(
        "fixture-app/src/lib.rs",
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} pub fn gone() {} }\n",
    );
    repo.lock();
    repo.commit("local methods");
    let lockfile = std::fs::read(repo.path().join("Cargo.lock")).unwrap();
    repo.write(
        "fixture-app/src/lib.rs",
        "pub use fixture_outer::SharedProbe;\n",
    );
    repo.write(
        "README.md",
        "`fixture_app::SharedProbe::kept` and `fixture_app::SharedProbe::gone`.\n",
    );
    repo.commit("public external dependency methods");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture_app::SharedProbe::gone", ItemKind::Method)]);
    assert_eq!(report.skipped, []);
    for (path, expected) in [
        (repo.path().join("Cargo.toml"), root_manifest.as_bytes()),
        (
            repo.path().join("fixture-app/Cargo.toml"),
            app_manifest.as_bytes(),
        ),
        (repo.path().join("Cargo.lock"), lockfile.as_slice()),
        (outer.path().join("Cargo.toml"), owner_manifest.as_bytes()),
        (
            outer.path().join("wrapper/Cargo.toml"),
            outer_manifest.as_bytes(),
        ),
        (
            outer.path().join("leaf/Cargo.toml"),
            leaf_manifest.as_bytes(),
        ),
    ] {
        assert_eq!(
            std::fs::read(&path).unwrap(),
            expected,
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_committed_head_reads_local_dependency_manifests_and_apis_from_the_snapshot() {
    let repo = Repo::new();
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"fixture-core\", \"fixture-app\"]\nexclude = [\"fixture-web\"]\nresolver = \"2\"\n",
    );
    repo.write(
        "fixture-core/Cargo.toml",
        "[package]\nname = \"fixture-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    );
    repo.write("fixture-core/src/lib.rs", "pub struct CoreMarker;\n");
    repo.write(
        "fixture-app/Cargo.toml",
        "[package]\nname = \"fixture-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-web = { path = \"../fixture-web\" }\n",
    );
    let local_api =
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} pub fn gone() {} }\n";
    repo.write("fixture-app/src/lib.rs", local_api);
    let web_manifest = "[package]\nname = \"fixture-web\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nfixture-core = { path = \"../fixture-core\" }\n";
    repo.write("fixture-web/Cargo.toml", web_manifest);
    repo.write(
        "fixture-web/src/lib.rs",
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} }\n",
    );
    repo.lock();
    let base = repo.commit("local methods");
    repo.write(
        "fixture-app/src/lib.rs",
        "pub use fixture_web::SharedProbe;\n",
    );
    repo.write(
        "README.md",
        "`fixture_app::SharedProbe::kept` and `fixture_app::SharedProbe::gone`.\n",
    );
    let head = repo.commit("public dependency methods");
    repo.write(
        "fixture-web/Cargo.toml",
        &web_manifest.replace("0.0.0", "1.0.0"),
    );
    repo.write("fixture-web/src/lib.rs", local_api);

    let mut options = refquiem::Options::new(repo.path().to_path_buf());
    options.range = refquiem::Range::Base {
        base,
        head: Some(head),
    };
    let report = refquiem::run(&options).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture_app::SharedProbe::gone", ItemKind::Method)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn external_package_ownership_preserves_member_identity_and_public_apis() {
    for owner in ["self", "standalone", "excluded"] {
        let repo = Repo::new();
        let external = Repo::new();
        external.write("src/lib.rs", "pub struct ParentMarker;\n");
        if owner == "excluded" {
            external.write(
                "Cargo.toml",
                "[workspace]\nexclude = [\"local\"]\nresolver = \"2\"\n",
            );
        }
        let core = toml::Value::String(repo.path().join("core").display().to_string());
        let dependency = toml::Value::String(external.path().join("local").display().to_string());
        let workspace = if owner == "self" {
            "\n[workspace]\n"
        } else {
            ""
        };
        external.write(
            "local/Cargo.toml",
            &format!(
                "[package]\nname = \"fixture-outer\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nfixture-core = {{ path = {core} }}\n{workspace}"
            ),
        );
        external.write(
            "local/src/lib.rs",
            "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} }\n",
        );
        repo.write(
            "Cargo.toml",
            &format!(
                "{PACKAGE}\n[workspace]\nmembers = [\"core\"]\nresolver = \"2\"\n\n[dependencies]\nfixture-outer = {{ path = {dependency} }}\n"
            ),
        );
        repo.write(
            "core/Cargo.toml",
            "[package]\nname = \"fixture-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
        );
        repo.write("core/src/lib.rs", "pub struct CoreMarker;\n");
        repo.write(
            "src/lib.rs",
            "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} pub fn gone() {} }\n",
        );
        repo.lock();
        repo.commit("local methods");
        repo.write("src/lib.rs", "pub use fixture_outer::SharedProbe;\n");
        repo.write(
            "README.md",
            "`fixture::SharedProbe::kept` and `fixture::SharedProbe::gone`.\n",
        );
        repo.commit("external public methods");

        let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
        let rows: Vec<_> = report
            .groups
            .iter()
            .map(|group| (group.path.as_str(), group.kind))
            .collect();
        assert_eq!(
            rows,
            [("fixture::SharedProbe::gone", ItemKind::Method)],
            "{owner}"
        );
        assert_eq!(report.skipped, [], "{owner}");
    }
}

#[test]
fn target_specific_path_dependencies_preserve_their_public_apis() {
    let repo = Repo::new();
    repo.write(
        "Cargo.toml",
        &format!(
            "{PACKAGE}\n[target.'cfg(all())'.dependencies]\nhelper = {{ path = \"./helper\" }}\n"
        ),
    );
    repo.write(
        "helper/Cargo.toml",
        "[package]\nname = \"helper\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    );
    repo.write(
        "helper/src/lib.rs",
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} }\n",
    );
    repo.write("helper/.cargo-checksum.json", "{\"files\":{}}");
    repo.write(
        "src/lib.rs",
        "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} pub fn gone() {} }\n",
    );
    repo.lock();
    repo.commit("local methods");
    repo.write("src/lib.rs", "pub use helper::SharedProbe;\n");
    repo.write(
        "README.md",
        "`fixture::SharedProbe::kept` and `fixture::SharedProbe::gone`.\n",
    );
    repo.commit("target dependency methods");

    let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
    let rows: Vec<_> = report
        .groups
        .iter()
        .map(|group| (group.path.as_str(), group.kind))
        .collect();
    assert_eq!(rows, [("fixture::SharedProbe::gone", ItemKind::Method)]);
    assert_eq!(report.skipped, []);
}

#[test]
fn local_registry_overrides_preserve_the_selected_public_apis() {
    for table in ["[patch.crates-io]\nhelper", "[replace]\n\"helper:1.0.0\""] {
        let repo = Repo::new();
        repo.vendor("helper", "1.0.0", "pub struct RegistryOnly;\n");
        repo.write(
            "Cargo.toml",
            &format!(
                "{PACKAGE}\n[dependencies]\nhelper = \"=1.0.0\"\n\n{table} = {{ path = \"./local-helper\" }}\n"
            ),
        );
        repo.write(
            "local-helper/Cargo.toml",
            "[package]\nname = \"helper\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        );
        repo.write(
            "local-helper/src/lib.rs",
            "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} }\n",
        );
        repo.write("local-helper/.cargo-checksum.json", "{\"files\":{}}");
        repo.write(
            "src/lib.rs",
            "pub struct SharedProbe;\nimpl SharedProbe { pub fn kept() {} pub fn gone() {} }\n",
        );
        repo.lock();
        repo.commit("local methods");
        repo.write("src/lib.rs", "pub use helper::SharedProbe;\n");
        repo.write(
            "README.md",
            "`fixture::SharedProbe::kept` and `fixture::SharedProbe::gone`.\n",
        );
        repo.commit("overridden dependency methods");

        let report = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap();
        let rows: Vec<_> = report
            .groups
            .iter()
            .map(|group| (group.path.as_str(), group.kind))
            .collect();
        assert_eq!(
            rows,
            [("fixture::SharedProbe::gone", ItemKind::Method)],
            "{table}"
        );
        assert_eq!(report.skipped, [], "{table}");
    }
}

#[test]
fn missing_local_manifests_retain_the_cargo_dependency_error() {
    for outside in [false, true] {
        let repo = Repo::new();
        let external = tempfile::tempdir().unwrap();
        let missing = if outside {
            external.path().join("absent")
        } else {
            repo.path().join("absent")
        };
        let dependency = toml::Value::String(missing.display().to_string());
        repo.write(
            "Cargo.toml",
            &format!("{PACKAGE}\n[dependencies]\nfixture-absent = {{ path = {dependency} }}\n"),
        );
        repo.write("src/lib.rs", "pub struct Marker;\n");
        repo.commit("missing local dependency");

        let error = refquiem::run(&refquiem::Options::new(repo.path().to_path_buf())).unwrap_err();
        let refquiem::Error::Metadata { source, .. } = error else {
            panic!("unexpected error {error:?}");
        };
        let cargo_metadata::Error::CargoMetadata { stderr } = *source else {
            panic!("unexpected cargo error {source:?}");
        };
        assert!(stderr.contains("fixture-absent"), "{stderr}");
        assert!(!missing.exists());
    }
}

#[test]
fn a_conflicting_cache_file_is_reported_without_deleting_it() {
    let repo = Repo::new();
    repo.vendor("helper", "1.0.0", "pub struct Helper;\n");
    repo.write(
        "Cargo.toml",
        &format!("{PACKAGE}\n[dependencies]\nhelper = \"1\"\n"),
    );
    repo.write("src/lib.rs", "pub struct Marker;\n");
    repo.lock();
    repo.commit("dependency");
    let cache = tempfile::tempdir().unwrap();
    let blocker = cache.path().join("metadata");
    std::fs::write(&blocker, b"preserved user data").unwrap();
    let mut options = refquiem::Options::new(repo.path().to_path_buf());
    options.cache_dir = Some(cache.path().to_path_buf());

    let error = refquiem::run(&options).unwrap_err();
    let refquiem::Error::Io { path, .. } = error else {
        panic!("unexpected error {error:?}");
    };
    assert_eq!(path, blocker);
    assert_eq!(std::fs::read(&blocker).unwrap(), b"preserved user data");
}
