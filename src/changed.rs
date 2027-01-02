//! Items a range changed without removing them, and the spellings that name exactly one of them.

use std::rc::Rc;

use crate::definition::{Definition, Member, Reach};
use crate::index::Index;
use crate::intern::{Interner, PathId, Sym};
use crate::signature::{self, Resigned, Signature};
use crate::{ChangedPart, HashMap, HashSet, ItemKind};

/// What the range's starting revision declares.
#[derive(Default)]
pub(crate) struct Start {
    pub(crate) definitions: HashMap<PathId, Definition>,
    pub(crate) signatures: HashMap<PathId, Rc<Signature>>,
    pub(crate) values: HashMap<PathId, Rc<str>>,
}

/// An item head declares, told apart from the one sharing its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Item {
    pub(crate) path: PathId,
    /// Whether it is the field of a path that a method or associated constant shares.
    pub(crate) field: bool,
}

/// A path head declares both a field and a method or associated constant at.
struct Shared {
    /// The kind of the item beside the field.
    kind: ItemKind,
    /// Whether the range changed the field.
    field_changed: bool,
}

/// The items head declares differently from the range's starting revision.
#[derive(Default)]
pub(crate) struct Changed {
    /// What changed in each changed item, a path a field shares standing for the other item, as
    /// rustdoc resolves it.
    parts: HashMap<PathId, ChangedPart>,
    /// The shared paths at which the range changed an item.
    shared: HashMap<PathId, Shared>,
    /// The changed enums, structs and traits whose shape the range changed only in their
    /// members, which text sees as far as it sees the members.
    framed: HashMap<PathId, Framed>,
    /// The functions and methods of which the range changed the signature alone, or also the
    /// body where bodies are not compared.
    resigned: HashMap<PathId, Resigned>,
    /// The `const`s and `static`s of which the range changed the value alone, each with the
    /// words of its value at the start that text stating that value spells.
    revalued: HashMap<PathId, HashSet<String>>,
    /// The changed item each path suffix of two or more segments names, `None` when the
    /// suffix also ends a path standing for another item.
    by_suffix: HashMap<Box<[Sym]>, Option<PathId>>,
    /// The items carrying the last segment of a changed item's path.
    by_name: HashMap<Sym, Vec<Carrier>>,
}

/// An item carrying a name.
struct Carrier {
    item: PathId,
    /// Whether some path standing for it is reachable from outside its crate.
    public: bool,
    /// The crate declaring it.
    krate: Sym,
}

/// A changed enum, struct or trait whose shape without its members the range left alone.
struct Framed {
    /// The module declaring it, whose descendants a member's [`Reach`] counts from.
    declaring: Box<[Sym]>,
    /// Whether it is a trait, whose items have no order code observes and are reported where
    /// text names them when the range changes them.
    is_trait: bool,
    /// Whether a member added before an existing one moves it for code to observe, as
    /// [`Definition::fixed_order`] says.
    fixed: bool,
    /// Its members at either end of the range, those declared at its start first by place.
    members: Vec<Slot>,
}

/// A member of a [`Framed`] item as the range's start and head declare it, `None` where one
/// lacks it.
struct Slot {
    name: Sym,
    then: Option<Member>,
    now: Option<Member>,
}

/// What text in a module sees of a changed item's change.
pub(crate) enum Seen<'c> {
    /// Nothing, as every member the range added, changed, moved or removed is out of reach,
    /// or is a trait item the range changed, which text sees only where it names that item.
    Nothing,
    /// A change text describes only beside the names of members it reaches at either end of
    /// the range, those [`Members`] yields. Members added beside the ones it reaches make one,
    /// and so does a change to members no `pub` reaches for text outside every module.
    Beside(Members<'c>),
    /// A changed signature, which text describes only as a call with arguments or beside the
    /// words that changed.
    Resigned(&'c Resigned),
    /// A changed value, which text describes only beside one of these words of the value it
    /// had.
    Revalued(&'c HashSet<String>),
    /// A change to the item it reaches.
    Changed,
}

/// The names of the members of a [`Framed`] item at either end of the range that a module
/// reaches.
pub(crate) struct Members<'c> {
    framed: &'c Framed,
    slots: std::slice::Iter<'c, Slot>,
    module: Option<&'c [Sym]>,
    /// Whether text describes the change only beside two of them, as added members leave
    /// true any text describing one member the item already had.
    listed: bool,
}

impl Members<'_> {
    /// Whether text describes the change, `named` telling which of them the text names.
    pub(crate) fn named_by(mut self, named: impl Fn(Sym) -> bool) -> bool {
        let Some(first) = self.find(|&member| named(member)) else {
            return false;
        };
        !self.listed || self.any(|member| member != first && named(member))
    }
}

impl Iterator for Members<'_> {
    type Item = Sym;

    fn next(&mut self) -> Option<Sym> {
        let (framed, module) = (self.framed, self.module);
        self.slots
            .find(|slot| framed.reaches(slot, module))
            .map(|slot| slot.name)
    }
}

impl Framed {
    /// Whether text in `module` reaches `slot` at either end of the range, every member
    /// counting for text outside every module.
    fn reaches(&self, slot: &Slot, module: Option<&[Sym]>) -> bool {
        let Some(module) = module else {
            return true;
        };
        [slot.then, slot.now].into_iter().flatten().any(|member| {
            member
                .reach
                .scope(self.declaring.len())
                .is_none_or(|shared| module.starts_with(&self.declaring[..shared]))
        })
    }
}

impl Slot {
    /// Whether no `pub` reaches it at either end of the range.
    fn is_hidden(&self) -> bool {
        [self.then, self.now]
            .into_iter()
            .flatten()
            .all(|member| member.reach != Reach::Owner)
    }
}

impl Changed {
    /// The items whose definition in `head` differs from `start` in a part up to `compare`,
    /// told apart from the items of `head` and of the `dependencies` sharing a name.
    pub(crate) fn new(
        interner: &Interner,
        head: &Index,
        dependencies: &HashSet<PathId>,
        start: &Start,
        compare: ChangedPart,
    ) -> Self {
        let mut parts: HashMap<PathId, ChangedPart> = HashMap::new();
        let mut shared: HashMap<PathId, Shared> = HashMap::new();
        for (&id, &after) in &head.definitions {
            let Some(&before) = start.definitions.get(&id) else {
                continue;
            };
            if before == after {
                continue;
            }
            let now = named(interner, id, after);
            let part = changed(named(interner, id, before), now, compare);
            if let Some(part) = part {
                parts.insert(id, part);
            }
            if now.member == after.member {
                continue;
            }
            let field_changed = before
                .member
                .zip(after.member)
                .is_some_and(|(then, now)| then.shape != now.shape);
            if part.is_some() || field_changed {
                let kind = if head.signatures.contains_key(&id) {
                    ItemKind::Method
                } else {
                    ItemKind::AssociatedConst
                };
                shared.insert(
                    id,
                    Shared {
                        kind,
                        field_changed,
                    },
                );
            }
        }
        let mut by_suffix: HashMap<Box<[Sym]>, Option<PathId>> = HashMap::new();
        let mut by_name: HashMap<Sym, Vec<Carrier>> = HashMap::new();
        for &id in &head.paths {
            let item = head.origin(id);
            if !parts.contains_key(&item) && !shared.contains_key(&item) {
                continue;
            }
            let segments = interner.segments(id);
            for suffix in suffixes(segments) {
                by_suffix
                    .entry(Box::from(suffix))
                    .and_modify(|named| {
                        if *named != Some(item) {
                            *named = None;
                        }
                    })
                    .or_insert(Some(item));
            }
            if let Some(&name) = segments.last() {
                by_name.entry(name).or_default();
            }
        }
        if !by_name.is_empty() {
            let named = head
                .paths
                .iter()
                .map(|&id| (id, head.origin(id), head.public.contains(&id)));
            let dependencies = dependencies.iter().map(|&id| (id, id, true));
            for (id, item, public) in named.chain(dependencies) {
                let kind = interner.kind(id);
                if kind.is_manifest_entry() || kind == ItemKind::Serialized {
                    continue;
                }
                let segments = interner.segments(id);
                for suffix in suffixes(segments) {
                    if let Some(named) = by_suffix.get_mut(suffix)
                        && *named != Some(item)
                    {
                        *named = None;
                    }
                }
                let Some(carriers) = segments.last().and_then(|name| by_name.get_mut(name)) else {
                    continue;
                };
                match carriers.iter_mut().find(|carrier| carrier.item == item) {
                    Some(carrier) => carrier.public |= public,
                    None => carriers.push(Carrier {
                        item,
                        public,
                        krate: interner.segments(item)[0],
                    }),
                }
            }
        }
        Self {
            framed: framed(interner, &head.definitions, &start.definitions, &parts),
            resigned: resigned(interner, head, start, &parts, compare),
            revalued: revalued(head, start, &parts),
            parts,
            shared,
            by_suffix,
            by_name,
        }
    }

    /// The changed item `suffix` names, when it ends paths standing for that item alone, or for
    /// it and the item sharing its path. Of those two it names the field only when `field`.
    pub(crate) fn named(&self, suffix: &[Sym], field: bool) -> Option<Item> {
        let path = self.by_suffix.get(suffix).copied().flatten()?;
        let item = Item {
            path,
            field: field && self.shared.contains_key(&path),
        };
        self.part(item).map(|_| item)
    }

    /// What changed in `item`, `None` when nothing did.
    pub(crate) fn part(&self, item: Item) -> Option<ChangedPart> {
        if item.field {
            self.shared[&item.path]
                .field_changed
                .then_some(ChangedPart::Shape)
        } else {
            self.parts.get(&item.path).copied()
        }
    }

    /// The kind of `item`.
    pub(crate) fn kind(&self, interner: &Interner, item: Item) -> ItemKind {
        match self.shared.get(&item.path) {
            Some(_) if item.field => ItemKind::Field,
            Some(shared) => shared.kind,
            None => interner.kind(item.path),
        }
    }

    /// The changed item the bare `name` names, read in crate `own` or outside every crate. Text
    /// in a crate reads only items public or of that crate, and text outside every crate reads
    /// the only item carrying the name, else only public ones.
    pub(crate) fn named_bare(&self, name: Sym, own: Option<Sym>) -> Option<Item> {
        let carriers = self.by_name.get(&name)?;
        let item = if let ([only], None) = (carriers.as_slice(), own) {
            only.item
        } else {
            let mut visible = carriers
                .iter()
                .filter(|carrier| carrier.public || Some(carrier.krate) == own);
            let (Some(carrier), None) = (visible.next(), visible.next()) else {
                return None;
            };
            carrier.item
        };
        self.parts.contains_key(&item).then_some(Item {
            path: item,
            field: false,
        })
    }

    /// What text in `module`, `None` outside every module, sees of the change to `item`.
    ///
    /// Added members count only where text names two of its members, and a changed trait item
    /// never counts, being reported where text names it. Text outside every module, such as
    /// Markdown, may describe members no `pub` reaches, so a change to them counts only where
    /// it names one.
    pub(crate) fn seen<'c>(&'c self, item: Item, module: Option<&'c [Sym]>) -> Seen<'c> {
        if item.field {
            return Seen::Changed;
        }
        if let Some(resigned) = self.resigned.get(&item.path) {
            return Seen::Resigned(resigned);
        }
        if let Some(words) = self.revalued.get(&item.path) {
            return Seen::Revalued(words);
        }
        let Some(framed) = self.framed.get(&item.path) else {
            return Seen::Changed;
        };
        let mut beside = false;
        let mut hidden = false;
        let mut last = 0;
        for slot in &framed.members {
            if !framed.reaches(slot, module) {
                continue;
            }
            match (slot.then, slot.now) {
                (None, Some(_)) => beside = true,
                (Some(_), Some(_)) if framed.is_trait => {}
                (Some(then), Some(now))
                    if then.shape == now.shape
                        && then.place != 0
                        && now.place > last
                        && (!framed.fixed || then.place == now.place) =>
                {
                    last = now.place;
                }
                _ if module.is_none() && slot.is_hidden() => {
                    beside = true;
                    hidden = true;
                }
                _ => return Seen::Changed,
            }
        }
        if !beside {
            return Seen::Nothing;
        }
        Seen::Beside(Members {
            framed,
            slots: framed.members.iter(),
            module,
            listed: !hidden,
        })
    }

    /// Whether any spelling names a changed item.
    pub(crate) fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// The part of `definition` belonging to the item the path `id` names. rustdoc resolves a path
/// shared with a field to the method or associated constant, and calls one shared with a variant
/// ambiguous, so the latter keeps both.
fn named(interner: &Interner, id: PathId, definition: Definition) -> Definition {
    let in_enum = interner
        .parent(id)
        .is_some_and(|owner| interner.kind(owner) == ItemKind::Enum);
    if in_enum {
        definition
    } else {
        definition.beside_field().unwrap_or(definition)
    }
}

/// The part of a definition that differs between `before` and `after`, the shape first,
/// looking no further than `compare`.
fn changed(before: Definition, after: Definition, compare: ChangedPart) -> Option<ChangedPart> {
    if before.shape != after.shape {
        Some(ChangedPart::Shape)
    } else if compare >= ChangedPart::Value && before.value != after.value {
        Some(ChangedPart::Value)
    } else if compare >= ChangedPart::Body && before.body != after.body {
        Some(ChangedPart::Body)
    } else {
        None
    }
}

/// The functions and methods of `parts` whose change `compare` looks at is one of signature
/// alone, each with what changed in it. The name of the function and the owner of a method are
/// no part of that, as any text naming the function may spell them.
fn resigned(
    interner: &Interner,
    head: &Index,
    start: &Start,
    parts: &HashMap<PathId, ChangedPart>,
    compare: ChangedPart,
) -> HashMap<PathId, Resigned> {
    parts
        .iter()
        .filter_map(|(&id, &part)| {
            let before = named(interner, id, start.definitions[&id]);
            let after = named(interner, id, head.definitions[&id]);
            // A variant sharing the path of a method may be what changed.
            let shared = before.member.is_some() || after.member.is_some();
            let bodies = compare >= ChangedPart::Body && before.body != after.body;
            if part != ChangedPart::Shape || shared || bodies {
                return None;
            }
            let mut resigned = start
                .signatures
                .get(&id)?
                .changed(head.signatures.get(&id)?)?;
            let segments = interner.segments(id);
            // A path a field shares may carry the field's kind.
            let method = matches!(interner.kind(id), ItemKind::Method | ItemKind::Field);
            let spelled = 1 + usize::from(method);
            for &own in segments.iter().rev().take(spelled) {
                resigned.words.remove(interner.name(own));
            }
            Some((id, resigned))
        })
        .collect()
}

/// The `const`s and `static`s of `parts` of which the range changed the value alone, each with
/// the words of its value at `start` that [`signature::dropped`] keeps.
fn revalued(
    head: &Index,
    start: &Start,
    parts: &HashMap<PathId, ChangedPart>,
) -> HashMap<PathId, HashSet<String>> {
    parts
        .iter()
        .filter(|&(_, &part)| part == ChangedPart::Value)
        .map(|(&id, _)| {
            let then = start.values.get(&id).map_or("", |value| &**value);
            let now = head.values.get(&id).map_or("", |value| &**value);
            (id, signature::dropped(then, now))
        })
        .collect()
}

/// The items of `parts` whose shape `after` differs from `before` only in their members, each
/// with its members at either end.
fn framed(
    interner: &Interner,
    after: &HashMap<PathId, Definition>,
    before: &HashMap<PathId, Definition>,
    parts: &HashMap<PathId, ChangedPart>,
) -> HashMap<PathId, Framed> {
    let mut framed: HashMap<PathId, Framed> = parts
        .iter()
        .filter(|&(id, &part)| {
            let frame = after[id].frame;
            part == ChangedPart::Shape && frame != 0 && frame == before[id].frame
        })
        .map(|(&id, _)| {
            let segments = interner.segments(id);
            let framed = Framed {
                declaring: Box::from(&segments[..segments.len() - 1]),
                is_trait: interner.kind(id) == ItemKind::Trait,
                fixed: before[&id].fixed_order || after[&id].fixed_order,
                members: Vec::new(),
            };
            (id, framed)
        })
        .collect();
    if framed.is_empty() {
        return framed;
    }
    let mut slots: HashMap<PathId, Slot> = HashMap::new();
    for (definitions, at_head) in [(before, false), (after, true)] {
        for (&id, definition) in definitions {
            let Some(owner) = interner
                .parent(id)
                .filter(|owner| framed.contains_key(owner))
            else {
                continue;
            };
            let Some(member) = member(interner.kind(owner), interner.kind(id), definition) else {
                continue;
            };
            let Some(&name) = interner.segments(id).last() else {
                continue;
            };
            let slot = slots.entry(id).or_insert(Slot {
                name,
                then: None,
                now: None,
            });
            if at_head {
                slot.now = Some(member);
            } else {
                slot.then = Some(member);
            }
        }
    }
    for (id, slot) in slots {
        if let Some(owner) = interner.parent(id).and_then(|owner| framed.get_mut(&owner)) {
            owner.members.push(slot);
        }
    }
    for owner in framed.values_mut() {
        owner
            .members
            .sort_unstable_by_key(|slot| slot.then.map_or(u32::MAX, |then| then.place));
    }
    framed
}

/// The item of kind `kind` saying `definition` as a member of an owner of kind `owner`, `None`
/// unless it is one whose addition alone leaves text naming the owner without its members true.
fn member(owner: ItemKind, kind: ItemKind, definition: &Definition) -> Option<Member> {
    match owner {
        ItemKind::Trait => matches!(
            kind,
            ItemKind::Method | ItemKind::AssociatedConst | ItemKind::AssociatedType
        )
        .then_some(Member {
            shape: definition.shape,
            place: 0,
            reach: Reach::Owner,
        }),
        _ => definition.member,
    }
}

/// The suffixes of `segments` with at least two segments, longest first.
fn suffixes(segments: &[Sym]) -> impl Iterator<Item = &[Sym]> {
    std::iter::successors(Some(segments), |rest| rest.get(1..)).take_while(|rest| rest.len() >= 2)
}
