//! Whether HTML is small enough to work with. The parser takes time that
//! grows with the square of the nesting, and repeats open formatting elements
//! in every paragraph, so a short mail could keep it busy for minutes.

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, ExpandedName, ParseOpts, QualName, local_name, ns, parse_fragment};
use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

/// Elements open at once. Real mail stays far below, also a long thread.
const MAX_OPEN: usize = 1_000;
const MAX_ELEMENTS: usize = 200_000;
/// Bytes parsed between two looks at the counts.
const STEP: usize = 4_096;

/// Parses `html` as `ammonia` does, but keeps nothing, and stops at a limit.
pub(super) fn is_workable(html: &str) -> bool {
    let counts = Rc::new(Counts::default());
    let mut parser = parse_fragment(
        Counter {
            document: Node::new(&counts, html_name("html")),
            counts: counts.clone(),
        },
        ParseOpts::default(),
        html_name("div"),
        Vec::new(),
        false,
    );
    let mut rest = html;
    while !rest.is_empty() {
        let mut end = STEP.min(rest.len());
        while !rest.is_char_boundary(end) {
            end += 1;
        }
        parser.process(StrTendril::from_slice(&rest[..end]));
        if counts.open.get() > MAX_OPEN || counts.made.get() > MAX_ELEMENTS {
            return false;
        }
        rest = &rest[end..];
    }
    true
}

fn html_name(name: &str) -> QualName {
    QualName::new(None, ns!(html), name.into())
}

#[derive(Default)]
struct Counts {
    /// Nodes the parser holds: with no tree, those are the open elements.
    open: Cell<usize>,
    made: Cell<usize>,
}

struct Node {
    name: QualName,
    counts: Rc<Counts>,
}

impl Node {
    fn new(counts: &Rc<Counts>, name: QualName) -> Rc<Node> {
        counts.open.set(counts.open.get() + 1);
        counts.made.set(counts.made.get() + 1);
        Rc::new(Node {
            name,
            counts: counts.clone(),
        })
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.counts.open.set(self.counts.open.get() - 1);
    }
}

struct Counter {
    document: Rc<Node>,
    counts: Rc<Counts>,
}

impl TreeSink for Counter {
    type Handle = Rc<Node>;
    type Output = ();
    type ElemName<'a> = ExpandedName<'a>;

    fn finish(self) {}
    fn parse_error(&self, _: Cow<'static, str>) {}
    fn get_document(&self) -> Rc<Node> {
        self.document.clone()
    }
    fn elem_name<'a>(&'a self, target: &'a Rc<Node>) -> ExpandedName<'a> {
        target.name.expanded()
    }
    fn create_element(&self, name: QualName, _: Vec<Attribute>, _: ElementFlags) -> Rc<Node> {
        Node::new(&self.counts, name)
    }
    fn create_comment(&self, _: StrTendril) -> Rc<Node> {
        Node::new(&self.counts, QualName::new(None, ns!(), local_name!("")))
    }
    fn create_pi(&self, _: StrTendril, _: StrTendril) -> Rc<Node> {
        self.create_comment(StrTendril::new())
    }
    fn append(&self, _: &Rc<Node>, _: NodeOrText<Rc<Node>>) {}
    fn append_based_on_parent_node(&self, _: &Rc<Node>, _: &Rc<Node>, _: NodeOrText<Rc<Node>>) {}
    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}
    fn get_template_contents(&self, target: &Rc<Node>) -> Rc<Node> {
        target.clone()
    }
    fn same_node(&self, x: &Rc<Node>, y: &Rc<Node>) -> bool {
        Rc::ptr_eq(x, y)
    }
    fn set_quirks_mode(&self, _: QuirksMode) {}
    fn append_before_sibling(&self, _: &Rc<Node>, _: NodeOrText<Rc<Node>>) {}
    fn add_attrs_if_missing(&self, _: &Rc<Node>, _: Vec<Attribute>) {}
    fn remove_from_parent(&self, _: &Rc<Node>) {}
    fn reparent_children(&self, _: &Rc<Node>, _: &Rc<Node>) {}
}
