//! Perch (`Internal/Perch.hs`): builders of DOM that compose. A `Perch` is given the element where it builds and gives the element
//! that it made (a tag), or the one it was given (a sequence, `+`): `div(p("a") + p("b"))` is a `div` with two paragraphs.
//!
//! The builder keeps only data that can be shared between threads (names, text, other builders). The elements of the page are the
//! argument of `build`: they are found by their `id` when they are needed later, as the original does.

use std::fmt::Display;
use std::ops::Add;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, Node};

/// What happens in an event of the page: its name and the data that the handler reads
#[derive(Clone, Debug, PartialEq)]
pub struct EventData {
    pub name: String,
    pub data: EvData,
}

/// The data of an event (`EvData`)
#[derive(Clone, Debug, PartialEq)]
pub enum EvData {
    NoData,
    Click { button: i32, at: (i32, i32) },
    Mouse((i32, i32)),
    Key(i32),
}

/// A builder of DOM
#[derive(Clone)]
pub struct Perch(Arc<dyn Fn(&Node) -> Node + Send + Sync>);

pub fn document() -> Document {
    web_sys::window().expect("window").document().expect("document")
}

impl Perch {
    pub fn new(build: impl Fn(&Node) -> Node + Send + Sync + 'static) -> Perch {
        Perch(Arc::new(build))
    }

    /// Builds in `parent`
    pub fn build(&self, parent: &Node) -> Node {
        (self.0)(parent)
    }

    /// Builds nothing and gives the element that it is given (`mempty`, `this`)
    pub fn empty() -> Perch {
        Perch::new(|parent| parent.clone())
    }

    /// A new element `tag` appended to the parent (`nelem`)
    pub fn element(tag: &str) -> Perch {
        let tag = tag.to_string();
        Perch::new(move |parent| {
            let e = document().create_element(&tag).expect("create element");
            parent.append_child(&e).expect("append");
            e.into()
        })
    }

    /// Builds `self` and, inside the element that it made, `child` (`child`): it gives the element of `self`
    pub fn child(self, child: impl ToElem) -> Perch {
        let child = child.to_elem();
        Perch::new(move |parent| {
            let me = self.build(parent);
            child.build(&me);
            me
        })
    }

    /// An attribute of the element that it makes (`!`)
    pub fn attr(self, name: &str, value: &str) -> Perch {
        let (name, value) = (name.to_string(), value.to_string());
        Perch::new(move |parent| {
            let me = self.build(parent);
            element_of(&me).set_attribute(&name, &value).expect("attribute");
            me
        })
    }

    /// The handler of an event of the element that it makes (`addEvent`): the element is wrapped in an `<event>` of its own, so
    /// that the events of different widgets do not mix
    pub fn on(self, event: &str, handler: Arc<dyn Fn(web_sys::Event) + Send + Sync>) -> Perch {
        let event = event.to_string();
        Perch::new(move |parent| {
            let wrapper = Perch::element("event").child(self.clone()).build(parent);
            let h = handler.clone();
            let closure = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |e| h(e));
            wrapper.add_event_listener_with_callback(&event, closure.as_ref().unchecked_ref()).expect("listener");
            // the page keeps the handler for as long as the element lives
            closure.forget();
            parent.clone()
        })
    }
}

/// The element of a node (the `Elem` of the original is always an element or a text)
pub fn element_of(node: &Node) -> Element {
    node.clone().dyn_into::<Element>().expect("an element")
}

impl Add for Perch {
    type Output = Perch;
    /// Builds one and then the other in the same parent; it gives the parent (`<>`)
    fn add(self, other: Perch) -> Perch {
        Perch::new(move |parent| {
            self.build(parent);
            other.build(parent);
            parent.clone()
        })
    }
}

/// What can be put inside an element (`ToElem`): a text, a number, another builder
pub trait ToElem {
    fn to_elem(self) -> Perch;
}

impl ToElem for Perch {
    fn to_elem(self) -> Perch {
        self
    }
}

impl<T: Display> ToElem for T {
    fn to_elem(self) -> Perch {
        let text = self.to_string();
        Perch::new(move |parent| {
            let t = document().create_text_node(&text);
            parent.append_child(&t).expect("append");
            t.into()
        })
    }
}

macro_rules! tags {
    ($($name:ident $tag:literal),* $(,)?) => {$(
        #[doc = concat!("`<", $tag, ">` with `content` inside")]
        pub fn $name(content: impl ToElem) -> Perch {
            Perch::element($tag).child(content)
        }
    )*};
}

tags! {
    a "a", b "b", blockquote "blockquote", button "button", code "code", div "div", em "em", form "form", h1 "h1", h2 "h2", h3 "h3",
    h4 "h4", i "i", label "label", legend "legend", li "li", ol "ol", option "option", p "p", pre "pre", section "section",
    select "select", small "small", span "span", strong "strong", table "table", tbody "tbody", td "td", textarea "textarea",
    th "th", thead "thead", tr "tr", ul "ul",
}

macro_rules! void_tags {
    ($($name:ident $tag:literal),* $(,)?) => {$(
        #[doc = concat!("`<", $tag, ">`")]
        pub fn $name() -> Perch {
            Perch::element($tag)
        }
    )*};
}

void_tags! { br "br", hr "hr", img "img", input "input" }

/// Builds nothing (`noHtml`)
pub fn no_html() -> Perch {
    Perch::empty()
}

/// Erases the children of the element it is given (`clear`)
pub fn clear() -> Perch {
    Perch::new(|parent| {
        clear_children(parent);
        parent.clone()
    })
}

pub fn clear_children(node: &Node) {
    while let Some(c) = node.first_child() {
        node.remove_child(&c).expect("remove");
    }
}

/// Removes the element it is given and gives its parent (`delete`)
pub fn delete() -> Perch {
    Perch::new(|node| {
        let parent = node.parent_node().expect("parent");
        parent.remove_child(node).expect("remove");
        parent
    })
}

/// The element with this `id`, if it is in the page
pub fn elem_by_id(id: &str) -> Option<Element> {
    document().get_element_by_id(id)
}

/// Builds `perch` inside the element with this `id` (`forElemId`)
pub fn with_elem_id(id: &str, perch: &Perch) {
    let e = elem_by_id(id).unwrap_or_else(|| panic!("withElem: {id} not found"));
    perch.build(&e);
}

/// Removes the siblings that follow `node`
pub fn delete_siblings(node: &Node) {
    while let Some(next) = node.next_sibling() {
        node.parent_node().expect("parent").remove_child(&next).expect("remove");
    }
}
