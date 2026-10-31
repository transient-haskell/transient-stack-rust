//! `Chat2.hs`: a name (with a default value) and a message; what is sent is shown with the name. The box of the message is a cell
//! that the program could empty.

use axiom::*;
use transient_core::*;

pub fn feature() -> Cloud<()> {
    let entry = box_cell::<String>("msg").attr("size", "60");
    on_browser(region(cdo! {
        [entry]
        let (nick, text) = local(render(
            wlift2(
                |nick, text| (nick, text),
                input_string(Some("anonymous")).attr("size", "10").fire(BrowserEvent::OnChange) | wpure("anonymous".to_string()),
                entry.mk(None).fire(BrowserEvent::OnChange),
            )
            .at_end_again(input_submit("send".to_string()).append_html(br())),
        ));
        local(render(raw_html(p(format!("{nick}> {text}")))));
        cempty::<()>()
    }))
}
