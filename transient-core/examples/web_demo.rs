//! A node that serves REST endpoints with `minput` (the `MultiUser.hs` and `AppMinput.hs` programs of the Haskell battery).
//!
//! ```text
//! web_demo <program> -p start/127.0.0.1/9300
//! ```
//!
//! The command line is the one of the Haskell programs (`start/<host>/<port>`, `saveonexit`...). The programs:
//!
//! ```text
//! multiuser       users that create an endpoint another user invokes (publish / published)
//! appminput       the applicative of two inputs and a final one
//! endpt           multiuser with the console command `endpt` (the interface of each endpoint)
//! post            inputs of different types: a POST body, a tuple and a list (WebPost.hs)
//! collectback     the handlers registered by the branches of a `collectc` are all there afterwards
//! collect         `collectc` of two calls to the endpoint `test`, restart-proof (CollectTest.hs)
//! combos          monadic, alternative, applicative, nested and stream combinations of `minput` (MinputCombos.hs)
//! collectout      can the program write, after a `collectc`, to the browsers that called its `minput`?
//! auction         an auction for several users: `publish`, `mstream`, `collectc` with a time limit (AuctionDemo.hs)
//! ```

use std::time::Duration;
use transient_core::*;

/// Alice locks a number; the endpoint `enterguess` is published and invoked by other users, each in their own session
fn guessgame(name: String) -> Cloud<()> {
    cdo! {
        [name]
        minput::<(), _>("guessgame", "play guessgame") | published("lock");
        let lock = minput::<i64, _>("enterlock", format!("{name}: lock a number to guess it"));
        let guess = publish(true, "lock", minput::<i64, _>("enterguess", format!("guess the number entered by: {name}")));
        local(lift(move || println!("GUESS {name} ({lock},{guess})")));
        minput::<(), _>("entered", vec![("entered number".to_string(), guess.to_string()), ("success".to_string(), if lock == guess { "True" } else { "False" }.to_string())])
    }
}

fn multiuser() -> Cloud<()> {
    cdo! {
        let name = minput::<String, _>("enterw", "enter your name");
        guessgame(name)
    }
}

/// Two inputs in an applicative, in any order, and an endpoint with the result
fn appminput() -> Cloud<()> {
    cdo! {
        let r = clift2(|a: String, b: String| a + &b, minput::<String, _>("t1", "first"), minput::<String, _>("t2", "second"));
        local(lift({ let r = r.clone(); move || println!("MINPUT RESOLVED {r}") }));
        minput::<(), _>("final", ("RESULT".to_string(), r))
    }
}

/// A POST body, a tuple and a list, as `WebPost.hs`
fn post_demo() -> Cloud<()> {
    cdo! {
        minput::<(), _>("start", "hello");
        let PostData(i) = minput::<PostData<i64>, _>("endp", "enter an int");
        local(lift(move || println!("GOT {i}")));
        let ab = minput::<(i64, String), _>("pair", "pair");
        local(lift({ let ab = ab.clone(); move || println!("PAIR ({},{:?})", ab.0, ab.1) }));
        let xs = minput::<Vec<i64>, _>("list", "a list");
        local(lift({ let xs = xs.clone(); move || println!("LIST [{}]", xs.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")) }));
        minput::<(), _>("end", "done")
    }
}

/// `collectc` with `minput` and jobs: two calls to the endpoint `test` are collected, even if the node is restarted between
/// them (start it again with `jobs/exec`). The results go to files: the console of several threads gets mixed up.
fn collect_demo() -> Cloud<()> {
    let mark = |file: &'static str, text: String| local(lift(move || {
        use std::io::Write;
        writeln!(std::fs::OpenOptions::new().create(true).append(true).open(file).unwrap(), "{text}").unwrap();
    }));
    cdo! {
        let r = collectc(2, 0, minput::<String, _>("test", "enter string"));
        mark("collected.txt", format!("{r:?}"));
        local(lift({ let r = r.clone(); move || println!("COLLECTED {r:?}") }));
        mark("reached-results.txt", "1".into());
        minput::<(), _>("results", "see results");
        // this runs only when the endpoint `results` is invoked
        mark("results-called.txt", "1".into())
    }
}

/// Each branch registers an `on_undo` handler: after the collection `undo` runs the ones of both
fn collect_back_demo() -> Cloud<()> {
    cdo! {
        let _r = collectc(2, 0, cdo! {
            let x = minput::<String, _>("test", "enter string");
            on_all(on_undo(once(x.clone()), { let x = x.clone(); lift(move || { println!("UNDO {x}"); x.clone() }) }))
        });
        on_all(undo::<()>())
    }
}

fn step(s: &str) -> Cloud<()> {
    minput(s, s)
}

fn out(s: impl Into<String>) -> Cloud<()> {
    moutput(&s.into())
}

/// An output that comes later, in a branch that gives no result
fn late(s: &'static str) -> Cloud<()> {
    cdo! {
        local(sleep(Duration::from_millis(700)));
        out(s);
        local(empty())
    }
}

/// Every response must end by itself, once, with the messages of its step
fn combos() -> Cloud<()> {
    // monadic
    let seq = cdo! { step("a1"); step("a2"); step("a-end") };
    // alternative, then a common continuation
    let alt = cdo! { step("b1") | step("b2"); step("b-after") };
    // alternative of two chains
    let chains = cdo! { step("c1"); step("c2"); out("c done") } | cdo! { step("d1"); step("d2"); out("d done") };
    // a branch that only responds, and the other that waits
    let out_branch = cdo! {
        step("e1");
        cdo! { out("e hello"); local(empty::<()>()) } | step("e2");
        out("e done")
    };
    // a branch that responds later, while the other waits
    let late_branch = cdo! { step("f1"); late("f late") | step("f2"); out("f done") };
    // applicative
    let appl = cdo! {
        step("g1");
        let r = clift2(|a: String, b: String| a + " " + &b, minput::<String, _>("g-p", "g-p"), minput::<String, _>("g-q", "g-q"));
        out(format!("g done {r}"))
    };
    // nested alternatives
    let nested = cdo! { step("h1") | (step("h2") | step("h3")); step("h-after") };
    // a stream whose computation finishes: its response ends then, not before
    let stream = cdo! { step("s1"); step("s2") | mstream(late("s late")); out("s done") };
    cdo! {
        [seq, alt, chains, out_branch, late_branch, appl, nested, stream]
        step("start");
        seq | alt | chains | out_branch | late_branch | appl | nested | stream
    }
}

/// Two browsers call the `minput` of a `collectc`; after it the program writes to the browser
fn collect_output() -> Cloud<()> {
    cdo! {
        let r = collectc(2, 0, minput::<String, _>("test", "enter string"));
        moutput(&format!("collected {r:?}"))
    }
}

/// What goes through the mailbox of an auction
#[derive(Clone)]
enum AuctionEvent {
    /// bidder and amount
    Bid(String, i64),
    /// the announcement of the result
    Closed(String),
}

/// One user creates an auction with a duration; the others enter it with a name and bid. The bids of all of them are streamed
/// to all of them, and when the time is over the winner is announced in the same stream.
fn auction() -> Cloud<()> {
    let create = cdo! {
        let request = minput::<(String, i64, i64), _>("create", "create an auction: product, minimum price and duration in seconds");
        run_auction(request.0.clone(), request.1, request.2)
    };
    let enter_auctions = cdo! {
        minput::<(), _>("enterAuctions", "list of auctions");
        published("auction")
    };
    cdo! {
        [create, enter_auctions]
        minput::<(), _>("start", "start");
        create | enter_auctions
    }
}

/// The auction once it is created: each result of the `collectc` is a bid, and it ends when the time is over
fn run_auction(product: String, price: i64, seconds: i64) -> Cloud<()> {
    cdo! {
        [product]
        let auction = local(Trans::new({ let product = product.clone(); move |_| Some(format!("{product}-{}", gen_new_id())) }));
        moutput(&"auction created");
        let bids = collectc(0, seconds as u64 * 1_000_000, cdo! {
            [product, auction]
            publish(false, "auction", minput::<(), _>("enterIt", ("enter this auction", product.clone(), price)));
            let bidder = minput::<String, _>("bidder", format!("auction of {product}: enter your name"));
            enter_bid(auction.clone(), price, bidder) | cdo! { mstream(local(stream_bids(auction.clone()))); cempty() }
        });
        let result = local(lift({ let product = product.clone(); let bids = bids.clone(); move || pure_result(&product, &bids) }));
        local(lift({ let result = result.clone(); move || println!("{result}") }));
        moutput(&result);
        // no more events: the streams finish
        local(lift({ let (auction, result) = (auction.clone(), result.clone()); move || {
            put_mailbox_key(auction.clone(), AuctionEvent::Closed(result.clone()));
            delete_mailbox_key::<String, AuctionEvent>(auction.clone());
        } }))
    }
}

fn pure_result(product: &str, bids: &[(String, i64)]) -> String {
    match bids.iter().max_by_key(|(bidder, amount)| (*amount, bidder.clone())) {
        None => format!("auction closed. No bids for {product}"),
        Some((bidder, amount)) => format!("auction closed. Winner: {bidder}, product: {product}, price: {amount}"),
    }
}

fn enter_bid(auction: String, price: i64, bidder: String) -> Cloud<(String, i64)> {
    cdo! {
        [auction, bidder]
        let amount = minput::<i64, _>("enterBid", format!("{bidder}: enter your bid"));
        if amount < price {
            cdo! { moutput(&format!("bid too low: the minimum is {price}")); cempty() }
        } else {
            cdo! {
                local(lift({ let (auction, bidder) = (auction.clone(), bidder.clone()); move || put_mailbox_key(auction.clone(), AuctionEvent::Bid(bidder.clone(), amount)) }));
                conce((bidder.clone(), amount))
            }
        }
    }
}

/// The stream of a bidder: all the bids and, at the end, the result
fn stream_bids(auction: String) -> Trans<()> {
    tdo! {
        let event = get_mailbox_key::<String, AuctionEvent>(auction);
        output(&match event {
            AuctionEvent::Bid(bidder, amount) => format!("{bidder} bids {amount}"),
            AuctionEvent::Closed(result) => result,
        })
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(300));
        println!("READY");
    });
    let rest = &args[2..];
    let _: Result<(), String> = match args[1].as_str() {
        "multiuser" => keep_args(rest, init_node(multiuser())),
        "appminput" => keep_args(rest, init_node(appminput())),
        "endpt" => keep_args(rest, init_node(option_endpoints() | multiuser())),
        "post" => keep_args(rest, init_node(post_demo())),
        "collectback" => keep_args(rest, init_node(collect_back_demo())),
        "collect" => keep_args(rest, init_node(collect_demo())),
        "combos" => keep_args(rest, init_node(combos())),
        "auction" => keep_args(rest, init_node(auction())),
        "collectout" => keep_args(rest, init_node(collect_output())),
        other => panic!("unknown program {other}"),
    };
}
