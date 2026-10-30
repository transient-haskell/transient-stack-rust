//! The widgets (`GHCJS.HPlay.View`): computations that draw HTML and read the page, and that compose with the operators of
//! Transient.
//!
//! A `Widget<A>` is a `Trans<A>` that, besides its value, leaves in the state the HTML that it draws (a `Perch`, which the
//! operators `+`/`within`/`append_html` combine). `render` builds that HTML in the page, in the place where the previous `render`
//! left an empty element (`IdLine`), and leaves another one for the next. A widget with an event (`fire`) draws its HTML wrapped in
//! an `<event>` element that has the handler; when the event happens, the same widget runs again (`ExecEvent`) and reads its value
//! from the page, and the computation that follows goes on with it.
//!
//! The identifiers of the elements are a sequence (`gen_new_id`), and the sequence is the same when a widget runs again, so
//! it finds its elements.

use crate::perch::{self, *};
use std::fmt::Display;
use std::ops::BitOr;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use transient_core::*;
use wasm_bindgen::JsCast;
use web_sys::Element;

// ---------------------------------------------------------------------------------------------------------------
// The state of the page

/// Where the next `render` builds: the element `id` (an empty element left by the previous one) and how deep it is
#[derive(Clone, Debug)]
pub struct IdLine {
    pub level: usize,
    pub id: String,
}

/// The widget runs because an event happened: it does not draw, it reads the page
#[derive(Clone, Debug, PartialEq)]
struct ExecEvent;

/// The name of the group of radio buttons that are being defined
#[derive(Clone)]
struct RadioId(String);

/// The identifier that `raise_event` gives to its widget (the select looks for its element with it)
#[derive(Clone)]
struct EventId(String);

/// The path that the links have followed
#[derive(Clone)]
struct Path(Vec<String>);

/// The identifiers that have been given to elements, in the whole page: the sequence of a state never goes below them
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

/// A new identifier for an element: `n0`, `n1`... (`genNewId`)
pub fn gen_new_id() -> Trans<String> {
    tdo! {
        let n = gen_id();
        lift_io(move || {
            NEXT_ID.fetch_max(n + 1, Ordering::SeqCst);
            format!("n{n}")
        })
    }
}

/// The identifiers of the page are not given again (`continueIds`)
fn continue_ids() -> Trans<()> {
    Trans::new(|ctx| raise_id(NEXT_ID.load(Ordering::SeqCst)).run(ctx))
}

/// The HTML that is waiting to be built (`noHtml` if none)
fn html() -> Trans<Perch> {
    Trans::new(|ctx| Some(get_data::<Perch>().run(ctx)?.map_or_else(Perch::empty, |p| (*p).clone())))
}

/// The HTML that is waiting to be built, which is removed from the state
fn take_html() -> Trans<Perch> {
    Trans::new(|ctx| {
        let p = html().run(ctx)?;
        del_data::<Perch>().run(ctx);
        Some(p)
    })
}

/// Adds HTML to the one that is waiting (`addSData`)
fn add_sdata(y: Perch) -> Trans<()> {
    Trans::new(move |ctx| {
        let x = html().run(ctx)?;
        set_data(x + y.clone()).run(ctx)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Widget

/// A computation that draws HTML and reads the page
pub struct Widget<A>(pub(crate) Trans<A>);

impl<A> Clone for Widget<A> {
    fn clone(&self) -> Self {
        Widget(self.0.clone())
    }
}

impl<A: Send + 'static> Widget<A> {
    pub fn new(t: Trans<A>) -> Widget<A> {
        Widget(t)
    }

    /// The computation, without rendering it (`norender`)
    pub fn norender(self) -> Trans<A> {
        self.0
    }

    pub fn map<B: Send + 'static>(self, f: impl Fn(A) -> B + Send + Sync + 'static) -> Widget<B> {
        Widget(self.0.map(f))
    }

    /// `f <<< self`: what the widget draws goes inside what `f` draws (`<<<`)
    pub fn within(self, f: impl Fn(Perch) -> Perch + Send + Sync + 'static) -> Widget<A> {
        let w = self.0;
        Widget(Trans::new(move |ctx| {
            let rest = take_html().run(ctx)?;
            let r = w.run(ctx);
            let drawn = html().run(ctx)?;
            set_data(rest + f(drawn)).run(ctx);
            r
        }))
    }

    /// The widget, and then `v` is drawn after it (`<++`)
    pub fn append_html(self, v: Perch) -> Widget<A> {
        let w = self.0;
        Widget(Trans::new(move |ctx| {
            let r = w.run(ctx);
            add_sdata(v.clone()).run(ctx);
            r
        }))
    }

    /// An attribute for the first element that the widget draws (`!`)
    pub fn attr(self, name: &str, value: &str) -> Widget<A> {
        let (w, name, value) = (self.0, name.to_string(), value.to_string());
        Widget(Trans::new(move |ctx| {
            let rest = take_html().run(ctx)?;
            let r = w.run(ctx);
            let drawn = html().run(ctx)?;
            let (name, value) = (name.clone(), value.clone());
            set_data(rest + Perch::new(move |parent| {
                let before = parent.last_child();
                let built = drawn.build(parent);
                let first = match before {
                    Some(b) => b.next_sibling(),
                    None => parent.first_child(),
                };
                if let Some(e) = first.and_then(|n| n.dyn_into::<Element>().ok()) {
                    e.set_attribute(&name, &value).expect("attribute");
                }
                built
            }))
            .run(ctx);
            r
        }))
    }

    /// `self >>= f` (the monad of the widgets): `f` runs with each value of the widget. What `f` draws goes in an element
    /// of its own (`span#id`), after what the widget drew: if the widget gives its value later (an event), `f` draws again in
    /// that element, which is cleared first.
    pub fn and_then<B: Clone + Send + Sync + 'static>(self, f: impl Fn(A) -> Widget<B> + Send + Sync + 'static) -> Widget<B>
    where
        A: Clone + Sync,
    {
        let (x, f) = (self.0, Arc::new(f));
        Widget(Trans::new(move |ctx| {
            let id1 = gen_new_id().run(ctx)?;
            let rest = take_html().run(ctx)?;
            // whether the value of the widget is given in this very run (and not later, by an event)
            let sync = Arc::new(AtomicBool::new(true));
            let inline = Arc::new(AtomicBool::new(false));
            let g = {
                let (f, id1, rest, sync, inline) = (f.clone(), id1.clone(), rest.clone(), sync.clone(), inline.clone());
                move |a: A| {
                    let (f, id1, rest, sync, inline) = (f.clone(), id1.clone(), rest.clone(), sync.clone(), inline.clone());
                    Trans::new(move |ctx| {
                        if sync.load(Ordering::SeqCst) {
                            inline.store(true, Ordering::SeqCst);
                            let form1 = take_html().run(ctx)?;
                            let r = f(a.clone()).0.run(ctx);
                            let form2 = take_html().run(ctx)?;
                            set_data(rest.clone() + form1 + span(form2).attr("id", &id1)).run(ctx)?;
                            r
                        } else {
                            continue_ids().run(ctx)?;
                            run_widget_id(f(a.clone()), &id1).run(ctx)
                        }
                    })
                }
            };
            let r = bind(x.clone(), g).run(ctx);
            sync.store(false, Ordering::SeqCst);
            if !inline.load(Ordering::SeqCst) {
                let form1 = take_html().run(ctx)?;
                set_data(rest + form1 + span(no_html()).attr("id", &id1)).run(ctx)?;
            }
            r
        }))
    }

    /// `self <** other` (`atEnd'`): `other` is the button; every time that it happens, `self` runs again and reads the page
    pub fn at_end_again<B: Send + 'static>(self, other: Widget<B>) -> Widget<A> {
        Widget(at_end_again(self.0, other.0))
    }

    /// `self <*** other`
    pub fn at_end<B: Send + 'static>(self, other: Widget<B>) -> Widget<A>
    where
        A: Clone + Sync,
    {
        Widget(at_end(self.0, other.0))
    }

    /// `self **> other`
    pub fn seq_right<B: Send + 'static>(self, other: Widget<B>) -> Widget<B> {
        Widget(seq_right(self.0, other.0))
    }

    /// The widget with an event (`fire`, `wake`, `raiseEvent`)
    pub fn fire(self, event: BrowserEvent) -> Widget<A>
    where
        A: Clone + Sync,
    {
        raise_event(self, event)
    }
}

/// `(,) <$> a <*> b`: both widgets draw, and the value is there when both have one
pub fn wlift2<A, B, C>(f: impl Fn(A, B) -> C + Send + Sync + 'static, a: Widget<A>, b: Widget<B>) -> Widget<C>
where
    A: Clone + Send + Sync + 'static,
    B: Clone + Send + Sync + 'static,
    C: Send + 'static,
{
    Widget(lift2(f, a.0, b.0))
}

/// Runs `x` and, when it ends, the identifier of the line goes back to where it was (`alternative`)
fn alternative<A: Clone + Send + Sync + 'static>(x: Trans<A>) -> Trans<A> {
    Trans::new(move |ctx| {
        let saved = get_data::<IdLine>().run(ctx)?;
        let restore = Trans::new(move |ctx| {
            if let Some(line) = &saved {
                set_data((**line).clone()).run(ctx)?;
            }
            Some(())
        });
        at_end(x.clone(), restore).run(ctx)
    })
}

impl<A: Clone + Send + Sync + 'static> BitOr for Widget<A> {
    type Output = Widget<A>;
    /// `<|>`: each alternative starts from the line where the `<|>` began and leaves it as it was
    fn bitor(self, other: Widget<A>) -> Widget<A> {
        Widget(alternative(self.0) | alternative(other.0))
    }
}

/// A widget that gives no value (`noWidget`, `empty`)
pub fn no_widget<A: Send + 'static>() -> Widget<A> {
    Widget(empty())
}

/// `v ++> w`: `v` is drawn before the widget (`++>`)
pub fn html_before<A: Send + 'static>(v: Perch, w: Widget<A>) -> Widget<A> {
    let w = w.0;
    Widget(Trans::new(move |ctx| {
        add_sdata(v.clone()).run(ctx)?;
        w.run(ctx)
    }))
}

/// Draws HTML and gives nothing (`wraw`, `rawHtml`)
pub fn raw_html(v: Perch) -> Widget<()> {
    Widget(Trans::new(move |ctx| add_sdata(v.clone()).run(ctx)))
}

/// A value that is not a widget, to compose with them (`return`)
pub fn wpure<A: Clone + Send + Sync + 'static>(a: A) -> Widget<A> {
    Widget(pure(a))
}

// ---------------------------------------------------------------------------------------------------------------
// Render

/// Builds in the page what the widget draws, where the previous `render` left its line, and gives the value of the widget
/// (`render`). After an event, the rendering of the `render`s that follow is deleted: they are drawn again.
pub fn render<A: Clone + Send + Sync + 'static>(w: Widget<A>) -> Trans<A> {
    let w = w.0;
    // the line where it builds (the first time, a new one in the body) and the identifiers of the next line
    let prepare = Trans::new(|ctx| {
        let line = match get_data::<IdLine>().run(ctx)? {
            Some(l) => (*l).clone(),
            None => {
                let id1 = gen_new_id().run(ctx)?;
                let top: web_sys::Node = elem_by_id("edited").map(Into::into).unwrap_or_else(|| document().body().expect("body").into());
                span(no_html()).attr("id", &id1).build(&top);
                IdLine { level: 0, id: id1 }
            }
        };
        set_data(line.clone()).run(ctx)?;
        let id2 = gen_new_id().run(ctx)?;
        Some((line.level, line.id, id2))
    });
    tdo! {
        [w]
        let (level, id1, id2) = prepare;
        // the widget runs, and after each of its threads the HTML that it left is built
        let r = at_end(w.clone(), draw_in(id1.clone(), id2.clone()));
        finish_render(level, id2.clone(), r)
    }
}

/// Builds what the widget left in the line, followed by the empty element where the next `render` goes
fn draw_in(id1: String, id2: String) -> Trans<()> {
    Trans::new(move |ctx| {
        let drawn = html().run(ctx)?;
        let container = elem_by_id(&id1).unwrap_or_else(|| panic!("not found: {id1}"));
        span(drawn + span(no_html()).attr("id", &id2)).build(&container);
        del_data::<Perch>().run(ctx)
    })
}

/// After an event what follows is drawn again; the next line is the empty element
fn finish_render<A: Clone + Send + Sync + 'static>(level: usize, id2: String, r: A) -> Trans<A> {
    Trans::new(move |ctx| {
        if get_data::<ExecEvent>().run(ctx)?.is_some() {
            if let Some(e2) = elem_by_id(&id2) {
                delete_siblings(&e2);
                clear_children(&e2);
            }
            del_data::<ExecEvent>().run(ctx);
            del_data::<Perch>().run(ctx);
        }
        set_data(IdLine { level: level + 1, id: id2.clone() }).run(ctx)?;
        Some(r.clone())
    })
}

/// A page made of widgets, with no `render` (`runBody`): the widget runs in a new element of the body
pub fn run_body<A: Clone + Send + Sync + 'static>(w: Widget<A>) -> Trans<A> {
    Trans::new(move |ctx| {
        let id1 = gen_new_id().run(ctx)?;
        let body: web_sys::Node = document().body().expect("body").into();
        span(no_html()).attr("id", &id1).build(&body);
        del_data::<ExecEvent>().run(ctx);
        set_data(IdLine { level: 0, id: id1.clone() }).run(ctx)?;
        run_widget_id(w.clone(), &id1).run(ctx)
    })
}

/// Runs the widget and builds what it draws in the element with this `id` (`runWidgetId`)
fn run_widget_id<A: Clone + Send + Sync + 'static>(w: Widget<A>, id: &str) -> Trans<A> {
    let id = id.to_string();
    Trans::new(move |ctx| {
        let e = elem_by_id(&id)?;
        clear_children(&e);
        let build = {
            let e = id.clone();
            Trans::new(move |ctx| {
                let drawn = html().run(ctx)?;
                drawn.build(&elem_by_id(&e)?.into());
                del_data::<Perch>().run(ctx)
            })
        };
        at_end(w.0.clone(), build).run(ctx)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Events

/// The events of the page that a widget can wait for (`BrowserEvent`)
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BrowserEvent {
    OnLoad,
    OnUnload,
    OnChange,
    OnFocus,
    OnMouseMove,
    OnMouseOver,
    OnMouseOut,
    OnClick,
    OnDblClick,
    OnMouseDown,
    OnMouseUp,
    OnBlur,
    OnKeyPress,
    OnKeyUp,
    OnKeyDown,
}

impl BrowserEvent {
    /// The name of the event in the page: `click` for `OnClick`
    pub fn name(self) -> String {
        format!("{self:?}").trim_start_matches("On").to_lowercase()
    }

    /// What the page tells about the event
    fn data(self, e: &web_sys::Event) -> EventData {
        use BrowserEvent::*;
        let mouse = || e.dyn_ref::<web_sys::MouseEvent>().map(|m| (m.client_x(), m.client_y())).unwrap_or((0, 0));
        let data = match self {
            OnClick | OnDblClick | OnMouseDown | OnMouseUp => {
                e.stop_propagation();
                EvData::Click { button: e.dyn_ref::<web_sys::MouseEvent>().map_or(0, |m| m.button() as i32), at: mouse() }
            }
            OnMouseMove | OnMouseOver => {
                e.stop_propagation();
                EvData::Mouse(mouse())
            }
            OnKeyPress | OnKeyUp | OnKeyDown => {
                e.stop_propagation();
                EvData::Key(e.dyn_ref::<web_sys::KeyboardEvent>().map_or(0, |k| k.key_code() as i32))
            }
            _ => EvData::NoData,
        };
        EventData { name: self.name(), data }
    }
}

/// The widget with an event: it draws its HTML inside an `<event>` that has the handler. When the event happens, the widget
/// runs again, in `ExecEvent` mode, so that it reads the page and gives the value, and the computation goes on (`raiseEvent`).
pub fn raise_event<A: Clone + Send + Sync + 'static>(w: Widget<A>, event: BrowserEvent) -> Widget<A> {
    Widget(Trans::new(move |ctx| {
        let id = gen_new_id().run(ctx)?;
        set_data(EventId(id)).run(ctx)?;
        // the handler of the page calls the one that the computation leaves here when it waits for the event
        let handler: Arc<Mutex<Option<Arc<dyn Fn(EventData) + Send + Sync>>>> = Arc::default();
        let wait = handler.clone();
        let wr = w.0.clone();
        let on_event = tdo! {
            [wr]
            let data = react_nokeep(move |cb: Arc<dyn Fn(EventData) + Send + Sync>| *wait.lock().unwrap() = Some(cb), || ());
            set_data(data);
            set_data(ExecEvent);
            // its value is read again from the page
            let r = wr;
            // its rendering is already in the page
            del_data::<Perch>();
            pure(r)
        };
        let from_page: Arc<dyn Fn(web_sys::Event) + Send + Sync> = Arc::new(move |e| {
            if let Some(h) = handler.lock().unwrap().clone() {
                h(event.data(&e));
            }
        });
        let draw = w.clone().within(move |be| be.on(&event.name(), from_page.clone())).0;
        (on_event | draw).run(ctx)
    }))
}

/// The data of the last event that happened (`getEventData`)
pub fn get_event_data() -> Widget<EventData> {
    Widget(Trans::new(|ctx| {
        Some(get_data::<EventData>().run(ctx)?.map_or_else(|| EventData { name: "Onload".into(), data: EvData::NoData }, |d| (*d).clone()))
    }))
}

/// Draws `v` with an event and gives the data of the event when it happens (`pass`)
pub fn pass(v: Perch, event: BrowserEvent) -> Widget<EventData> {
    let reset = Trans::new(|ctx| set_data(EventData { name: "Onload".into(), data: EvData::NoData }).run(ctx));
    let name = event.name();
    Widget(tdo! {
        [name]
        reset.clone();
        raw_html(v.clone()).fire(event).0;
        let e = get_event_data().0;
        guard_event(name.clone(), e)
    })
}

fn guard_event(name: String, e: EventData) -> Trans<EventData> {
    Trans::new(move |_| (e.name == name).then(|| e.clone()))
}

// ---------------------------------------------------------------------------------------------------------------
// Reading the page

/// What can be read from a text box: it is written with `Display` and read with `FromStr`
pub trait Param: FromStr + Display + Clone + Send + Sync + 'static {}
impl<T: FromStr + Display + Clone + Send + Sync + 'static> Param for T {}

/// The element of this identifier inside the line where the widgets are being drawn (`elemBySeq`)
fn elem_by_seq(ctx: &mut Ctx, id: &str) -> Option<Element> {
    let line = get_data::<IdLine>().run(ctx)??;
    let prefix: String = id.chars().take_while(|c| *c != 'p').collect();
    elem_by_id(&line.id)?.query_selector(&format!("[id^='{prefix}']")).ok()?
}

/// A property of an element, as a text (`getProp`)
pub fn get_prop(e: &Element, prop: &str) -> String {
    let v = js_sys::Reflect::get(e, &prop.into()).unwrap_or(wasm_bindgen::JsValue::UNDEFINED);
    v.as_string().or_else(|| v.as_bool().map(|b| b.to_string())).unwrap_or_default()
}

enum ParamResult<A> {
    NoParam,
    NotValidated(String, Perch),
    Validated(A),
}

/// The value of the element, read as an `A` (`getParam1`)
fn get_param1<A: Param>(ctx: &mut Ctx, exact: bool, id: &str) -> ParamResult<A> {
    let element = if exact { elem_by_id(id) } else { elem_by_seq(ctx, id) };
    let Some(e) = element else { return ParamResult::NoParam };
    let text = get_prop(&e, "value");
    match text.parse::<A>() {
        Ok(v) => ParamResult::Validated(v),
        Err(_) => ParamResult::NotValidated(text.clone(), inred(&format!("can't read \"{text}\"")).clone()),
    }
}

/// Red text
fn inred(msg: &str) -> Perch {
    b(msg.to_string()).attr("style", "color:red")
}

/// An `input` (`finput`)
fn finput(id: &str, kind: &str, value: &str, checked: bool) -> Perch {
    let tag = perch::input().attr("type", kind).attr("id", id).attr("value", value);
    if checked {
        tag.attr("checked", "")
    } else {
        tag
    }
}

/// A box that reads a value (`getParam`)
fn get_param<A: Param>(look: Option<&str>, kind: &str, initial: Option<A>) -> Widget<A> {
    let (look, kind) = (look.map(String::from), kind.to_string());
    Widget(Trans::new(move |ctx| {
        let id = match &look {
            Some(n) => n.clone(),
            None => gen_new_id().run(ctx)?,
        };
        match get_param1::<A>(ctx, true, &id) {
            ParamResult::Validated(x) => {
                add_sdata(finput(&id, &kind, &x.to_string(), false)).run(ctx)?;
                Some(x)
            }
            ParamResult::NotValidated(text, err) => {
                add_sdata(finput(&id, &kind, &text, false) + err).run(ctx)?;
                None
            }
            ParamResult::NoParam => {
                set_parallel_mode().run(ctx)?;
                let shown = initial.as_ref().map(|v| v.to_string()).unwrap_or_default();
                add_sdata(finput(&id, &kind, &shown, false)).run(ctx)?;
                None
            }
        }
    }))
}

/// A text box of any type that reads and shows (`getTextBox`)
pub fn get_text_box<A: Param>(initial: Option<A>) -> Widget<A> {
    get_param(None, "text", initial)
}

/// A text box of strings (`inputString`)
pub fn input_string(initial: Option<&str>) -> Widget<String> {
    get_text_box(initial.map(String::from))
}

/// A text box of integers (`inputInt`)
pub fn input_int(initial: Option<i64>) -> Widget<i64> {
    get_text_box(initial)
}

/// A text box of decimal numbers (`inputDouble`)
pub fn input_double(initial: Option<f64>) -> Widget<f64> {
    get_text_box(initial)
}

/// A button that gives its label (`inputSubmit`)
pub fn input_submit<A: Param>(label: A) -> Widget<A> {
    get_param(None, "submit", Some(label))
}

/// A multiline text (`getMultilineText`, `textArea`)
pub fn text_area(initial: &str) -> Widget<String> {
    let initial = initial.to_string();
    Widget(Trans::new(move |ctx| {
        let id = gen_new_id().run(ctx)?;
        match get_param1::<String>(ctx, true, &id) {
            ParamResult::Validated(x) => {
                add_sdata(textarea(x).attr("id", &id)).run(ctx)?;
                Some(
                    elem_by_id(&id).map(|e| get_prop(&e, "value")).unwrap_or_default(),
                )
            }
            ParamResult::NotValidated(text, _) => {
                add_sdata(textarea(text).attr("id", &id)).run(ctx)?;
                None
            }
            ParamResult::NoParam => {
                set_parallel_mode().run(ctx)?;
                add_sdata(textarea(initial.clone()).attr("id", &id)).run(ctx)?;
                None
            }
        }
    }))
}

// ---------------------------------------------------------------------------------------------------------------
// Buttons and links

/// A button that gives `x` when it is clicked (`wbutton`)
pub fn wbutton<A: Clone + Send + Sync + 'static>(x: A, label: &str) -> Widget<A> {
    let label = label.to_string();
    Widget(tdo! {
        [x, label]
        let id = gen_new_id();
        pass(perch::input().attr("type", "submit").attr("id", &id).attr("value", &label), BrowserEvent::OnClick).0;
        pure(x)
    })
}

/// A link that gives `x` when it is clicked (`wlink`)
pub fn wlink<A: Display + Clone + Send + Sync + 'static>(x: A, content: Perch) -> Widget<A> {
    Widget(tdo! {
        [x, content]
        pass(a(content.clone()).attr("href", "#"), BrowserEvent::OnClick).0;
        record_path(x.to_string());
        pure(x)
    })
}

/// The path of the links that were followed is the address of the page (`wlink`)
fn record_path(step: String) -> Trans<()> {
    Trans::new(move |ctx| {
        let mut path = get_data::<Path>().run(ctx)?.map_or_else(Vec::new, |p| p.0.clone());
        path.push(step.to_lowercase());
        let address = format!("/{}.html", path.join("/"));
        set_data(Path(path)).run(ctx)?;
        if let Some(h) = web_sys::window().and_then(|w| w.history().ok()) {
            let _ = h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&address));
        }
        Some(())
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Radio buttons, check boxes, select

/// A radio button of the group that `get_radio` is defining; it gives its value when it is checked (`setRadio`)
pub fn set_radio<A: Param>(checked: bool, v: A) -> Widget<A> {
    Widget(Trans::new(move |ctx| {
        let name = get_data::<RadioId>().run(ctx)??.0.clone();
        let id = gen_new_id().run(ctx)?;
        let element = elem_by_seq(ctx, &id);
        let is_checked = element.as_ref().is_some_and(|e| get_prop(e, "checked") == "true");
        add_sdata(finput(&id, "radio", &v.to_string(), checked).attr("name", &name)).run(ctx)?;
        if is_checked {
            get_prop(&element?, "value").parse::<A>().ok()
        } else {
            None
        }
    }))
}

/// A radio button that raises the event of the click (`setRadioActive`)
pub fn set_radio_active<A: Param>(checked: bool, v: A) -> Widget<A> {
    set_radio(checked, v).fire(BrowserEvent::OnClick)
}

/// A group of radio buttons: the value of the one that is checked (`getRadio`)
pub fn get_radio<A: Param>(radios: Vec<Widget<A>>) -> Widget<A> {
    Widget(Trans::new(move |ctx| {
        let id = gen_new_id().run(ctx)?;
        set_data(RadioId(id)).run(ctx)?;
        let any = radios.iter().rev().fold(no_widget::<A>(), |rest, w| w.clone() | rest);
        let r = at_end(any.0, del_data::<RadioId>());
        r.run(ctx)
    }))
}

/// The values of the check boxes that are checked, in the order of the boxes (`CheckBoxes`)
#[derive(Clone, Debug, PartialEq)]
pub struct CheckBoxes<A>(pub Vec<A>);

/// A check box: its value if it is checked (`setCheckBox`). Boxes are combined with `+` and read with `get_check_boxes`.
pub fn set_check_box<A: Display + Clone + Send + Sync + 'static>(checked: bool, v: A) -> Widget<CheckBoxes<A>> {
    Widget(Trans::new(move |ctx| {
        let id = gen_new_id().run(ctx)?;
        let element = elem_by_seq(ctx, &id);
        add_sdata(finput(&id, "checkbox", &v.to_string(), checked)).run(ctx)?;
        let on = match element {
            None => checked,
            Some(e) => get_prop(&e, "checked") == "true",
        };
        Some(CheckBoxes(if on { vec![v.clone()] } else { vec![] }))
    }))
}

/// Both groups of boxes, side by side (`<>` of `CheckBoxes`)
pub fn check_boxes_and<A: Display + Clone + Send + Sync + 'static>(a: Widget<CheckBoxes<A>>, b: Widget<CheckBoxes<A>>) -> Widget<CheckBoxes<A>> {
    wlift2(|CheckBoxes(mut x), CheckBoxes(y)| {
        x.extend(y);
        CheckBoxes(x)
    }, a, b)
}

/// The values of the boxes that are checked, once an event has happened (`getCheckBoxes`)
pub fn get_check_boxes<A: Display + Clone + Send + Sync + 'static>(w: Widget<CheckBoxes<A>>) -> Widget<Vec<A>> {
    // as a step of its own: when the event goes on after the boxes, the value that follows has to be the list
    Widget(tdo! {
        [w]
        let boxes = w.0.clone();
        only_after_event(boxes.0)
    })
}

/// The values, if the widget runs because of an event (the first time nothing is given)
fn only_after_event<A: Clone + Send + Sync + 'static>(rs: Vec<A>) -> Trans<Vec<A>> {
    Trans::new(move |ctx| get_data::<ExecEvent>().run(ctx)?.map(|_| rs.clone()))
}

/// An option of a select; it gives no value by itself (`setOption`)
pub fn set_option(value: impl Display, content: impl ToElem) -> Widget<()> {
    set_option1(value, content, false)
}

/// An option that is selected at first (`setSelectedOption`)
pub fn set_selected_option(value: impl Display, content: impl ToElem) -> Widget<()> {
    set_option1(value, content, true)
}

fn set_option1(value: impl Display, content: impl ToElem, selected: bool) -> Widget<()> {
    let (value, content) = (value.to_string(), content.to_elem());
    Widget(Trans::new(move |ctx| {
        let tag = Perch::element("option").attr("value", &value).child(content.clone());
        add_sdata(if selected { tag.attr("selected", "") } else { tag }).run(ctx)?;
        None
    }))
}

/// A select with the options that the widget defines: the value of the one that is selected (`getSelect`). It takes its
/// identifier from the event (`fire`) of the widget.
pub fn get_select<A: Param>(options: Widget<()>) -> Widget<A> {
    let options = options.0;
    Widget(Trans::new(move |ctx| {
        let id = get_data::<EventId>().run(ctx)??.0.clone();
        let r = get_param1::<A>(ctx, true, &id);
        let draw = Widget(options.clone()).within({
            let id = id.clone();
            move |opts| select(opts).attr("id", &id)
        });
        draw.0.run(ctx);
        match r {
            ParamResult::Validated(v) => Some(v),
            _ => None,
        }
    }))
}
