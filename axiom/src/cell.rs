//! Cells (`GHCJS.HPlay.Cell`): boxes of the page that a program can read and write at any time, besides being widgets.
//!
//! A cell is the widget (`mk`) that draws a text box with a known identifier, and two functions that read and write its content in
//! the page (`get`, `set`). Cells were made for spreadsheets: the formulas (`scell`, `calc`, `gcell`) run in the server and
//! need `Cloud` in the browser, which is not ported; here are the boxes.

use crate::perch::elem_by_id;
use crate::view::*;
use std::sync::Arc;
use transient_core::*;

/// A box of the page with an identifier (`Cell`)
pub struct Cell<A> {
    mk: Arc<dyn Fn(Option<A>) -> Widget<A> + Send + Sync>,
    id: String,
}

impl<A> Clone for Cell<A> {
    fn clone(&self) -> Self {
        Cell { mk: self.mk.clone(), id: self.id.clone() }
    }
}

impl<A: Param> Cell<A> {
    /// The widget that draws the box, with an initial value if the page has none (`mk`)
    pub fn mk(&self, initial: Option<A>) -> Widget<A> {
        (self.mk)(initial)
    }

    /// Writes the value in the box of the page (`.=`)
    pub fn set(&self, x: A) {
        if let Some(e) = elem_by_id(&self.id) {
            set_prop(&e, "value", &x.to_string());
        }
    }

    /// Reads the box of the page: nothing if it is not there or it does not read as an `A` (`getter`)
    pub fn get(&self) -> Option<A> {
        get_prop(&elem_by_id(&self.id)?, "value").parse().ok()
    }

    /// An attribute for the box (`!`)
    pub fn attr(self, name: &str, value: &str) -> Cell<A> {
        let (mk, name, value) = (self.mk, name.to_string(), value.to_string());
        Cell { mk: Arc::new(move |initial| mk(initial).attr(&name, &value)), id: self.id }
    }
}

/// A box with this identifier (`boxCell`)
pub fn box_cell<A: Param>(id: &str) -> Cell<A> {
    let name = id.to_string();
    Cell { mk: Arc::new(move |initial| get_param(Some(&name), "text", initial)), id: id.to_string() }
}

/// A box with a new identifier (`bcell`)
pub fn bcell<A: Param>() -> Trans<Cell<A>> {
    new_elem_id().map(|id| box_cell(&id))
}

/// The content of the box, as a computation (`get`)
pub fn get_cell<A: Param>(cell: &Cell<A>) -> Trans<A> {
    let cell = cell.clone();
    Trans::new(move |_| cell.get())
}
