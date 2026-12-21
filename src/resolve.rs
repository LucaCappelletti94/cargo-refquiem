//! The items the paths of a file name, so that spelling an item another way leaves a
//! declaration's digest alone.

use std::sync::LazyLock;

use syn::visit::{self, Visit};
use syn::{Item, Stmt, UseTree};

use crate::stdlib::Reexports;
use crate::{HashMap, HashSet};

/// The first segment of the path of an item the file declares, which no crate name spells.
const FILE: &str = "$file";

const STANDARD: [&str; 4] = ["core", "alloc", "std", "proc_macro"];

const PRELUDE: [&str; 3] = ["std", "prelude", "rust_2024"];

/// How many `use` declarations leading through one another a path follows.
const DEPTH: u8 = 16;

static REEXPORTS: LazyLock<Reexports> = LazyLock::new(Reexports::new);

/// A path spelled from `start` to `end` of the source naming an item spelled `item`.
#[derive(Debug)]
pub(crate) struct Named {
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// The item's path, its segments joined by `::`.
    pub(crate) item: String,
}

/// Each path of `items` naming an item at a path other than its spelling, in source order.
/// Paths count up to their first segment with generic arguments.
pub(crate) fn named(items: &[Item]) -> Vec<Named> {
    let mut scopes = Scopes::default();
    scopes.declare(&mut Vec::new(), items);
    let mut walker = Walker {
        scopes: &scopes,
        module: Vec::new(),
        item: None,
        qualified: false,
        out: Vec::new(),
    };
    for item in items {
        walker.visit_item(item);
    }
    walker.out.sort_unstable_by_key(|named| named.start);
    walker.out
}

/// Where a name a module declares leads.
enum Binding {
    /// The item at this path.
    Item(Vec<String>),
    /// The item this `use` path names from the module.
    Use(Vec<String>),
}

/// The names a module declares.
#[derive(Default)]
struct Scope {
    names: HashMap<String, Vec<Binding>>,
    /// Whether a glob import may declare more.
    glob: bool,
}

impl Scope {
    fn bind(&mut self, name: String, binding: Binding) {
        self.names.entry(name).or_default().push(binding);
    }

    /// Binds the names the `use` tree `tree` under `prefix` declares, `rooted` when it starts
    /// at `::`.
    fn uses(&mut self, tree: &UseTree, prefix: &mut Vec<String>, rooted: bool) {
        let binding = |source| {
            if rooted {
                Binding::Item(source)
            } else {
                Binding::Use(source)
            }
        };
        match tree {
            UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.uses(&path.tree, prefix, rooted);
                prefix.pop();
            }
            UseTree::Name(name) if name.ident == "self" => {
                if let Some(last) = prefix.last() {
                    self.bind(last.clone(), binding(prefix.clone()));
                }
            }
            UseTree::Name(name) => {
                let mut source = prefix.clone();
                source.push(name.ident.to_string());
                self.bind(name.ident.to_string(), binding(source));
            }
            UseTree::Rename(rename) if rename.rename != "_" => {
                let mut source = prefix.clone();
                if rename.ident != "self" {
                    source.push(rename.ident.to_string());
                }
                self.bind(rename.rename.to_string(), binding(source));
            }
            UseTree::Rename(_) => {}
            UseTree::Glob(_) => self.glob = true,
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.uses(tree, prefix, rooted);
                }
            }
        }
    }
}

/// The names each module of a file declares, by the module's path below the file's.
#[derive(Default)]
struct Scopes {
    modules: HashMap<Vec<String>, Scope>,
}

/// The names `items` declare in `module`, and the inline modules among them with their items.
fn scope<'i>(
    module: &[String],
    items: impl IntoIterator<Item = &'i Item>,
) -> (Scope, Vec<(&'i syn::Ident, &'i [Item])>) {
    let mut scope = Scope::default();
    let path = |name: &syn::Ident| {
        let mut path = Vec::with_capacity(module.len() + 2);
        path.push(FILE.to_owned());
        path.extend(module.iter().cloned());
        path.push(name.to_string());
        (name.to_string(), Binding::Item(path))
    };
    let mut inline = Vec::new();
    for item in items {
        let (name, binding) = match item {
            Item::Use(item) => {
                let rooted = item.leading_colon.is_some();
                scope.uses(&item.tree, &mut Vec::new(), rooted);
                continue;
            }
            Item::ExternCrate(item) => {
                let name = item.rename.as_ref().map_or(&item.ident, |(_, name)| name);
                if name == "_" {
                    continue;
                }
                let source = if item.ident == "self" {
                    "crate".to_owned()
                } else {
                    item.ident.to_string()
                };
                (name.to_string(), Binding::Item(vec![source]))
            }
            Item::ForeignMod(foreign) => {
                for item in &foreign.items {
                    let ident = match item {
                        syn::ForeignItem::Fn(item) => &item.sig.ident,
                        syn::ForeignItem::Static(item) => &item.ident,
                        syn::ForeignItem::Type(item) => &item.ident,
                        _ => continue,
                    };
                    let (name, binding) = path(ident);
                    scope.bind(name, binding);
                }
                continue;
            }
            Item::Mod(item) => {
                if let Some((_, items)) = &item.content {
                    inline.push((&item.ident, items.as_slice()));
                }
                path(&item.ident)
            }
            Item::Const(item) => path(&item.ident),
            Item::Enum(item) => path(&item.ident),
            Item::Fn(item) => path(&item.sig.ident),
            Item::Static(item) => path(&item.ident),
            Item::Struct(item) => path(&item.ident),
            Item::Trait(item) => path(&item.ident),
            Item::TraitAlias(item) => path(&item.ident),
            Item::Type(item) => path(&item.ident),
            Item::Union(item) => path(&item.ident),
            _ => continue,
        };
        scope.bind(name, binding);
    }
    (scope, inline)
}

impl Scopes {
    /// Records what `items` declare in `module` and its inline modules.
    fn declare(&mut self, module: &mut Vec<String>, items: &[Item]) {
        let (scope, inline) = scope(module, items);
        self.modules.insert(module.clone(), scope);
        for (name, items) in inline {
            module.push(name.to_string());
            self.declare(module, items);
            module.pop();
        }
    }

    /// The path of the item `segments` names from `module`, with a standard library
    /// re-export replaced by the path the item is defined at.
    fn item(&self, module: &[String], segments: &[String]) -> Option<Vec<String>> {
        self.path(module, segments, DEPTH).map(defined)
    }

    /// The path of the item `segments` names from `module`, starting at the file, at `crate`
    /// or at a crate name, `None` when the file's declarations leave it open or `depth` more
    /// `use` declarations do not reach it.
    fn path(&self, module: &[String], segments: &[String], depth: u8) -> Option<Vec<String>> {
        let (first, rest) = segments.split_first()?;
        let scope = self.modules.get(module);
        let mut path = match first.as_str() {
            "crate" => vec![first.clone()],
            "self" | "super" => return relative(module, segments),
            "Self" => return None,
            _ => match scope.and_then(|scope| scope.names.get(first)) {
                Some(bindings) => self.binding(module, bindings, depth)?,
                // An item a glob imports would take the name before the prelude does.
                None if scope.is_some_and(|scope| scope.glob) && rest.is_empty() => {
                    return None;
                }
                None if scope.is_some_and(|scope| scope.glob) => vec![first.clone()],
                None => match REEXPORTS.definition(&[
                    PRELUDE[0],
                    PRELUDE[1],
                    PRELUDE[2],
                    first.as_str(),
                ]) {
                    Some(path) => path,
                    None if rest.is_empty() => return None,
                    None => vec![first.clone()],
                },
            },
        };
        path.extend_from_slice(rest);
        Some(path)
    }

    /// The path all of `bindings` lead to from `module`, `None` unless they agree.
    fn binding(&self, module: &[String], bindings: &[Binding], depth: u8) -> Option<Vec<String>> {
        let mut paths = bindings.iter().map(|binding| match binding {
            Binding::Item(path) => Some(path.clone()),
            Binding::Use(source) => self
                .path(module, source, depth.checked_sub(1)?)
                .map(defined),
        });
        let first = paths.next()??;
        paths
            .all(|path| path.as_ref() == Some(&first))
            .then_some(first)
    }
}

/// The path `segments`, starting at `self` or `super`, names from `module`, `None` when it
/// leaves the file.
fn relative(module: &[String], segments: &[String]) -> Option<Vec<String>> {
    let mut at = module;
    let mut rest = match segments.split_first() {
        Some((first, tail)) if first == "self" => tail,
        _ => segments,
    };
    while let Some((first, tail)) = rest.split_first()
        && first == "super"
    {
        at = at.split_last()?.1;
        rest = tail;
    }
    let mut path = Vec::with_capacity(1 + at.len() + rest.len());
    path.push(FILE.to_owned());
    path.extend_from_slice(at);
    path.extend_from_slice(rest);
    Some(path)
}

/// `path`, or the path the item it names is defined at when it is a standard library
/// re-export.
fn defined(path: Vec<String>) -> Vec<String> {
    if path
        .first()
        .is_some_and(|first| STANDARD.contains(&first.as_str()))
    {
        REEXPORTS.definition(&path).unwrap_or(path)
    } else {
        path
    }
}

/// The names an item binds for the paths inside it, which no declaration of its module
/// tells, as its generic parameters, its pattern bindings and what its blocks declare.
#[derive(Default)]
struct Shadows {
    names: HashSet<String>,
    /// Whether a block imports a glob, which may bind any name.
    glob: bool,
}

impl<'ast> Visit<'ast> for Shadows {
    fn visit_type_param(&mut self, param: &'ast syn::TypeParam) {
        self.names.insert(param.ident.to_string());
        visit::visit_type_param(self, param);
    }

    fn visit_const_param(&mut self, param: &'ast syn::ConstParam) {
        self.names.insert(param.ident.to_string());
        visit::visit_const_param(self, param);
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.names.insert(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let items = block.stmts.iter().filter_map(|stmt| match stmt {
            Stmt::Item(item) => Some(item),
            _ => None,
        });
        let (scope, _) = scope(&[], items);
        self.names.extend(scope.names.into_keys());
        self.glob |= scope.glob;
        visit::visit_block(self, block);
    }

    fn visit_macro(&mut self, _: &'ast syn::Macro) {}
}

/// Walks a file's items, recording the item each path names.
struct Walker<'s> {
    scopes: &'s Scopes,
    /// The inline module walked, below the file's.
    module: Vec<String>,
    /// The names the module-level item walked binds itself, `None` between such items.
    item: Option<Shadows>,
    /// Whether the next path follows a qualified self type, as `new` in `<Vec<u8>>::new`.
    qualified: bool,
    out: Vec<Named>,
}

impl Walker<'_> {
    fn record(&mut self, path: &syn::Path) {
        let count = path
            .segments
            .iter()
            .position(|segment| !segment.arguments.is_none())
            .map_or(path.segments.len(), |at| at + 1);
        let Some(first) = path.segments.first() else {
            return;
        };
        let last = &path.segments[count - 1];
        let segments: Vec<String> = path
            .segments
            .iter()
            .take(count)
            .map(|segment| segment.ident.to_string())
            .collect();
        let spelled = segments.join("::");
        let item = if path.leading_colon.is_some() {
            defined(segments)
        } else {
            let name = &segments[0];
            let open = self.item.as_ref().is_some_and(|shadows| {
                shadows.names.contains(name)
                    || (shadows.glob && !matches!(name.as_str(), "crate" | "self" | "super"))
            });
            let resolved = if open {
                None
            } else {
                self.scopes.item(&self.module, &segments)
            };
            let Some(item) = resolved else {
                return;
            };
            item
        };
        let item = item.join("::");
        if path.leading_colon.is_none() && item == spelled {
            return;
        }
        let start = path
            .leading_colon
            .as_ref()
            .map_or_else(|| first.ident.span(), |colon| colon.spans[0]);
        self.out.push(Named {
            start: start.byte_range().start,
            end: last.ident.span().byte_range().end,
            item,
        });
    }
}

impl<'ast> Visit<'ast> for Walker<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        if self.item.is_some() {
            // A module inside a block declares names no scope records.
            if !matches!(item, Item::Mod(_)) {
                visit::visit_item(self, item);
            }
            return;
        }
        match item {
            Item::Mod(module) => {
                if let Some((_, items)) = &module.content {
                    self.module.push(module.ident.to_string());
                    for item in items {
                        self.visit_item(item);
                    }
                    self.module.pop();
                }
                return;
            }
            Item::Use(_) | Item::ExternCrate(_) => return,
            _ => {}
        }
        let mut shadows = Shadows::default();
        shadows.visit_item(item);
        self.item = Some(shadows);
        visit::visit_item(self, item);
        self.item = None;
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_visibility(&mut self, _: &'ast syn::Visibility) {}

    fn visit_macro(&mut self, _: &'ast syn::Macro) {}

    fn visit_qself(&mut self, qself: &'ast syn::QSelf) {
        visit::visit_qself(self, qself);
        self.qualified = true;
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if !std::mem::take(&mut self.qualified) {
            self.record(path);
        }
        visit::visit_path(self, path);
    }
}
