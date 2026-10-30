//! `axiom/tests/widgets.hs`: different input elements, with events, composed with the operators. The page is the alternative (`|`)
//! of the buttons and a link: an event in one of the widgets does not touch the others.
#![cfg(target_arch = "wasm32")]

use axiom::*;
use std::fmt;
use transient_core::*;
use wasm_bindgen::prelude::*;

#[derive(Clone, Debug, PartialEq)]
struct Person {
    name: String,
    age: i64,
}

/// As `show` of the original shows a record
impl fmt::Display for Person {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Person {{name = {:?}, age = {}}}", self.name, self.age)
    }
}

/// `show` of a string and of a list of strings, as Haskell writes them
fn show_list(xs: &[String]) -> String {
    format!("[{}]", xs.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(","))
}

fn returns(shown: String) -> Trans<()> {
    render(raw_html(" returns: ".to_elem() + b(shown)))
}

fn input_person() -> Trans<()> {
    tdo! {
        let per = render(
            wlift2(
                |name, age| Person { name, age },
                input_string(None).attr("placeholder", "Enter the name").within(div),
                input_int(None).attr("placeholder", "Enter the age (Int)").within(div).fire(BrowserEvent::OnChange),
            )
            .at_end_again(input_submit("send".to_string()).fire(BrowserEvent::OnClick).append_html(br() + br())),
        );
        render(raw_html(b("input boxes returned:") + p(per.to_string())))
    }
}

fn radio() -> Trans<()> {
    tdo! {
        let r = render(get_radio(
            ["red", "green", "blue"].iter().map(|v| html_before(v.to_elem(), set_radio_active(true, v.to_string()))).collect(),
        ));
        returns(format!("{r:?}"))
    }
}

fn check_button() -> Trans<()> {
    let box_of = |checked: bool, name: &str, label: &str| {
        set_check_box(checked, name.to_string()).append_html(b(label.to_string())).fire(BrowserEvent::OnClick)
    };
    tdo! {
        let rs = render(html_before(br(), html_before(br(), get_check_boxes(
            check_boxes_and(box_of(false, "Red", "red"), check_boxes_and(box_of(true, "Green", "green"), box_of(false, "blue", "blue"))),
        ))));
        returns(show_list(&rs));
        empty()
    }
}

fn select_widget() -> Trans<()> {
    tdo! {
        let r = render(html_before(br(), html_before(br(), get_select::<String>(
            set_option("red", "red") | set_option("green", "green") | set_option("blue", "blue"),
        ).fire(BrowserEvent::OnClick))));
        returns(format!("{r:?}"))
    }
}

fn buttons() -> Trans<()> {
    tdo! {
        render(raw_html(p("Different input elements:")));
        input_person() | radio() | check_button() | select_widget()
    }
}

fn link_sample() -> Trans<()> {
    tdo! {
        let r = render(html_before(br(), html_before(br(), wlink("Hi!".to_string(), "This link say Hi!".to_elem()).fire(BrowserEvent::OnClick))));
        render(raw_html(b(format!(" returns {r}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(buttons() | link_sample());
}
