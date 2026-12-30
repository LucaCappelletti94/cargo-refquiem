//! Digests of what a declaration says, which tell whether a range changed it.

use proc_macro2::Span;
use serde::{Deserialize, Serialize};
use syn::punctuated::Punctuated;
use syn::{Attribute, Fields, Token, TraitItem, Visibility};

use crate::resolve::Named;

/// What a declaration says, as digests of its tokens. Whitespace, comments, visibility and
/// attributes other than `serde` and `repr` leave every digest as it is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Definition {
    /// Its signature, fields, variants, items, bounds or target.
    pub(crate) shape: u64,
    /// The initializer of a `const` or `static`, zero without one.
    pub(crate) value: u64,
    /// The body of a function or method, zero without one.
    pub(crate) body: u64,
    /// The shape of an enum without its variants, of a struct without its named fields or of
    /// a trait without its items, zero for other items.
    pub(crate) frame: u64,
    /// The definition of the variant or named field declared at its path, which a method or
    /// associated item sharing the path in another namespace leaves alone.
    pub(crate) member: Option<Member>,
    /// Whether a member added before an existing one changes what code observes of it, as it
    /// moves the discriminant of a variant of an enum with a `repr`, an explicit discriminant
    /// or no variant holding fields, and the layout of a field of a struct with a `repr`.
    pub(crate) fixed_order: bool,
}

/// What a variant or a named field says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Member {
    pub(crate) shape: u64,
    /// Its position among its siblings counted from one, zero for a path declared at
    /// different positions.
    pub(crate) place: u32,
    /// The modules that can name it.
    pub(crate) reach: Reach,
}

/// The modules that can name a member, which text in any other module cannot describe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Reach {
    /// Every module reaching its owner, as for a `pub` field, a variant or a variant's field.
    Owner,
    /// The module this many levels above the one declaring its owner, and its descendants.
    /// A private field reaches zero levels up, a `pub(super)` field one.
    Up(u8),
    /// The module of the owner's crate whose path below the crate root is this many leading
    /// segments of the module declaring its owner, and its descendants. A `pub(crate)` field
    /// reaches zero segments down.
    Down(u8),
}

impl Reach {
    /// The reach of a named field of a struct or union declared with `vis`.
    pub(crate) fn of(vis: &Visibility) -> Self {
        let restricted = match vis {
            Visibility::Public(_) => return Self::Owner,
            Visibility::Inherited => return Self::Up(0),
            Visibility::Restricted(restricted) => &restricted.path,
        };
        let levels = |count: usize| u8::try_from(count).unwrap_or(u8::MAX);
        let segments = &restricted.segments;
        let is = |segment: &syn::PathSegment, keyword: &str| segment.ident == keyword;
        if restricted.leading_colon.is_none()
            && segments
                .iter()
                .all(|segment| is(segment, "self") || is(segment, "super"))
        {
            let supers = segments.iter().filter(|segment| is(segment, "super"));
            return Self::Up(levels(supers.count()));
        }
        // The 2015 edition reads a path not starting at `crate` from the crate root too.
        let rooted = segments.first().is_some_and(|segment| is(segment, "crate"));
        Self::Down(levels(segments.len() - usize::from(rooted)))
    }

    /// How many leading segments of the module it counts from, `declaring` segments long, name
    /// the module whose descendants alone it reaches, `None` when it reaches as far as its owner.
    pub(crate) fn scope(self, declaring: usize) -> Option<usize> {
        match self {
            Self::Owner => None,
            Self::Up(levels) => Some(declaring.saturating_sub(levels.into()).max(1)),
            Self::Down(depth) => Some(declaring.min(usize::from(depth) + 1)),
        }
    }
}

impl Definition {
    /// The definition of a declaration that says `self` and `other` at once, as two
    /// declarations of one path under different `cfg`s, or a field and a method of one name,
    /// do, the same in whichever order.
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            shape: self.shape.wrapping_add(other.shape),
            value: self.value.wrapping_add(other.value),
            body: self.body.wrapping_add(other.body),
            frame: self.frame.wrapping_add(other.frame),
            member: match (self.member, other.member) {
                (Some(one), Some(two)) => Some(Member {
                    shape: one.shape.wrapping_add(two.shape),
                    place: if one.place == two.place { one.place } else { 0 },
                    reach: if one.reach == two.reach {
                        one.reach
                    } else {
                        Reach::Owner
                    },
                }),
                (one, two) => one.or(two),
            },
            fixed_order: self.fixed_order || other.fixed_order,
        }
    }

    /// The definition of the method or associated constant merged with a named field of its
    /// path, `None` where the path declares only one of the two.
    pub(crate) fn beside_field(self) -> Option<Self> {
        let shape = self.shape.wrapping_sub(self.member?.shape);
        (shape != 0).then_some(Self {
            shape,
            member: None,
            ..self
        })
    }

    /// The definition of a variant or named field saying `self` at `place`, reaching `reach`.
    fn member(self, place: u32, reach: Reach) -> Self {
        Self {
            member: Some(Member {
                shape: self.shape,
                place,
                reach,
            }),
            ..self
        }
    }
}

/// A byte range of the source.
type Range = (usize, usize);

/// Digests declarations of the text the spans count from.
pub(crate) struct Definer<'s> {
    pub(crate) source: &'s str,
    /// The paths of the text naming an item spelled another way, which a digest reads as
    /// that item, in source order.
    pub(crate) named: &'s [Named],
}

impl Definer<'_> {
    pub(crate) fn constant(&self, item: &syn::ItemConst) -> Definition {
        let start = first(&[
            item.modifiers.defaultness.as_ref().map(|t| t.span),
            Some(item.const_token.span),
        ]);
        self.initialized(&item.attrs, start, &item.eq_token, &item.semi_token)
    }

    pub(crate) fn statik(&self, item: &syn::ItemStatic) -> Definition {
        self.initialized(
            &item.attrs,
            begin(item.static_token.span),
            &item.eq_token,
            &item.semi_token,
        )
    }

    pub(crate) fn impl_constant(&self, item: &syn::ImplItemConst) -> Definition {
        let start = first(&[
            item.modifiers.defaultness.as_ref().map(|t| t.span),
            Some(item.const_token.span),
        ]);
        self.initialized(&item.attrs, start, &item.eq_token, &item.semi_token)
    }

    /// A function or method, `body` absent for a declaration ending at `semi`.
    pub(crate) fn function(
        &self,
        attrs: &[Attribute],
        defaultness: Option<&Token![default]>,
        signature: &syn::Signature,
        body: Option<&syn::Block>,
        semi: Option<&Token![;]>,
    ) -> Definition {
        let start = signature_start(defaultness, signature);
        let (stop, body) = match body {
            Some(block) => {
                let open = block.brace_token.span.open().byte_range().start;
                let close = block.brace_token.span.close().byte_range().end;
                (open, self.digest(&[], (open, close), &[]))
            }
            None => (
                semi.map_or(self.source.len(), |semi| begin(semi.spans[0])),
                0,
            ),
        };
        Definition {
            shape: self.digest(attrs, (start, stop), &[]),
            body,
            ..Definition::default()
        }
    }

    pub(crate) fn structure(&self, item: &syn::ItemStruct) -> Definition {
        let start = begin(item.struct_token.span);
        // Only a struct with named fields ends at its brace, the others at their `;`.
        let (stop, frame) = match &item.fields {
            Fields::Named(fields) => {
                let brace = fields.brace_token.span;
                let stop = brace.close().byte_range().end;
                let inside = (brace.open().byte_range().end, begin(brace.close()));
                (stop, self.digest(&item.attrs, (start, stop), &[inside]))
            }
            Fields::Unnamed(_) | Fields::Unit => {
                let stop = item
                    .semi_token
                    .as_ref()
                    .map_or(self.source.len(), |semi| finish(semi.spans[0]));
                (stop, 0)
            }
        };
        let mut holes = Vec::new();
        field_holes(&item.fields, &mut holes);
        Definition {
            frame,
            fixed_order: has_repr(&item.attrs),
            ..self.shaped(&item.attrs, (start, stop), &holes)
        }
    }

    pub(crate) fn union(&self, item: &syn::ItemUnion) -> Definition {
        let stop = item.fields.brace_token.span.close().byte_range().end;
        let mut holes = Vec::new();
        for field in &item.fields.named {
            member_holes(&field.attrs, Some(&field.vis), &mut holes);
        }
        self.shaped(&item.attrs, (begin(item.union_token.span), stop), &holes)
    }

    pub(crate) fn enumeration(&self, item: &syn::ItemEnum) -> Definition {
        let start = begin(item.enum_token.span);
        let brace = item.brace_token.span;
        let stop = brace.close().byte_range().end;
        let mut holes = Vec::new();
        for variant in &item.variants {
            member_holes(&variant.attrs, None, &mut holes);
            field_holes(&variant.fields, &mut holes);
        }
        let inside = (brace.open().byte_range().end, begin(brace.close()));
        let castable = item.variants.iter().all(|v| v.fields.is_empty());
        let explicit = item.variants.iter().any(|v| v.discriminant.is_some());
        Definition {
            frame: self.digest(&item.attrs, (start, stop), &[inside]),
            fixed_order: has_repr(&item.attrs) || castable || explicit,
            ..self.shaped(&item.attrs, (start, stop), &holes)
        }
    }

    /// Each named field of a struct, union or variant with its definition, `close` being
    /// the closing brace of the fields and `reach` telling each field's reach from its
    /// visibility.
    pub(crate) fn fields<'f>(
        &self,
        fields: &'f Punctuated<syn::Field, Token![,]>,
        close: Span,
        reach: impl Fn(&Visibility) -> Reach,
    ) -> Vec<(&'f syn::Ident, Definition)> {
        fields
            .pairs()
            .zip(1..)
            .filter_map(|(pair, place)| {
                let field = pair.value();
                let ident = field.ident.as_ref()?;
                let stop = pair
                    .punct()
                    .map_or(begin(close), |comma| begin(comma.spans[0]));
                let range = (begin(ident.span()), stop);
                let definition = self
                    .shaped(&field.attrs, range, &[])
                    .member(place, reach(&field.vis));
                Some((ident, definition))
            })
            .collect()
    }

    /// Each variant of `item` with its definition.
    pub(crate) fn variants<'v>(
        &self,
        item: &'v syn::ItemEnum,
    ) -> Vec<(&'v syn::Ident, Definition)> {
        let close = item.brace_token.span.close();
        item.variants
            .pairs()
            .zip(1..)
            .map(|(pair, place)| {
                let variant = pair.value();
                let stop = pair
                    .punct()
                    .map_or(begin(close), |comma| begin(comma.spans[0]));
                let mut holes = Vec::new();
                field_holes(&variant.fields, &mut holes);
                let range = (begin(variant.ident.span()), stop);
                let definition = self
                    .shaped(&variant.attrs, range, &holes)
                    .member(place, Reach::Owner);
                (&variant.ident, definition)
            })
            .collect()
    }

    /// A trait: its bounds and its items' names and signatures, without their default
    /// bodies and values, its frame keeping macro invocations among its items.
    pub(crate) fn trait_definition(&self, item: &syn::ItemTrait) -> Definition {
        let start = first(&[
            item.unsafety.as_ref().map(|t| t.span),
            item.modifiers.auto_token.as_ref().map(|t| t.span),
            Some(item.trait_token.span),
        ]);
        let stop = item.brace_token.span.close().byte_range().end;
        let mut holes = Vec::new();
        let mut members = Vec::new();
        for trait_item in &item.items {
            match trait_item {
                TraitItem::Const(c) => {
                    member_holes(&c.attrs, None, &mut holes);
                    if let Some((eq, _)) = &c.default {
                        holes.push((begin(eq.spans[0]), begin(c.semi_token.spans[0])));
                    }
                    let keyword = first(&[
                        c.modifiers.defaultness.as_ref().map(|t| t.span),
                        Some(c.const_token.span),
                    ]);
                    members.push(member_range(
                        &c.attrs,
                        keyword,
                        finish(c.semi_token.spans[0]),
                    ));
                }
                TraitItem::Fn(f) => {
                    member_holes(&f.attrs, None, &mut holes);
                    let end = match &f.default {
                        Some(block) => {
                            let close = block.brace_token.span.close().byte_range().end;
                            holes.push((block.brace_token.span.open().byte_range().start, close));
                            close
                        }
                        None => f
                            .semi_token
                            .as_ref()
                            .map_or(stop, |semi| finish(semi.spans[0])),
                    };
                    let keyword = signature_start(f.modifiers.defaultness.as_ref(), &f.sig);
                    members.push(member_range(&f.attrs, keyword, end));
                }
                TraitItem::Type(t) => {
                    member_holes(&t.attrs, None, &mut holes);
                    let keyword = first(&[
                        t.modifiers.defaultness.as_ref().map(|t| t.span),
                        Some(t.type_token.span),
                    ]);
                    members.push(member_range(
                        &t.attrs,
                        keyword,
                        finish(t.semi_token.spans[0]),
                    ));
                }
                TraitItem::Macro(m) => member_holes(&m.attrs, None, &mut holes),
                _ => {}
            }
        }
        Definition {
            frame: self.digest(&item.attrs, (start, stop), &members),
            ..self.shaped(&item.attrs, (start, stop), &holes)
        }
    }

    pub(crate) fn trait_constant(&self, item: &syn::TraitItemConst) -> Definition {
        let start = first(&[
            item.modifiers.defaultness.as_ref().map(|t| t.span),
            Some(item.const_token.span),
        ]);
        let semi = begin(item.semi_token.spans[0]);
        match &item.default {
            Some((eq, _)) => self.initialized(&item.attrs, start, eq, &item.semi_token),
            None => self.shaped(&item.attrs, (start, semi), &[]),
        }
    }

    /// A type alias, an associated type or a foreign type, from its first token to `semi`.
    pub(crate) fn alias(
        &self,
        attrs: &[Attribute],
        defaultness: Option<&Token![default]>,
        type_token: &Token![type],
        semi: &Token![;],
    ) -> Definition {
        let start = first(&[defaultness.map(|t| t.span), Some(type_token.span)]);
        self.shaped(attrs, (start, begin(semi.spans[0])), &[])
    }

    pub(crate) fn trait_alias(&self, item: &syn::ItemTraitAlias) -> Definition {
        let range = (
            begin(item.trait_token.span),
            begin(item.semi_token.spans[0]),
        );
        self.shaped(&item.attrs, range, &[])
    }

    pub(crate) fn foreign_static(&self, item: &syn::ForeignItemStatic) -> Definition {
        let start = match &item.safety {
            syn::Safety::Safe(t) => begin(t.span),
            syn::Safety::Unsafe(t) => begin(t.span),
            syn::Safety::Default => begin(item.static_token.span),
        };
        self.shaped(&item.attrs, (start, begin(item.semi_token.spans[0])), &[])
    }

    /// A `const` or `static` whose shape runs from `start` to `eq` and whose value from `eq`
    /// to `semi`.
    fn initialized(
        &self,
        attrs: &[Attribute],
        start: usize,
        eq: &Token![=],
        semi: &Token![;],
    ) -> Definition {
        let eq = eq.spans[0].byte_range();
        Definition {
            shape: self.digest(attrs, (start, eq.start), &[]),
            value: self.digest(&[], (eq.end, begin(semi.spans[0])), &[]),
            ..Definition::default()
        }
    }

    fn shaped(&self, attrs: &[Attribute], range: Range, holes: &[Range]) -> Definition {
        Definition {
            shape: self.digest(attrs, range, holes),
            ..Definition::default()
        }
    }

    /// The digest of the counted `attrs` followed by the tokens of `range` outside `holes`.
    fn digest(&self, attrs: &[Attribute], range: Range, holes: &[Range]) -> u64 {
        let mut hash = Fnv::new();
        for attr in attrs.iter().filter(|attr| counted(attr)) {
            self.feed(&mut hash, attribute_range(attr), &[]);
        }
        self.feed(&mut hash, range, holes);
        hash.0
    }

    /// Writes the [`Self::tokens`] of `range` outside `holes` into `hash`.
    fn feed(&self, hash: &mut Fnv, range: Range, holes: &[Range]) {
        self.tokens(range, holes, |token| {
            hash.write(token.as_bytes());
            hash.write(&[0xff]);
        });
    }

    /// The [`Self::tokens`] of `range` joined by single spaces.
    pub(crate) fn spelled(&self, range: Range) -> String {
        let mut out = String::new();
        self.tokens(range, &[], |token| {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(token);
        });
        out
    }

    /// Hands `each` every token of `range` that starts outside `holes`, comments, whitespace
    /// and a comma before a closing delimiter left out, and each path of `named` as the path
    /// of the item it names.
    fn tokens(&self, (start, stop): Range, holes: &[Range], mut each: impl FnMut(&str)) {
        use ra_ap_rustc_lexer::TokenKind;

        let Some(text) = self.source.get(start..stop) else {
            return;
        };
        let mut holes = holes.to_vec();
        holes.sort_unstable();
        let mut hole = 0;
        let mut at = start;
        let mut comma = false;
        let first = self.named.partition_point(|named| named.start < start);
        let mut named = self.named[first..].iter().peekable();
        let mut renamed_until = start;
        for token in ra_ap_rustc_lexer::tokenize(text, ra_ap_rustc_lexer::FrontmatterAllowed::No) {
            let len = usize::try_from(token.len).expect("token lengths fit in usize");
            while named.next_if(|named| named.start < at).is_some() {}
            if at < renamed_until {
                at += len;
                continue;
            }
            while holes.get(hole).is_some_and(|&(_, end)| end <= at) {
                hole += 1;
            }
            let skipped = holes[hole..]
                .iter()
                .take_while(|&&(from, _)| from <= at)
                .any(|&(_, end)| at < end);
            let trivia = matches!(
                token.kind,
                TokenKind::Whitespace
                    | TokenKind::LineComment { .. }
                    | TokenKind::BlockComment { .. }
            );
            if !skipped && !trivia {
                let closing = matches!(
                    token.kind,
                    TokenKind::CloseBrace
                        | TokenKind::CloseParen
                        | TokenKind::CloseBracket
                        | TokenKind::Gt
                );
                if comma && !closing {
                    each(",");
                }
                comma = token.kind == TokenKind::Comma;
                if let Some(path) = named.next_if(|named| named.start == at) {
                    for (index, segment) in path.item.split("::").enumerate() {
                        if index > 0 {
                            each(":");
                            each(":");
                        }
                        each(segment);
                    }
                    renamed_until = path.end;
                } else if !comma {
                    each(&self.source[at..at + len]);
                }
            }
            at += len;
        }
    }
}

/// Whether `attr` changes how its item is represented, which a definition counts.
fn counted(attr: &Attribute) -> bool {
    attr.path().is_ident("serde") || attr.path().is_ident("repr")
}

/// Whether `attrs` hold a `repr` attribute.
fn has_repr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("repr"))
}

/// The source range of `attr`, from `#` to its closing bracket.
fn attribute_range(attr: &Attribute) -> Range {
    (
        begin(attr.pound_token.spans[0]),
        attr.bracket_token.span.close().byte_range().end,
    )
}

/// The source range of a member from its first attribute, or from `keyword` without one, to
/// `stop`.
fn member_range(attrs: &[Attribute], keyword: usize, stop: usize) -> Range {
    let start = attrs
        .first()
        .map_or(keyword, |attr| attribute_range(attr).0);
    (start, stop)
}

/// Adds to `holes` the uncounted `attrs` of a member and its visibility.
fn member_holes(attrs: &[Attribute], vis: Option<&Visibility>, holes: &mut Vec<Range>) {
    holes.extend(attrs.iter().filter(|a| !counted(a)).map(attribute_range));
    match vis {
        Some(Visibility::Public(token)) => holes.push((begin(token.span), finish(token.span))),
        Some(Visibility::Restricted(restricted)) => holes.push((
            begin(restricted.pub_token.span),
            restricted.paren_token.span.close().byte_range().end,
        )),
        _ => {}
    }
}

/// Adds to `holes` the uncounted attributes and the visibility of every field of `fields`.
fn field_holes(fields: &Fields, holes: &mut Vec<Range>) {
    let fields = match fields {
        Fields::Named(fields) => &fields.named,
        Fields::Unnamed(fields) => &fields.unnamed,
        Fields::Unit => return,
    };
    for field in fields {
        member_holes(&field.attrs, Some(&field.vis), holes);
    }
}

/// Where a function's signature starts, at its first qualifier.
pub(crate) fn signature_start(
    defaultness: Option<&Token![default]>,
    signature: &syn::Signature,
) -> usize {
    let safety = match &signature.safety {
        syn::Safety::Safe(t) => Some(t.span),
        syn::Safety::Unsafe(t) => Some(t.span),
        syn::Safety::Default => None,
    };
    first(&[
        defaultness.map(|t| t.span),
        signature.constness.as_ref().map(|t| t.span),
        signature.asyncness.as_ref().map(|t| t.span),
        safety,
        signature.abi.as_ref().map(|abi| abi.extern_token.span),
        Some(signature.fn_token.span),
    ])
}

/// The earliest start among `spans`.
fn first(spans: &[Option<Span>]) -> usize {
    spans
        .iter()
        .flatten()
        .map(|&span| begin(span))
        .min()
        .expect("a declaration has its keyword")
}

fn begin(span: Span) -> usize {
    span.byte_range().start
}

fn finish(span: Span) -> usize {
    span.byte_range().end
}

/// 64-bit FNV-1a, which stays the same across builds as cached digests must.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::parse::parse;

    use super::{Definition, Reach};

    /// The definition the parser records for the declaration at `path` in `source`.
    fn definition(source: &str, path: &[&str]) -> Definition {
        parse(source)
            .expect("the source parses")
            .items
            .iter()
            .find(|decl| decl.path == path)
            .and_then(|decl| decl.definition)
            .expect("the declaration has a definition")
    }

    #[test]
    fn reformatting_and_comments_leave_a_struct_alone() {
        let before = definition("pub struct S { pub a: u32, b: Vec<u8> }", &["S"]);
        let after = definition(
            "/// Docs.\npub struct S {\n    // why\n    pub a: u32,\n    b: Vec< u8 >,\n}\n",
            &["S"],
        );
        assert_eq!(before, after);
    }

    #[test]
    fn a_renamed_or_retyped_field_changes_the_struct_shape() {
        let before = definition("pub struct S { a: u32 }", &["S"]);
        assert_ne!(
            before.shape,
            definition("pub struct S { b: u32 }", &["S"]).shape
        );
        assert_ne!(
            before.shape,
            definition("pub struct S { a: u64 }", &["S"]).shape
        );
    }

    #[test]
    fn visibility_and_uncounted_attributes_leave_the_shape_alone() {
        let before = definition("pub struct S { pub a: u32 }", &["S"]);
        let after = definition(
            "#[derive(Clone)]\npub(crate) struct S {\n    #[doc(hidden)] pub(crate) a: u32,\n}\n",
            &["S"],
        );
        assert_eq!(before, after);
    }

    #[test]
    fn a_field_reaches_the_modules_its_visibility_names() {
        let reach = |source: &str, path: &[&str]| definition(source, path).member.unwrap().reach;
        for (vis, expected) in [
            ("pub", Reach::Owner),
            ("", Reach::Up(0)),
            ("pub(self)", Reach::Up(0)),
            ("pub(super)", Reach::Up(1)),
            ("pub(in super::super)", Reach::Up(2)),
            ("pub(crate)", Reach::Down(0)),
            ("pub(in crate::a::b)", Reach::Down(2)),
            ("pub(in a)", Reach::Down(1)),
        ] {
            let source = format!("pub struct S {{ {vis} a: u32 }}");
            assert_eq!(reach(&source, &["S", "a"]), expected, "{vis:?}");
        }
        assert_eq!(
            reach("pub enum E { V { a: u32 } }", &["E", "V", "a"]),
            Reach::Owner
        );
    }

    #[test]
    fn serde_and_repr_attributes_change_the_shape() {
        let plain = definition("pub struct S { a: u32 }", &["S"]);
        let renamed = definition("pub struct S { #[serde(rename = \"b\")] a: u32 }", &["S"]);
        let packed = definition("#[repr(C)]\npub struct S { a: u32 }", &["S"]);
        assert_ne!(plain.shape, renamed.shape);
        assert_ne!(plain.shape, packed.shape);
        assert_ne!(
            definition("pub struct S { a: u32 }", &["S", "a"]).shape,
            definition("pub struct S { #[serde(default)] a: u32 }", &["S", "a"]).shape,
        );
    }

    #[test]
    fn a_const_value_is_apart_from_its_shape() {
        let one = definition("pub const V: u32 = 1;", &["V"]);
        let two = definition("pub const V: u32 = 2;", &["V"]);
        let wide = definition("pub const V: u64 = 1;", &["V"]);
        assert_eq!(one.shape, two.shape);
        assert_ne!(one.value, two.value);
        assert_ne!(one.shape, wide.shape);
        assert_eq!(one.value, wide.value);
    }

    #[test]
    fn a_function_body_is_apart_from_its_signature() {
        let one = definition("pub fn f(a: u32) -> u32 { a }", &["f"]);
        let two = definition("pub fn f(a: u32) -> u32 { a + 1 }", &["f"]);
        let generic = definition("pub fn f<T>(a: u32) -> u32 { a }", &["f"]);
        assert_eq!(one.shape, two.shape);
        assert_ne!(one.body, two.body);
        assert_ne!(one.shape, generic.shape);
        assert_ne!(
            one.shape,
            definition("pub async fn f(a: u32) -> u32 { a }", &["f"]).shape
        );
    }

    #[test]
    fn a_variant_payload_changes_the_variant_and_the_enum() {
        let before = "pub enum E { A(u32), B }";
        let after = "pub enum E { A(u64), B }";
        assert_ne!(
            definition(before, &["E"]).shape,
            definition(after, &["E"]).shape
        );
        assert_ne!(
            definition(before, &["E", "A"]).shape,
            definition(after, &["E", "A"]).shape
        );
        assert_eq!(
            definition(before, &["E", "B"]),
            definition(after, &["E", "B"])
        );
    }

    #[test]
    fn a_trailing_comma_in_generics_is_formatting() {
        assert_eq!(
            definition("pub struct S { a: HashMap<u8, u8> }", &["S"]),
            definition("pub struct S { a: HashMap<u8, u8,> }", &["S"]),
        );
    }

    #[test]
    fn an_alias_target_is_its_shape() {
        let before = definition("pub type A = B;", &["A"]);
        assert_eq!(before, definition("pub type A =\n    B;", &["A"]));
        assert_ne!(before.shape, definition("pub type A = C;", &["A"]).shape);
    }

    #[test]
    fn a_trait_default_body_is_no_part_of_the_trait_shape() {
        let before = definition("pub trait T { fn f(&self) -> u32 { 1 } }", &["T"]);
        let after = definition("pub trait T { fn f(&self) -> u32 { 2 } }", &["T"]);
        let resigned = definition("pub trait T { fn f(&self) -> u64 { 1 } }", &["T"]);
        assert_eq!(before, after);
        assert_ne!(before.shape, resigned.shape);
        assert_ne!(
            definition("pub trait T { fn f(&self) -> u32 { 1 } }", &["T", "f"]).body,
            definition("pub trait T { fn f(&self) -> u32 { 2 } }", &["T", "f"]).body,
        );
    }

    #[test]
    fn a_trait_const_default_is_its_value_and_no_part_of_the_trait_shape() {
        let one = "pub trait T { const N: u32 = 1; const M: u32; }";
        let two = "pub trait T { const N: u32 = 2; const M: u32; }";
        assert_eq!(definition(one, &["T"]), definition(two, &["T"]));
        assert_ne!(
            definition(one, &["T", "N"]).value,
            definition(two, &["T", "N"]).value
        );
        assert_ne!(
            definition(one, &["T", "M"]).shape,
            definition(
                "pub trait T { const N: u32 = 1; const M: u64; }",
                &["T", "M"]
            )
            .shape,
        );
    }

    #[test]
    fn a_trait_frame_holds_its_bounds_and_macros_without_its_items() {
        let frame = |source: &str| definition(source, &["T"]).frame;
        let bare = frame("pub trait T: Send { m!(); }");
        assert_ne!(bare, 0);
        assert_eq!(
            bare,
            frame(
                "pub trait T: Send {\n    #[serde(skip)]\n    /// Docs.\n    type A: Clone;\n    m!();\n    const N: u32 = 1;\n    unsafe fn f(&self) -> u32 { 1 }\n    fn g();\n}\n"
            )
        );
        assert_ne!(bare, frame("pub trait T: Sync { m!(); }"));
        assert_ne!(bare, frame("pub trait T: Send { n!(); }"));
    }

    #[test]
    fn a_tuple_struct_shape_holds_its_field_types() {
        let before = definition("pub struct S(pub u8, u16);", &["S"]);
        assert_eq!(
            before,
            definition("pub struct S(u8, pub(crate) u16,);", &["S"])
        );
        assert_ne!(
            before.shape,
            definition("pub struct S(u8, u32);", &["S"]).shape
        );
    }

    #[test]
    fn spellings_of_one_standard_library_item_leave_the_definition_alone() {
        let frame = |source: &str| definition(source, &["frame"]);
        let alloc = frame(
            "extern crate alloc;\npub fn frame() -> alloc::vec::Vec<u8> { alloc::vec::Vec::new() }",
        );
        for respelled in [
            "pub fn frame() -> Vec<u8> { Vec::new() }",
            "pub fn frame() -> std::vec::Vec<u8> { ::std::vec::Vec::new() }",
            "use std::vec::Vec;\npub fn frame() -> Vec<u8> { Vec::new() }",
            "use std::vec;\npub fn frame() -> vec::Vec<u8> { vec::Vec::new() }",
            "use ::std::vec::Vec;\npub fn frame() -> Vec<u8> { Vec::new() }",
            "use std::vec::{self};\npub fn frame() -> vec::Vec<u8> { vec::Vec::new() }",
            "use std::vec::{self as list};\npub fn frame() -> list::Vec<u8> { list::Vec::new() }",
            "#[cfg(feature = \"std\")]\nuse std::vec::Vec;\n#[cfg(not(feature = \"std\"))]\nuse alloc::vec::Vec;\npub fn frame() -> Vec<u8> { Vec::new() }",
        ] {
            assert_eq!(frame(respelled), alloc, "{respelled}");
        }
        assert_eq!(
            frame("pub fn frame() -> Option<std::collections::HashMap<u8, u8>> { None }"),
            frame(
                "use std::collections::HashMap;\npub fn frame() -> core::option::Option<HashMap<u8, u8>> { core::option::Option::None }"
            ),
        );
    }

    #[test]
    fn spellings_of_one_item_of_the_file_leave_the_definition_alone() {
        let frame = |source: &str| definition(source, &["inner", "frame"]);
        assert_eq!(
            frame(
                "pub struct F;\npub mod inner {\n    pub fn frame() -> super::F { super::F }\n}\n"
            ),
            frame(
                "pub struct F;\npub mod inner {\n    use super::F as G;\n    use self::super::F;\n    pub fn frame() -> F { G }\n}\n"
            ),
        );
    }

    #[test]
    fn a_name_standing_for_another_item_changes_the_definition() {
        for (alloc, other) in [
            (
                "use smallvec::SmallVec as Vec;\npub fn frame() -> alloc::vec::Vec<u8> {}",
                "use smallvec::SmallVec as Vec;\npub fn frame() -> Vec<u8> {}",
            ),
            (
                "pub struct Vec<T>(T);\npub fn frame() -> alloc::vec::Vec<u8> {}",
                "pub struct Vec<T>(T);\npub fn frame() -> Vec<u8> {}",
            ),
            (
                "use bytes::*;\npub fn frame() -> alloc::vec::Vec<u8> {}",
                "use bytes::*;\npub fn frame() -> Vec<u8> {}",
            ),
            (
                "pub fn frame<Vec>() -> alloc::vec::Vec<u8> {}",
                "pub fn frame<Vec>() -> Vec<u8> {}",
            ),
            (
                "#[cfg(unix)]\nuse std::vec::Vec;\n#[cfg(windows)]\nuse smallvec::SmallVec as Vec;\npub fn frame() -> alloc::vec::Vec<u8> {}",
                "#[cfg(unix)]\nuse std::vec::Vec;\n#[cfg(windows)]\nuse smallvec::SmallVec as Vec;\npub fn frame() -> Vec<u8> {}",
            ),
        ] {
            assert_ne!(
                definition(alloc, &["frame"]).shape,
                definition(other, &["frame"]).shape,
                "{other}"
            );
        }
        assert_ne!(
            definition("pub fn frame() -> Vec<u8> {}", &["frame"]).shape,
            definition(
                "use smallvec::SmallVec as Vec;\npub fn frame() -> Vec<u8> {}",
                &["frame"]
            )
            .shape,
        );
    }

    #[test]
    fn a_foreign_item_safety_qualifier_is_its_shape() {
        let block = |items: &str| format!("unsafe extern \"C\" {{ {items} }}");
        assert_ne!(
            definition(&block("pub fn f();"), &["f"]).shape,
            definition(&block("pub safe fn f();"), &["f"]).shape,
        );
        assert_ne!(
            definition(&block("pub static X: u8;"), &["X"]).shape,
            definition(&block("pub safe static X: u8;"), &["X"]).shape,
        );
    }
}
