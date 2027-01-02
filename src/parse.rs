//! What one Rust source file declares, independent of where it sits in a crate.

use proc_macro2::{TokenStream, TokenTree};
use serde::{Deserialize, Serialize};
use syn::parse::{ParseStream, Parser};
use syn::visit::Visit;
use syn::{Attribute, Fields, ImplItem, Item, Token, TraitItem, Type, UseTree, Visibility};

use crate::definition::{Definer, Definition, Reach, signature_start};
use crate::resolve::{self, Named};
use crate::signature::{Param, Signature};
use crate::stdlib::IMPLICIT_TRAITS;
use crate::{HashSet, ItemKind, serde_names::Container};

/// The segment before a serialized spelling in a path, which no identifier can spell.
pub(crate) const SERDE_MARKER: &str = "<serde>";

/// The declarations of one file. Every `module` field is the chain of inline modules
/// enclosing the declaration within the file.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub(crate) struct FileItems {
    /// Named items, by path from the file's module.
    pub(crate) items: Vec<Decl>,
    /// Impl blocks, inherent and of traits.
    pub(crate) impls: Vec<Impl>,
    /// Re-exports and renaming imports.
    pub(crate) uses: Vec<Use>,
    /// Plain private imports used to resolve written names within their module.
    pub(crate) imports: Vec<Use>,
    /// `mod name;` declarations whose body lives in another file.
    pub(crate) mods: Vec<ModDecl>,
    /// Item-position `include!` invocations whose file resolves without the build.
    pub(crate) includes: Vec<Include>,
    /// Item-position macro invocations other than `include!`.
    pub(crate) invocations: Vec<Invocation>,
    /// `macro_rules!` definitions.
    pub(crate) macro_rules: Vec<MacroRules>,
    /// Members one path lends another: a `Deref` target its dereferencing type, a trait its
    /// subtraits and the types implementing it.
    pub(crate) lends: Vec<Lend>,
    /// The standard traits a type implements through a blanket impl of the standard library, as
    /// `ToString` through `Display`.
    pub(crate) blanket: Vec<Lend>,
    /// The impls of a trait for every type meeting their bounds.
    pub(crate) bounded: Vec<Bounded>,
    /// The names no path reaches, deduplicated: the parameter names of every function, method
    /// and trait method, the type and const parameter names of every generic item, and every
    /// item a function body declares.
    pub(crate) locals: Vec<String>,
    /// The names a `quote!` family invocation in a function body declares, which name items a
    /// procedural macro generates.
    pub(crate) quoted: Vec<String>,
    /// The macros each struct, enum or union names in its derives and other attributes, which
    /// may expand into its members.
    pub(crate) applied: Vec<Applied>,
    /// The derive and attribute procedural macros the file defines, by name.
    pub(crate) proc_macros: Vec<String>,
    /// Every `mod` item, each before the ones it holds.
    pub(crate) mod_items: Vec<ModItem>,
}

impl FileItems {
    /// Moves every declaration into the inline modules `prefix`.
    pub(crate) fn nest(&mut self, prefix: &[String]) {
        let nest = |module: &mut Vec<String>| {
            module.splice(0..0, prefix.iter().cloned());
        };
        self.items.iter_mut().for_each(|d| nest(&mut d.path));
        self.impls.iter_mut().for_each(|i| nest(&mut i.module));
        self.uses.iter_mut().for_each(|u| nest(&mut u.module));
        self.imports.iter_mut().for_each(|u| nest(&mut u.module));
        self.mods.iter_mut().for_each(|m| nest(&mut m.module));
        self.includes.iter_mut().for_each(|i| nest(&mut i.module));
        self.invocations
            .iter_mut()
            .for_each(|i| nest(&mut i.module));
        self.macro_rules
            .iter_mut()
            .for_each(|r| nest(&mut r.module));
        self.lends.iter_mut().for_each(|l| nest(&mut l.module));
        self.blanket.iter_mut().for_each(|l| nest(&mut l.module));
        self.bounded.iter_mut().for_each(|b| nest(&mut b.module));
        self.applied.iter_mut().for_each(|a| nest(&mut a.path));
        self.items.iter_mut().for_each(|d| d.depth += prefix.len());
    }
}

/// A named item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Decl {
    pub(crate) path: Vec<String>,
    pub(crate) kind: ItemKind,
    /// The modules that can name it, a member reaching no further than its owner.
    pub(crate) reach: Reach,
    /// How many leading segments of `path` name the module `reach` counts from, the one
    /// declaring the item or its owner.
    pub(crate) depth: usize,
    /// The signature of a function or trait method.
    pub(crate) signature: Option<Signature>,
    /// The value of a `const` or `static`, as [`Collector::value`] spells it.
    pub(crate) value: Option<String>,
    /// What it says, for an item a range can change without removing it.
    pub(crate) definition: Option<Definition>,
    /// The line of its name in the parsed text.
    pub(crate) line: u32,
}

impl Decl {
    /// Whether the item is `pub`, members counting only when their owner is too.
    pub(crate) fn is_public(&self) -> bool {
        self.reach == Reach::Owner
    }
}

/// An impl block, inherent or of a trait.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Impl {
    pub(crate) module: Vec<String>,
    /// The self type's path segments without generic arguments.
    pub(crate) self_ty: Vec<String>,
    pub(crate) trait_path: Option<Vec<String>>,
    /// Each item, visible when it is `pub` or the impl is of a trait.
    pub(crate) items: Vec<ImplMember>,
    /// The values of the string literals in its items outside attributes, sorted and
    /// deduplicated.
    pub(crate) literals: Vec<String>,
}

/// An item of an impl block.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ImplMember {
    pub(crate) name: String,
    pub(crate) kind: ItemKind,
    /// The modules that can name it, counted from the module of its impl block, as far as the
    /// trait for an item of a trait impl.
    pub(crate) reach: Reach,
    /// The signature of a method.
    pub(crate) signature: Option<Signature>,
    /// The value of an associated constant, as [`Collector::value`] spells it.
    pub(crate) value: Option<String>,
    pub(crate) definition: Option<Definition>,
    /// The line of its name.
    pub(crate) line: u32,
}

impl ImplMember {
    /// Whether the item is visible wherever its type is, as `pub` or as an item of a trait impl.
    pub(crate) fn is_public(&self) -> bool {
        self.reach == Reach::Owner
    }
}

/// A named import, type alias or glob re-export.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Use {
    pub(crate) module: Vec<String>,
    /// The imported path, `crate`, `self` and `super` kept as written.
    pub(crate) source: Vec<String>,
    /// The name created in `module`, `None` for a glob.
    pub(crate) name: Option<String>,
    /// Whether the `use` is `pub`.
    pub(crate) public: bool,
    /// The line of the name it creates, or of the `*` of a glob.
    pub(crate) line: u32,
}

/// A `mod` item, its attributes and doc comments included, which text inside reads as
/// written in the module it declares.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModItem {
    /// The module it declares, below the file's module.
    pub(crate) module: Vec<String>,
    /// Where it starts and ends in the file, in bytes.
    pub(crate) span: (usize, usize),
}

/// A `mod name;` declaration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModDecl {
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    /// `#[path]` values.
    pub(crate) paths: Vec<String>,
    /// `#[path]` values inside `cfg_attr`, which leave the default location possible.
    pub(crate) conditional_paths: Vec<String>,
}

/// An item-position `include!`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Include {
    pub(crate) module: Vec<String>,
    pub(crate) base: IncludeBase,
    /// The included file, from `base`.
    pub(crate) path: String,
}

/// The directory an [`Include`] path starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum IncludeBase {
    /// The directory of the file holding the `include!`.
    File,
    /// The package directory, which `env!("CARGO_MANIFEST_DIR")` names.
    Package,
}

/// An item-position macro invocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Invocation {
    pub(crate) module: Vec<String>,
    /// The macro's name, the last segment of its path.
    pub(crate) name: String,
    /// The macro's path as written, ending in `name`.
    pub(crate) path: Vec<String>,
    /// The identifiers inside, kept when the tokens are not.
    pub(crate) idents: Vec<String>,
    /// The tokens as text, kept for item-position invocations, which may be expanded.
    pub(crate) tokens: Option<String>,
    /// For an invocation among an impl's items, the impl's header from `impl` to its brace,
    /// which wraps the expansion.
    pub(crate) impl_header: Option<String>,
}

/// A `macro_rules!` definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MacroRules {
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    pub(crate) idents: Vec<String>,
    /// The rules as text.
    pub(crate) body: String,
    pub(crate) exported: bool,
    /// The line of its name.
    pub(crate) line: u32,
}

/// A path whose members another path reaches, by auto-deref through an
/// `impl Deref for Owner { type Target = Source; }`, as the supertrait in `trait Owner: Source`
/// or as the trait in `impl Source for Owner`, whose defaults the impl may leave out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Lend {
    pub(crate) module: Vec<String>,
    pub(crate) owner: Vec<String>,
    pub(crate) source: Vec<String>,
}

/// An `impl<T: Bound> Trait for T`, with the paths of every trait bounding `T`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Bounded {
    pub(crate) module: Vec<String>,
    pub(crate) trait_path: Vec<String>,
    pub(crate) bounds: Vec<Vec<String>>,
}

/// A struct, enum or union and the last segment of each macro its derives and attributes name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Applied {
    pub(crate) path: Vec<String>,
    pub(crate) kind: ItemKind,
    pub(crate) macros: Vec<String>,
}

/// The declarations of `source`, or the parser's message when it is not valid Rust.
pub(crate) fn parse(source: &str) -> Result<FileItems, String> {
    let parsed = syn::parse_file(source)
        .map(|file| {
            // Spans count from the text `syn` parsed, after a byte order mark and a shebang.
            let bom = if source.starts_with('\u{feff}') { 3 } else { 0 };
            let skipped = bom + file.shebang.as_ref().map_or(0, String::len);
            let mut collector = Collector {
                out: FileItems::default(),
                module: Vec::new(),
                source: source.get(skipped..).unwrap_or_default(),
                named: resolve::named(&file.items),
            };
            collector.items(&file.items);
            for item in &mut collector.out.mod_items {
                item.span.0 += skipped;
                item.span.1 += skipped;
            }
            collector.out
        })
        .map_err(|error| error_message(&error));
    // Span locations keep every parsed source alive in a thread-local map until invalidated.
    proc_macro2::extra::invalidate_current_thread_spans();
    parsed
}

/// Parses one expansion item at a time without retaining the preceding syntax trees.
pub(crate) fn parse_expansion(source: &str) -> Result<FileItems, String> {
    let parsed = (|input: ParseStream<'_>| -> syn::Result<FileItems> {
        let _ = Attribute::parse_inner(input)?;
        // The module an expansion lands in is unknown here, so its paths stay as spelled.
        let mut collector = Collector {
            out: FileItems::default(),
            module: Vec::new(),
            source,
            named: Vec::new(),
        };
        while !input.is_empty() {
            let item: Item = input.parse()?;
            collector.items(std::slice::from_ref(&item));
        }
        // Positions in an expansion's text name no place in a file.
        collector.out.mod_items.clear();
        Ok(collector.out)
    })
    .parse_str(source)
    .map_err(|error| error_message(&error));
    // Span locations keep every parsed source alive in a thread-local map until invalidated.
    proc_macro2::extra::invalidate_current_thread_spans();
    parsed
}

/// The message of a parse `error`, prefixed by its line and column in the parsed text.
fn error_message(error: &syn::Error) -> String {
    let start = error.span().start();
    format!("{}:{}: {error}", start.line, start.column + 1)
}

/// A member of an item: its name, kind, the modules that can name it, its serialized spellings
/// and the line of its name.
type Member = (String, ItemKind, Reach, Vec<String>, u32);

/// Walks a file's items, tracking the enclosing inline modules.
struct Collector<'s> {
    out: FileItems,
    module: Vec<String>,
    /// The text the spans count from.
    source: &'s str,
    /// The paths of the text naming an item spelled another way.
    named: Vec<Named>,
}

impl Collector<'_> {
    fn items(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Const(item) => {
                    let definition = self.definer().constant(item);
                    let value = self.value(&item.eq_token, &item.semi_token);
                    self.constant(&item.ident, ItemKind::Const, &item.vis, definition, value);
                }
                Item::Enum(item) => {
                    self.enumeration(item);
                    self.applied(&item.attrs, &item.ident, ItemKind::Enum);
                    self.generics(&item.generics);
                }
                Item::Fn(item) => {
                    let name = item.sig.ident.to_string();
                    self.decl(&item.sig.ident, ItemKind::Function, &item.vis);
                    let end = item.block.brace_token.span.open().byte_range().start;
                    let signature = self.signature(None, &item.sig, end);
                    self.sign(&[&name], ItemKind::Function, signature);
                    let definition = self.definer().function(
                        &item.attrs,
                        None,
                        &item.sig,
                        Some(&item.block),
                        None,
                    );
                    self.define(&[&name], ItemKind::Function, definition);
                    self.params(&item.sig);
                    self.proc_macro(&item.attrs, &name);
                    self.body(&item.block);
                }
                Item::ForeignMod(foreign) => self.foreign_items(foreign),
                Item::Impl(item) => {
                    self.impl_block(item);
                    self.generics(&item.generics);
                }
                Item::Macro(item) => self.macro_item(item),
                Item::Mod(item) => self.mod_item(item),
                Item::Static(item) => {
                    let definition = self.definer().statik(item);
                    let value = self.value(&item.eq_token, &item.semi_token);
                    self.constant(&item.ident, ItemKind::Static, &item.vis, definition, value);
                }
                Item::Struct(item) => {
                    let container = Container::new(&item.attrs);
                    let fields = match &item.fields {
                        Fields::Named(fields) => named_fields(&fields.named, &container),
                        Fields::Unnamed(_) | Fields::Unit => Vec::new(),
                    };
                    let name = item.ident.to_string();
                    self.owner(
                        &name,
                        ItemKind::Struct,
                        &item.vis,
                        fields,
                        line(&item.ident),
                    );
                    let definition = self.definer().structure(item);
                    self.define(&[&name], ItemKind::Struct, definition);
                    if let Fields::Named(fields) = &item.fields {
                        self.define_fields(&[&name], fields, Reach::of);
                    }
                    self.applied(&item.attrs, &item.ident, ItemKind::Struct);
                    self.generics(&item.generics);
                }
                Item::Trait(item) => {
                    self.trait_item(item);
                    self.generics(&item.generics);
                }
                Item::TraitAlias(item) => {
                    self.decl(&item.ident, ItemKind::TraitAlias, &item.vis);
                    let definition = self.definer().trait_alias(item);
                    self.define(&[&item.ident.to_string()], ItemKind::TraitAlias, definition);
                    self.generics(&item.generics);
                }
                Item::Type(item) => {
                    self.type_alias(item);
                    self.generics(&item.generics);
                }
                Item::Union(item) => {
                    let container = Container::new(&item.attrs);
                    let fields = named_fields(&item.fields.named, &container);
                    let name = item.ident.to_string();
                    self.owner(&name, ItemKind::Union, &item.vis, fields, line(&item.ident));
                    let definition = self.definer().union(item);
                    self.define(&[&name], ItemKind::Union, definition);
                    self.define_fields(&[&name], &item.fields, Reach::of);
                    self.applied(&item.attrs, &item.ident, ItemKind::Union);
                    self.generics(&item.generics);
                }
                Item::Use(item) => {
                    let public = is_pub(&item.vis);
                    let exported = !matches!(item.vis, Visibility::Inherited);
                    self.uses(&item.tree, &mut Vec::new(), exported, public);
                }
                _ => {}
            }
        }
    }

    /// Records the last segment of each macro the derives and other outer attributes of the
    /// type `ident` name, those a `cfg_attr` holds included and doc comments aside.
    fn applied(&mut self, attrs: &[Attribute], ident: &syn::Ident, kind: ItemKind) {
        let mut macros = Vec::new();
        for attr in attrs {
            applied_macros(&attr.meta, &mut macros);
        }
        if !macros.is_empty() {
            self.out.applied.push(Applied {
                path: self.path(&[&ident.to_string()]),
                kind,
                macros,
            });
        }
    }

    /// Records the procedural macro the function `name` defines through `attrs`: the derive
    /// `#[proc_macro_derive(Name)]` names, or the attribute macro `name` itself.
    fn proc_macro(&mut self, attrs: &[Attribute], name: &str) {
        for attr in attrs {
            if attr.path().is_ident("proc_macro_attribute") {
                self.out.proc_macros.push(strip_raw(name).to_owned());
            } else if attr.path().is_ident("proc_macro_derive") {
                let arguments = attr.parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                );
                let derived = arguments.ok().and_then(|arguments| {
                    let first = arguments.into_iter().next()?;
                    first.path().get_ident().map(ToString::to_string)
                });
                self.out.proc_macros.extend(derived);
            }
        }
    }

    fn decl(&mut self, ident: &syn::Ident, kind: ItemKind, vis: &Visibility) {
        self.push(&[&ident.to_string()], kind, Reach::of(vis), line(ident));
    }

    /// Declares `names` below the current module, which `reach` counts from.
    fn push(&mut self, names: &[&str], kind: ItemKind, reach: Reach, line: u32) {
        if names.contains(&"_") {
            return;
        }
        let path = self.path(names);
        self.out.items.push(Decl {
            path,
            kind,
            reach,
            depth: self.module.len(),
            signature: None,
            value: None,
            definition: None,
            line,
        });
    }

    /// `names` below the current module, raw identifiers stripped.
    fn path(&self, names: &[&str]) -> Vec<String> {
        let mut path = self.module.clone();
        path.extend(names.iter().map(|name| strip_raw(name).to_owned()));
        path
    }

    /// The latest declaration of `names` with `kind`.
    fn latest(&mut self, names: &[&str], kind: ItemKind) -> Option<&mut Decl> {
        let path = self.path(names);
        self.out
            .items
            .iter_mut()
            .rev()
            .find(|decl| decl.kind == kind && decl.path == path)
    }

    /// Records `signature` on the latest declaration of `names` with `kind`.
    fn sign(&mut self, names: &[&str], kind: ItemKind, signature: Signature) {
        if let Some(decl) = self.latest(names, kind) {
            decl.signature = Some(signature);
        }
    }

    /// Declares the `const` or `static` `ident` of `kind`, saying `definition` and `value`.
    fn constant(
        &mut self,
        ident: &syn::Ident,
        kind: ItemKind,
        vis: &Visibility,
        definition: Definition,
        value: String,
    ) {
        let name = ident.to_string();
        self.decl(ident, kind, vis);
        self.define(&[&name], kind, definition);
        self.initialize(&[&name], kind, Some(value));
    }

    /// Records `value` on the latest declaration of `names` with `kind`.
    fn initialize(&mut self, names: &[&str], kind: ItemKind, value: Option<String>) {
        if let Some(decl) = self.latest(names, kind) {
            decl.value = value;
        }
    }

    /// The value between `eq` and `semi`, its tokens joined by single spaces.
    fn value(&self, eq: &Token![=], semi: &Token![;]) -> String {
        let start = eq.spans[0].byte_range().end;
        self.definer()
            .spelled((start, semi.spans[0].byte_range().start))
    }

    /// Records `definition` on the latest declaration of `names` with `kind`.
    fn define(&mut self, names: &[&str], kind: ItemKind, definition: Definition) {
        if let Some(decl) = self.latest(names, kind) {
            decl.definition = Some(definition);
        }
    }

    /// Records the definition of each of `fields` below the owner `names`, `reach` telling
    /// each field's reach from its visibility.
    fn define_fields(
        &mut self,
        names: &[&str],
        fields: &syn::FieldsNamed,
        reach: impl Fn(&Visibility) -> Reach,
    ) {
        let close = fields.brace_token.span.close();
        for (ident, definition) in self.definer().fields(&fields.named, close, reach) {
            let field = ident.to_string();
            let mut path = names.to_vec();
            path.push(&field);
            self.define(&path, ItemKind::Field, definition);
        }
    }

    fn definer(&self) -> Definer<'_> {
        Definer {
            source: self.source,
            named: &self.named,
        }
    }

    /// What `signature` says, `end` being where the function's body or `;` starts.
    fn signature(
        &self,
        defaultness: Option<&Token![default]>,
        signature: &syn::Signature,
        end: usize,
    ) -> Signature {
        let definer = self.definer();
        let close = signature.paren_token.span.close().byte_range().start;
        let mut params = Vec::new();
        let mut declared = Vec::new();
        for pair in signature.inputs.pairs() {
            let stop = pair
                .punct()
                .map_or(close, |comma| comma.span.byte_range().start);
            let mut names = Vec::new();
            let start = match pair.value() {
                syn::FnArg::Receiver(receiver) => match &receiver.kind {
                    syn::ReceiverKind::Reference(and, _, _) => and.span.byte_range().start,
                    _ => receiver.self_token.span.byte_range().start,
                },
                syn::FnArg::Typed(typed) => {
                    bound_names(&typed.pat, &mut names);
                    typed.colon_token.span.byte_range().end
                }
            };
            declared.push(Param {
                names,
                ty: definer.spelled((start, stop)),
            });
            params.push(match pair.value() {
                syn::FnArg::Receiver(receiver) => match &receiver.kind {
                    syn::ReceiverKind::Typed(colon, _) => {
                        self.tokens(colon.span.byte_range().end, stop)
                    }
                    syn::ReceiverKind::Reference(_, _, Some(_)) => "& mut self".to_owned(),
                    syn::ReceiverKind::Reference(_, _, None) => "& self".to_owned(),
                    _ => "self".to_owned(),
                },
                syn::FnArg::Typed(typed) => {
                    self.tokens(typed.colon_token.span.byte_range().end, stop)
                }
            });
        }
        if signature.variadic.is_some() {
            params.push("...".to_owned());
            declared.push(Param {
                names: Vec::new(),
                ty: "...".to_owned(),
            });
        }
        let clause = signature
            .generics
            .where_clause
            .as_ref()
            .map_or(end, |clause| clause.where_token.span.byte_range().start);
        let (types, output) = match &signature.output {
            syn::ReturnType::Default => (String::new(), String::new()),
            syn::ReturnType::Type(arrow, _) => {
                let start = arrow.spans[1].byte_range().end;
                (
                    format!(" -> {}", self.tokens(start, clause)),
                    definer.spelled((start, clause)),
                )
            }
        };
        let open = signature.paren_token.span.open().byte_range().start;
        let name = signature.ident.span().byte_range();
        let rest = [
            (signature_start(defaultness, signature), name.start),
            (name.end, open),
            (clause, end),
        ];
        Signature {
            types: Some(format!("({}){types}", params.join(", "))),
            params: declared,
            output,
            rest: rest.map(|range| definer.spelled(range)).join(" "),
        }
    }

    /// The tokens of the source between `start` and `stop`, joined by single spaces.
    fn tokens(&self, start: usize, stop: usize) -> String {
        let Some(text) = self.source.get(start..stop) else {
            return String::new();
        };
        let mut out = Vec::new();
        let mut at = 0;
        for token in ra_ap_rustc_lexer::tokenize(text, ra_ap_rustc_lexer::FrontmatterAllowed::No) {
            let len = usize::try_from(token.len).expect("token lengths fit in usize");
            if !matches!(
                token.kind,
                ra_ap_rustc_lexer::TokenKind::Whitespace
                    | ra_ap_rustc_lexer::TokenKind::LineComment { .. }
                    | ra_ap_rustc_lexer::TokenKind::BlockComment { .. }
            ) {
                out.push(&text[at..at + len]);
            }
            at += len;
        }
        out.join(" ")
    }

    /// Declares `name` at `line` and its `members`, each with its serialized spellings.
    fn owner(
        &mut self,
        name: &str,
        kind: ItemKind,
        vis: &Visibility,
        members: Vec<Member>,
        line: u32,
    ) {
        let reach = Reach::of(vis);
        self.push(&[name], kind, reach, line);
        for (member, member_kind, member_reach, spellings, line) in members {
            let reach = if member_reach == Reach::Owner {
                reach
            } else {
                member_reach
            };
            self.push(&[name, &member], member_kind, reach, line);
            self.spellings(&[name, &member], &spellings, reach, line);
        }
    }

    /// Declares the serialized `spellings` of the member at `owner`, below a marker path so
    /// re-exports carry them like any other member.
    fn spellings(&mut self, owner: &[&str], spellings: &[String], reach: Reach, line: u32) {
        if spellings.is_empty() {
            return;
        }
        let mut names = owner.to_vec();
        names.push(SERDE_MARKER);
        self.push(&names, ItemKind::Serialized, reach, line);
        for spelling in spellings {
            names.push(spelling);
            self.push(&names, ItemKind::Serialized, reach, line);
            names.pop();
        }
    }

    fn enumeration(&mut self, item: &syn::ItemEnum) {
        let container = Container::new(&item.attrs);
        let name = item.ident.to_string();
        let variants = item
            .variants
            .iter()
            .map(|v| {
                let variant = v.ident.to_string();
                let spellings = container.variant(strip_raw(&variant), &v.attrs);
                (
                    variant,
                    ItemKind::Variant,
                    Reach::Owner,
                    spellings,
                    line(&v.ident),
                )
            })
            .collect();
        self.owner(
            &name,
            ItemKind::Enum,
            &item.vis,
            variants,
            line(&item.ident),
        );
        let definition = self.definer().enumeration(item);
        self.define(&[&name], ItemKind::Enum, definition);
        for (ident, definition) in self.definer().variants(item) {
            self.define(&[&name, &ident.to_string()], ItemKind::Variant, definition);
        }
        let reach = Reach::of(&item.vis);
        for variant in &item.variants {
            let Fields::Named(fields) = &variant.fields else {
                continue;
            };
            let fields_container = container.variant_fields(&variant.attrs);
            let variant_name = variant.ident.to_string();
            for field in &fields.named {
                let Some(ident) = &field.ident else { continue };
                let field_name = ident.to_string();
                self.push(
                    &[&name, &variant_name, &field_name],
                    ItemKind::Field,
                    reach,
                    line(ident),
                );
                let spellings = fields_container.field(strip_raw(&field_name), &field.attrs);
                self.spellings(
                    &[&name, &variant_name, &field_name],
                    &spellings,
                    reach,
                    line(ident),
                );
            }
            // A variant's fields reach wherever its enum does.
            self.define_fields(&[&name, &variant_name], fields, |_| Reach::Owner);
        }
    }

    fn foreign_items(&mut self, foreign: &syn::ItemForeignMod) {
        let binds_sql = foreign.attrs.iter().any(|attr| {
            attr.path()
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "declare_sql_function")
        });
        for item in &foreign.items {
            match item {
                syn::ForeignItem::Fn(item) => {
                    // `#[sql_name]` binds an SQL function of another name.
                    let function = if binds_sql
                        && !item
                            .attrs
                            .iter()
                            .any(|attr| attr.path().is_ident("sql_name"))
                    {
                        ItemKind::SqlFunction
                    } else {
                        ItemKind::Function
                    };
                    let name = item.sig.ident.to_string();
                    self.decl(&item.sig.ident, function, &item.vis);
                    let end = item.semi_token.span.byte_range().start;
                    let signature = self.signature(None, &item.sig, end);
                    self.sign(&[&name], function, signature);
                    let definition = self.definer().function(
                        &item.attrs,
                        None,
                        &item.sig,
                        None,
                        Some(&item.semi_token),
                    );
                    self.define(&[&name], function, definition);
                    self.params(&item.sig);
                }
                syn::ForeignItem::Static(item) => {
                    self.decl(&item.ident, ItemKind::Static, &item.vis);
                    let definition = self.definer().foreign_static(item);
                    self.define(&[&item.ident.to_string()], ItemKind::Static, definition);
                }
                syn::ForeignItem::Type(item) => {
                    self.decl(&item.ident, ItemKind::TypeAlias, &item.vis);
                    let definition = self.definer().alias(
                        &item.attrs,
                        item.modifiers.defaultness.as_ref(),
                        &item.type_token,
                        &item.semi_token,
                    );
                    self.define(&[&item.ident.to_string()], ItemKind::TypeAlias, definition);
                }
                syn::ForeignItem::Macro(item) => self.invocation(&item.mac, false),
                _ => {}
            }
        }
    }

    fn macro_item(&mut self, item: &syn::ItemMacro) {
        if let Some(ident) = &item.ident {
            let name = ident.to_string();
            let exported = item.attrs.iter().any(|a| a.path().is_ident("macro_export"));
            // Text after an unexported definition, in any module of the crate, may invoke it.
            let reach = if exported {
                Reach::Owner
            } else {
                Reach::Down(0)
            };
            self.push(&[&name], ItemKind::Macro, reach, line(ident));
            self.out.macro_rules.push(MacroRules {
                module: self.module.clone(),
                name,
                idents: idents(&item.mac.tokens),
                body: item.mac.tokens.to_string(),
                exported,
                line: line(ident),
            });
        } else if let Some((base, path)) = include_path(&item.mac) {
            self.out.includes.push(Include {
                module: self.module.clone(),
                base,
                path,
            });
        } else {
            self.invocation(&item.mac, true);
        }
    }

    fn mod_item(&mut self, item: &syn::ItemMod) {
        let name = strip_raw(&item.ident.to_string()).to_owned();
        self.push(
            &[&name],
            ItemKind::Module,
            Reach::of(&item.vis),
            line(&item.ident),
        );
        self.out.mod_items.push(ModItem {
            module: self.path(&[&name]),
            span: mod_span(item),
        });
        if let Some((_, items)) = &item.content {
            self.module.push(name);
            self.items(items);
            self.module.pop();
        } else {
            let (paths, conditional_paths) = path_attributes(&item.attrs);
            self.out.mods.push(ModDecl {
                module: self.module.clone(),
                name,
                paths,
                conditional_paths,
            });
        }
    }

    fn trait_item(&mut self, item: &syn::ItemTrait) {
        let mut members = Vec::new();
        let mut signatures = Vec::new();
        let mut definitions = Vec::new();
        for trait_item in &item.items {
            let (name, kind, at) = match trait_item {
                TraitItem::Const(c) => {
                    let name = c.ident.to_string();
                    let definition = self.definer().trait_constant(c);
                    let value = c
                        .default
                        .as_ref()
                        .map(|(eq, _)| self.value(eq, &c.semi_token));
                    let kind = ItemKind::AssociatedConst;
                    definitions.push((name.clone(), kind, definition, value));
                    (name, kind, &c.ident)
                }
                TraitItem::Fn(f) => {
                    self.params(&f.sig);
                    if let Some(block) = &f.default {
                        self.body(block);
                    }
                    let end = f.default.as_ref().map_or_else(
                        || {
                            f.semi_token
                                .as_ref()
                                .map_or(self.source.len(), |semi| semi.span.byte_range().start)
                        },
                        |block| block.brace_token.span.open().byte_range().start,
                    );
                    let name = f.sig.ident.to_string();
                    let signature = self.signature(f.modifiers.defaultness.as_ref(), &f.sig, end);
                    signatures.push((name.clone(), signature));
                    let definition = self.definer().function(
                        &f.attrs,
                        f.modifiers.defaultness.as_ref(),
                        &f.sig,
                        f.default.as_ref(),
                        f.semi_token.as_ref(),
                    );
                    definitions.push((name.clone(), ItemKind::Method, definition, None));
                    (name, ItemKind::Method, &f.sig.ident)
                }
                TraitItem::Type(t) => {
                    let name = t.ident.to_string();
                    let definition = self.definer().alias(
                        &t.attrs,
                        t.modifiers.defaultness.as_ref(),
                        &t.type_token,
                        &t.semi_token,
                    );
                    definitions.push((name.clone(), ItemKind::AssociatedType, definition, None));
                    (name, ItemKind::AssociatedType, &t.ident)
                }
                TraitItem::Macro(m) => {
                    self.invocation(&m.mac, false);
                    continue;
                }
                _ => continue,
            };
            members.push((name, kind, Reach::Owner, Vec::new(), line(at)));
        }
        let trait_name = item.ident.to_string();
        for bound in &item.supertraits {
            if let syn::TypeParamBound::Trait(bound) = bound {
                self.out.lends.push(Lend {
                    module: self.module.clone(),
                    owner: vec![strip_raw(&trait_name).to_owned()],
                    source: path_segments(&bound.path),
                });
            }
        }
        self.owner(
            &trait_name,
            ItemKind::Trait,
            &item.vis,
            members,
            line(&item.ident),
        );
        for (name, signature) in signatures {
            self.sign(&[&trait_name, &name], ItemKind::Method, signature);
        }
        let definition = self.definer().trait_definition(item);
        self.define(&[&trait_name], ItemKind::Trait, definition);
        for (name, kind, definition, value) in definitions {
            self.define(&[&trait_name, &name], kind, definition);
            self.initialize(&[&trait_name, &name], kind, value);
        }
    }

    fn impl_block(&mut self, item: &syn::ItemImpl) {
        for impl_item in &item.items {
            match impl_item {
                ImplItem::Macro(m) => {
                    self.invocation(&m.mac, true);
                    let start = item.impl_token.span.byte_range().start;
                    let end = item.brace_token.span.open().byte_range().start;
                    if let Some(call) = self.out.invocations.last_mut() {
                        call.impl_header = self.source.get(start..end).map(str::to_owned);
                    }
                }
                ImplItem::Fn(f) => {
                    self.params(&f.sig);
                    self.body(&f.block);
                }
                _ => {}
            }
        }
        let Some(segments) = type_path(&item.self_ty) else {
            return;
        };
        let of_trait = item.trait_.is_some();
        let trait_path = item.trait_.as_ref().map(|(path, _)| path_segments(path));
        if let Some(trait_path) = &trait_path {
            self.lend_through_impl(&segments, trait_path, &item.items);
            if let Some(bounds) = parameter_bounds(&item.generics, &segments) {
                self.out.bounded.push(Bounded {
                    module: self.module.clone(),
                    trait_path: trait_path.clone(),
                    bounds,
                });
            }
        }
        if let Some((path, _)) = &item.trait_
            && let Some(implemented) = path.segments.last()
        {
            self.blanket_impls(&segments, implemented);
        }
        self.out.impls.push(Impl {
            module: self.module.clone(),
            self_ty: segments,
            trait_path,
            items: self.impl_members(item, of_trait),
            literals: string_literals(item),
        });
    }

    /// The items of the impl block `item`, of a trait when `of_trait`.
    fn impl_members(&self, item: &syn::ItemImpl, of_trait: bool) -> Vec<ImplMember> {
        // A trait's items are as visible as the trait.
        let definer = self.definer();
        item.items
            .iter()
            .filter_map(|impl_item| match impl_item {
                ImplItem::Const(c) => Some((
                    &c.ident,
                    ItemKind::AssociatedConst,
                    &c.vis,
                    None,
                    Some(self.value(&c.eq_token, &c.semi_token)),
                    definer.impl_constant(c),
                )),
                ImplItem::Fn(f) => {
                    let end = f.block.brace_token.span.open().byte_range().start;
                    let defaultness = f.modifiers.defaultness.as_ref();
                    let mut signature = self.signature(defaultness, &f.sig, end);
                    if of_trait {
                        signature.types = None;
                    }
                    let definition =
                        definer.function(&f.attrs, defaultness, &f.sig, Some(&f.block), None);
                    Some((
                        &f.sig.ident,
                        ItemKind::Method,
                        &f.vis,
                        Some(signature),
                        None,
                        definition,
                    ))
                }
                ImplItem::Type(t) => Some((
                    &t.ident,
                    ItemKind::AssociatedType,
                    &t.vis,
                    None,
                    None,
                    definer.alias(
                        &t.attrs,
                        t.modifiers.defaultness.as_ref(),
                        &t.type_token,
                        &t.semi_token,
                    ),
                )),
                _ => None,
            })
            .map(
                |(ident, kind, vis, signature, value, definition)| ImplMember {
                    name: strip_raw(&ident.to_string()).to_owned(),
                    kind,
                    reach: impl_reach(of_trait, vis),
                    signature,
                    value,
                    definition: Some(definition),
                    line: line(ident),
                },
            )
            .collect()
    }

    /// Lends `owner` the members of the trait `trait_path` it implements and, when that is
    /// `Deref`, those of the `Target` among the impl's `items`.
    fn lend_through_impl(&mut self, owner: &[String], trait_path: &[String], items: &[ImplItem]) {
        let target = items.iter().find_map(|item| match item {
            ImplItem::Type(t) if t.ident == "Target" => type_path(&t.ty),
            _ => None,
        });
        let is_deref = trait_path.last().is_some_and(|name| name == "Deref");
        for source in [Some(trait_path.to_vec()), target.filter(|_| is_deref)] {
            self.out.lends.extend(source.map(|source| Lend {
                module: self.module.clone(),
                owner: owner.to_vec(),
                source,
            }));
        }
    }

    /// Records the traits the standard library implements for `owner`, and for the type a
    /// conversion starts from, because `owner` implements the trait `implemented` names.
    fn blanket_impls(&mut self, owner: &[String], implemented: &syn::PathSegment) {
        let name = implemented.ident.to_string();
        let (for_owner, for_argument): (&[&str], &[&str]) = match name.as_str() {
            "Clone" => (&["ToOwned"], &[]),
            "Display" => (&["ToString"], &[]),
            "From" => (&["TryFrom"], &["Into", "TryInto"]),
            "Future" => (&["IntoFuture"], &[]),
            "Into" => (&["TryInto"], &["TryFrom"]),
            "Iterator" => (&["IntoIterator"], &[]),
            "TryFrom" => (&[], &["TryInto"]),
            _ => return,
        };
        let argument = if let syn::PathArguments::AngleBracketed(arguments) = &implemented.arguments
            && let Some(syn::GenericArgument::Type(ty)) = arguments.args.first()
        {
            type_path(ty)
        } else {
            None
        };
        let granted = for_owner.iter().map(|name| (owner, name)).chain(
            argument
                .iter()
                .flat_map(|argument| for_argument.iter().map(|name| (argument.as_slice(), name))),
        );
        for (owner, name) in granted {
            self.out.blanket.push(Lend {
                module: self.module.clone(),
                owner: owner.to_vec(),
                source: vec![(*name).to_owned()],
            });
        }
    }

    /// A type alias declares its name and, for a plain path target, aliases the target's
    /// members.
    fn type_alias(&mut self, item: &syn::ItemType) {
        let name = item.ident.to_string();
        self.decl(&item.ident, ItemKind::TypeAlias, &item.vis);
        let definition = self.definer().alias(
            &item.attrs,
            item.modifiers.defaultness.as_ref(),
            &item.type_token,
            &item.semi_token,
        );
        self.define(&[&name], ItemKind::TypeAlias, definition);
        if let Some(source) = type_path(&item.ty) {
            self.out.uses.push(Use {
                module: self.module.clone(),
                source,
                name: Some(strip_raw(&name).to_owned()),
                public: is_pub(&item.vis),
                line: line(&item.ident),
            });
        }
    }

    fn uses(&mut self, tree: &UseTree, prefix: &mut Vec<String>, exported: bool, public: bool) {
        match tree {
            UseTree::Path(path) => {
                prefix.push(strip_raw(&path.ident.to_string()).to_owned());
                self.uses(&path.tree, prefix, exported, public);
                prefix.pop();
            }
            UseTree::Name(name) => {
                let at = line(&name.ident);
                let ident = strip_raw(&name.ident.to_string()).to_owned();
                let (source, name) = if ident == "self" {
                    (prefix.clone(), prefix.last().cloned())
                } else {
                    let mut source = prefix.clone();
                    source.push(ident.clone());
                    (source, Some(ident))
                };
                if name.is_some() {
                    let decl = Use {
                        module: self.module.clone(),
                        source,
                        name,
                        public,
                        line: at,
                    };
                    if exported {
                        self.out.uses.push(decl);
                    } else {
                        self.out.imports.push(decl);
                    }
                }
            }
            UseTree::Rename(rename) => {
                let ident = strip_raw(&rename.ident.to_string()).to_owned();
                let alias = strip_raw(&rename.rename.to_string()).to_owned();
                if alias == "_" {
                    return;
                }
                let mut source = prefix.clone();
                if ident != "self" {
                    source.push(ident);
                }
                self.out.uses.push(Use {
                    module: self.module.clone(),
                    source,
                    name: Some(alias),
                    public,
                    line: line(&rename.rename),
                });
            }
            UseTree::Glob(glob) if exported => self.out.uses.push(Use {
                module: self.module.clone(),
                source: prefix.clone(),
                name: None,
                public,
                line: span_line(glob.star_token.spans[0]),
            }),
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.uses(tree, prefix, exported, public);
                }
            }
            UseTree::Glob(_) => {}
        }
    }

    fn params(&mut self, signature: &syn::Signature) {
        let mut names = Vec::new();
        for input in &signature.inputs {
            if let syn::FnArg::Typed(typed) = input {
                bound_names(&typed.pat, &mut names);
            }
        }
        for name in names {
            self.local(name);
        }
        self.generics(&signature.generics);
    }

    /// Records the names of the type and const parameters `generics` declares.
    fn generics(&mut self, generics: &syn::Generics) {
        for param in &generics.params {
            let ident = match param {
                syn::GenericParam::Type(param) => &param.ident,
                syn::GenericParam::Const(param) => &param.ident,
                syn::GenericParam::Lifetime(_) => continue,
            };
            self.local(strip_raw(&ident.to_string()).to_owned());
        }
    }

    /// Records the name of every item `block` declares at any depth, which a mention can
    /// name although no path reaches it, and every name a `quote!` family invocation in it
    /// declares.
    fn body(&mut self, block: &syn::Block) {
        struct Declared<'c, 's>(&'c mut Collector<'s>);

        impl<'ast> Visit<'ast> for Declared<'_, '_> {
            fn visit_item(&mut self, item: &'ast Item) {
                if let Some(ident) = declared_ident(item) {
                    self.0.local(strip_raw(&ident.to_string()).to_owned());
                }
                syn::visit::visit_item(self, item);
            }

            fn visit_macro(&mut self, mac: &'ast syn::Macro) {
                let name = mac.path.segments.last().map(|last| last.ident.to_string());
                if !matches!(
                    name.as_deref(),
                    Some("quote" | "quote_spanned" | "parse_quote" | "parse_quote_spanned")
                ) {
                    return;
                }
                self.0
                    .out
                    .quoted
                    .extend(quoted_declarations(mac.tokens.clone()));
            }
        }

        Declared(self).visit_block(block);
    }

    fn local(&mut self, name: String) {
        if name != "_" && !self.out.locals.contains(&name) {
            self.out.locals.push(name);
        }
    }

    fn invocation(&mut self, mac: &syn::Macro, item_position: bool) {
        let Some(last) = mac.path.segments.last() else {
            return;
        };
        self.out.invocations.push(Invocation {
            module: self.module.clone(),
            name: strip_raw(&last.ident.to_string()).to_owned(),
            path: mac
                .path
                .segments
                .iter()
                .map(|segment| strip_raw(&segment.ident.to_string()).to_owned())
                .collect(),
            idents: if item_position {
                Vec::new()
            } else {
                idents(&mac.tokens)
            },
            tokens: item_position.then(|| mac.tokens.to_string()),
            impl_header: None,
        });
    }
}

/// The named fields of a struct, union or variant with their visibility and spellings.
fn named_fields(
    fields: &syn::punctuated::Punctuated<syn::Field, syn::Token![,]>,
    container: &Container,
) -> Vec<Member> {
    fields
        .iter()
        .filter_map(|field| {
            let ident = field.ident.as_ref()?;
            let name = ident.to_string();
            let spellings = container.field(strip_raw(&name), &field.attrs);
            Some((
                name,
                ItemKind::Field,
                Reach::of(&field.vis),
                spellings,
                line(ident),
            ))
        })
        .collect()
}

/// The reach of an item of an impl block declared with `vis`, a trait impl's items reaching as
/// far as the trait.
fn impl_reach(of_trait: bool, vis: &Visibility) -> Reach {
    if of_trait {
        Reach::Owner
    } else {
        Reach::of(vis)
    }
}

/// Where `item` starts and ends in the parsed text, in bytes, its outer attributes and doc
/// comments included.
fn mod_span(item: &syn::ItemMod) -> (usize, usize) {
    let outer = item
        .attrs
        .iter()
        .filter(|attr| matches!(attr.style, syn::AttrStyle::Outer))
        .map(|attr| attr.pound_token.span);
    let visibility = match &item.vis {
        Visibility::Public(token) => Some(token.span),
        Visibility::Restricted(restricted) => Some(restricted.pub_token.span),
        Visibility::Inherited => None,
    };
    let start = outer
        .chain(visibility)
        .chain(item.unsafety.as_ref().map(|token| token.span))
        .chain([item.mod_token.span])
        .map(|span| span.byte_range().start)
        .min()
        .unwrap_or_default();
    let end = match &item.content {
        Some((brace, _)) => brace.span.close(),
        None => {
            item.semi
                .as_ref()
                .expect("a `mod` without a body ends in `;`")
                .span
        }
    };
    (start, end.byte_range().end)
}

/// The name `item` declares, when it declares one.
fn declared_ident(item: &Item) -> Option<&syn::Ident> {
    match item {
        Item::Const(item) => Some(&item.ident),
        Item::Enum(item) => Some(&item.ident),
        Item::Fn(item) => Some(&item.sig.ident),
        Item::Macro(item) => item.ident.as_ref(),
        Item::Mod(item) => Some(&item.ident),
        Item::Static(item) => Some(&item.ident),
        Item::Struct(item) => Some(&item.ident),
        Item::Trait(item) => Some(&item.ident),
        Item::TraitAlias(item) => Some(&item.ident),
        Item::Type(item) => Some(&item.ident),
        Item::Union(item) => Some(&item.ident),
        _ => None,
    }
}

/// The line of `ident` in the parsed text.
fn line(ident: &syn::Ident) -> u32 {
    span_line(ident.span())
}

/// The line `span` starts at in the parsed text.
fn span_line(span: proc_macro2::Span) -> u32 {
    u32::try_from(span.start().line).expect("files have fewer than 2^32 lines")
}

/// The names `pattern` binds.
fn bound_names(pattern: &syn::Pat, out: &mut Vec<String>) {
    match pattern {
        syn::Pat::Ident(ident) => {
            out.push(strip_raw(&ident.ident.to_string()).to_owned());
            if let Some((_, sub)) = &ident.subpat {
                bound_names(sub, out);
            }
        }
        syn::Pat::Tuple(tuple) => tuple.elems.iter().for_each(|p| bound_names(p, out)),
        syn::Pat::TupleStruct(tuple) => tuple.elems.iter().for_each(|p| bound_names(p, out)),
        syn::Pat::Slice(slice) => slice.elems.iter().for_each(|p| bound_names(p, out)),
        syn::Pat::Or(or) => or.cases.iter().for_each(|p| bound_names(p, out)),
        syn::Pat::Struct(structure) => structure
            .fields
            .iter()
            .for_each(|field| bound_names(&field.pat, out)),
        syn::Pat::Reference(reference) => bound_names(&reference.pat, out),
        syn::Pat::Paren(paren) => bound_names(&paren.pat, out),
        _ => {}
    }
}

fn is_pub(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

/// The segments of a path type without `qself` or generic arguments.
fn type_path(ty: &Type) -> Option<Vec<String>> {
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    Some(path_segments(&path.path))
}

/// Whether a syntax node names `parameter`.
struct Mentions<'a> {
    parameter: &'a syn::Ident,
    found: bool,
}

impl Visit<'_> for Mentions<'_> {
    fn visit_ident(&mut self, ident: &syn::Ident) {
        self.found |= ident == self.parameter;
    }
}

/// The paths of the traits bounding the type parameter `path` names, inline or in the `where`
/// clause of `generics`. `None` when it names no type parameter, or one that only bounds on other
/// types restrict, as `&T: IntoIterator` does.
fn parameter_bounds(generics: &syn::Generics, path: &[String]) -> Option<Vec<Vec<String>>> {
    let [name] = path else {
        return None;
    };
    let parameter = generics
        .type_params()
        .find(|parameter| strip_raw(&parameter.ident.to_string()) == name)?;
    let mut bounds: Vec<_> = parameter.bounds.iter().collect();
    let mut elsewhere = Mentions {
        parameter: &parameter.ident,
        found: false,
    };
    for other in generics.type_params() {
        if other.ident != parameter.ident {
            elsewhere.visit_type_param(other);
        }
    }
    for predicate in generics.where_clause.iter().flat_map(|c| &c.predicates) {
        match predicate {
            syn::WherePredicate::Type(bounded)
                if type_path(&bounded.bounded_ty).as_deref() == Some(path) =>
            {
                bounds.extend(&bounded.bounds);
            }
            _ => elsewhere.visit_where_predicate(predicate),
        }
    }
    let traits: Vec<_> = bounds
        .into_iter()
        .filter_map(|bound| match bound {
            syn::TypeParamBound::Trait(bound) => Some(path_segments(&bound.path)),
            _ => None,
        })
        .filter(|path| {
            path.last()
                .is_some_and(|name| !IMPLICIT_TRAITS.contains(&name.as_str()))
        })
        .collect();
    (!traits.is_empty() || !elsewhere.found).then_some(traits)
}

/// The segments of `path` without generic arguments.
fn path_segments(path: &syn::Path) -> Vec<String> {
    path.segments
        .iter()
        .map(|s| strip_raw(&s.ident.to_string()).to_owned())
        .collect()
}

/// The file an `include!` reads, when its argument is a string `concat!` and `env!` spell
/// without the build.
fn include_path(mac: &syn::Macro) -> Option<(IncludeBase, String)> {
    if !mac.path.is_ident("include") {
        return None;
    }
    let mut spelled = Spelled::default();
    spelled.push(&mac.parse_body().ok()?)?;
    if !spelled.package {
        return Some((IncludeBase::File, spelled.text));
    }
    // `CARGO_MANIFEST_DIR` has no trailing separator, so the rest starts with one.
    if !spelled.text.starts_with('/') {
        return None;
    }
    spelled.text.remove(0);
    Some((IncludeBase::Package, spelled.text))
}

/// The string an `include!` argument evaluates to, its leading `env!("CARGO_MANIFEST_DIR")`
/// kept apart as `package`.
#[derive(Default)]
struct Spelled {
    package: bool,
    text: String,
}

impl Spelled {
    /// Appends the string `expr` evaluates to, `None` when that needs the build.
    fn push(&mut self, expr: &syn::Expr) -> Option<()> {
        if let Some(text) = string_literal(expr) {
            self.text.push_str(&text);
            return Some(());
        }
        let syn::Expr::Macro(call) = expr else {
            return None;
        };
        let concat = call.mac.path.is_ident("concat");
        if !concat && !call.mac.path.is_ident("env") {
            return None;
        }
        let args = call
            .mac
            .parse_body_with(
                syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated,
            )
            .ok()?;
        if concat {
            return args.iter().try_for_each(|arg| self.push(arg));
        }
        let first = !self.package && self.text.is_empty();
        let manifest_dir =
            args.first().and_then(string_literal).as_deref() == Some("CARGO_MANIFEST_DIR");
        (first && manifest_dir).then(|| self.package = true)
    }
}

/// Every identifier in the tokens `text`, deduplicated.
pub(crate) fn text_idents(text: &str) -> Vec<String> {
    let found = text
        .parse::<TokenStream>()
        .map(|tokens| idents(&tokens))
        .unwrap_or_default();
    proc_macro2::extra::invalidate_current_thread_spans();
    found
}

/// Every identifier in `tokens`, deduplicated.
fn idents(tokens: &TokenStream) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![tokens.clone()];
    while let Some(stream) = stack.pop() {
        for tree in stream {
            match tree {
                TokenTree::Ident(ident) => {
                    let name = strip_raw(&ident.to_string()).to_owned();
                    if seen.insert(name.clone()) {
                        out.push(name);
                    }
                }
                TokenTree::Group(group) => stack.push(group.stream()),
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }
    out
}

/// The names a `quote!` body `tokens` declares, each the identifier right after `fn`, `struct`,
/// `enum`, `union`, `type`, `trait`, `mod`, `const` or `static`. A path the body only uses, such
/// as `diesel::sql_types::Integer`, and an interpolated `#name` declare nothing.
fn quoted_declarations(tokens: TokenStream) -> Vec<String> {
    const DECLARING: [&str; 9] = [
        "fn", "struct", "enum", "union", "type", "trait", "mod", "const", "static",
    ];
    let mut out = Vec::new();
    let mut stack = vec![tokens];
    while let Some(stream) = stack.pop() {
        let mut declaring = false;
        for tree in stream {
            declaring = match tree {
                TokenTree::Ident(ident) => {
                    let name = ident.to_string();
                    let keyword = DECLARING.contains(&name.as_str());
                    if declaring && !keyword && name != "_" {
                        out.push(strip_raw(&name).to_owned());
                    }
                    keyword
                }
                TokenTree::Group(group) => {
                    stack.push(group.stream());
                    false
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => false,
            };
        }
    }
    out
}

/// Adds the last segment of each macro the attribute `meta` applies to `macros`.
fn applied_macros(meta: &syn::Meta, macros: &mut Vec<String>) {
    let path = meta.path();
    if path.is_ident("doc") {
        return;
    }
    let conditional = path.is_ident("cfg_attr");
    if !conditional && !path.is_ident("derive") {
        macros.extend(path.segments.last().map(|last| last.ident.to_string()));
        return;
    }
    let Ok(arguments) = meta.require_list().and_then(|list| {
        list.parse_args_with(
            syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
        )
    }) else {
        return;
    };
    for argument in arguments.iter().skip(usize::from(conditional)) {
        if conditional {
            applied_macros(argument, macros);
        } else {
            let last = argument.path().segments.last();
            macros.extend(last.map(|last| last.ident.to_string()));
        }
    }
}

/// `#[path = "..."]` values, then those inside `#[cfg_attr(predicate, path = "...")]`.
fn path_attributes(attrs: &[Attribute]) -> (Vec<String>, Vec<String>) {
    let mut direct = Vec::new();
    let mut conditional = Vec::new();
    for attr in attrs {
        if attr.path().is_ident("path") {
            if let Ok(value) = attr.meta.require_name_value() {
                direct.extend(string_literal(&value.value));
            }
        } else if attr.path().is_ident("cfg_attr") {
            let parsed = attr.parse_args_with(
                syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
            );
            for meta in parsed.iter().flat_map(|metas| metas.iter().skip(1)) {
                if let syn::Meta::NameValue(value) = meta
                    && value.path.is_ident("path")
                {
                    conditional.extend(string_literal(&value.value));
                }
            }
        }
    }
    (direct, conditional)
}

fn string_literal(expr: &syn::Expr) -> Option<String> {
    match expr {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(s),
            ..
        }) => Some(s.value()),
        _ => None,
    }
}

/// The values of the string literals in `item` outside attributes, sorted and deduplicated.
fn string_literals(item: &syn::ItemImpl) -> Vec<String> {
    struct Literals(Vec<String>);
    impl<'ast> Visit<'ast> for Literals {
        fn visit_attribute(&mut self, _: &'ast Attribute) {}

        fn visit_lit_str(&mut self, literal: &'ast syn::LitStr) {
            self.0.push(literal.value());
        }
    }
    let mut literals = Literals(Vec::new());
    literals.visit_item_impl(item);
    literals.0.sort_unstable();
    literals.0.dedup();
    literals.0
}

/// `name` without a leading `r#`.
pub(crate) fn strip_raw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::{FileItems, IncludeBase, ItemKind, parse_expansion};

    /// The named items of `out`, in order.
    fn named(out: &FileItems) -> Vec<(Vec<String>, ItemKind, bool, Option<String>)> {
        out.items
            .iter()
            .map(|d| {
                let types = d.signature.as_ref().and_then(|s| s.types.clone());
                (d.path.clone(), d.kind, d.is_public(), types)
            })
            .collect()
    }

    /// The re-exports of `out`, in order.
    fn reexports(out: &FileItems) -> Vec<(Vec<String>, Option<String>, bool)> {
        out.uses
            .iter()
            .map(|u| (u.source.clone(), u.name.clone(), u.public))
            .collect()
    }

    #[test]
    fn only_an_include_spelled_without_the_build_names_a_file() {
        let source = concat!(
            "include!(\"lit.rs\");\n",
            "include!(concat!(\"a/\", \"b.rs\"));\n",
            "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/tests/c.rs\"));\n",
            "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"tests/d.rs\"));\n",
            "include!(concat!(env!(\"OUT_DIR\"), \"/e.rs\"));\n",
            "include!(concat!(\"f/\", env!(\"CARGO_MANIFEST_DIR\")));\n",
            "include!(stringify!(g));\n",
            "include!(PATH);\n",
        );
        let out = parse_expansion(source).expect("the includes parse");
        let includes: Vec<(IncludeBase, &str)> = out
            .includes
            .iter()
            .map(|i| (i.base, i.path.as_str()))
            .collect();
        assert_eq!(
            includes,
            [
                (IncludeBase::File, "lit.rs"),
                (IncludeBase::File, "a/b.rs"),
                (IncludeBase::Package, "tests/c.rs"),
            ]
        );
    }

    #[test]
    fn a_malformed_trailing_item_fails_the_whole_expansion() {
        let source = "pub fn ok() -> u8 {\n    1\n}\nstruct;\n";
        assert!(parse_expansion(source).is_err());
        let unterminated = "pub fn ok() -> u8 {\n    1\n}\nfn broken(\n";
        assert!(parse_expansion(unterminated).is_err());
    }

    #[test]
    fn a_multi_item_expansion_keeps_its_declarations_and_signatures() {
        let source = "\n#![doc = \"Geometry\"]\npub use crate::geo::{Circle, Circle as Ring};\npub trait Shape: Default {\n    fn area(&self) -> f64;\n}\npub struct Point {\n    pub x: u32,\n    pub y: u32,\n}\npub fn distance(a: u32, b: &u32) -> f64 {\n    0.\n}\nimpl Point {\n    pub fn norm(self, scale: u32) -> f64 {\n        0.\n    }\n}\n";
        let out = parse_expansion(source).expect("a valid expansion parses");
        assert_eq!(
            named(&out),
            vec![
                (vec!["Shape".into()], ItemKind::Trait, true, None),
                (
                    vec!["Shape".into(), "area".into()],
                    ItemKind::Method,
                    true,
                    Some("(& self) -> f64".into())
                ),
                (vec!["Point".into()], ItemKind::Struct, true, None),
                (
                    vec!["Point".into(), "x".into()],
                    ItemKind::Field,
                    true,
                    None
                ),
                (
                    vec!["Point".into(), "y".into()],
                    ItemKind::Field,
                    true,
                    None
                ),
                (
                    vec!["distance".into()],
                    ItemKind::Function,
                    true,
                    Some("(u32, & u32) -> f64".into())
                ),
            ]
        );
        assert_eq!(
            reexports(&out),
            vec![
                (
                    vec!["crate".into(), "geo".into(), "Circle".into()],
                    Some("Circle".into()),
                    true
                ),
                (
                    vec!["crate".into(), "geo".into(), "Circle".into()],
                    Some("Ring".into()),
                    true
                ),
            ]
        );
        assert_eq!(out.impls[0].self_ty, ["Point"]);
        let items: Vec<_> = out.impls[0]
            .items
            .iter()
            .map(|member| {
                (
                    member.name.as_str(),
                    member.kind,
                    member.is_public(),
                    member.signature.as_ref().and_then(|s| s.types.as_deref()),
                )
            })
            .collect();
        assert_eq!(
            items,
            [("norm", ItemKind::Method, true, Some("(self, u32) -> f64"))]
        );
        assert_eq!(out.lends[0].owner, ["Shape"]);
        assert_eq!(out.lends[0].source, ["Default"]);
        assert_eq!(out.locals, ["a", "b", "scale"]);
    }
}
