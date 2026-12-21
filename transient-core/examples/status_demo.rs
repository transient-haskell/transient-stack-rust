//! The status of the response (`set_status`), also in a stream.
//!
//! ```text
//! cargo run --features tls --example status_demo -- denied -p start/127.0.0.1/8120
//!   curl -i http://127.0.0.1:8120/go/x           403 and the message
//! cargo run --features tls --example status_demo -- feed -p start/127.0.0.1/8120
//!   curl -iN http://127.0.0.1:8120/go/x          202: the head arrives at once, the messages as they are sent
//! ```
use std::time::Duration;
use transient_core::*;

/// An answer with a status of its own
fn denied() -> Cloud<()> {
    cdo! {
        let v = minput::<String, _>("go", "go");
        local(tdo! { set_status(403); output(&format!("no: {v}")) })
    }
}

/// A stream that has the status set before it starts: the head is written when the stream starts, not with its first message
fn feed() -> Cloud<()> {
    cdo! {
        let v = minput::<String, _>("go", "go");
        local(set_status(202));
        mstream(cdo! {
            local(sleep(Duration::from_millis(600)));
            moutput(&format!("first {v}"));
            local(sleep(Duration::from_millis(600)));
            moutput(&"second");
            local(empty())
        })
    }
}

/// READY is written when its endpoints are registered and waiting for requests
fn ready(program: Cloud<()>) -> Cloud<()> {
    cdo! {
        [program]
        on_all(abduce());
        on_all(on_wait_threads(|_| lift(|| println!("READY"))));
        program
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let program = match args[1].as_str() {
        "denied" => denied(),
        "feed" => feed(),
        other => panic!("unknown program {other}"),
    };
    let _: Result<(), String> = keep_args(&args[2..], init_node(ready(program)));
}
