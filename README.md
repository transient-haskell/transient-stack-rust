# transient-stack-rust

> **Reclaim the joy of programming with `transient-rs`: Express complex, distributed problems in seamless, understandable, high-level, cohesive code, so you spend less time being dependent on LLMs to stitch together async boilerplate, and more time building actual solutions being productive and in control, without selling your soul to the gods of AI.**


Composable computations that run in several threads and on several computer nodes, survive a restart, and run the same code on the server and in the browser.

With this library You can **prototype distributed and peer-to-peer systems quickly**: A node is a process that runs the program; it calls other nodes (`run_at`), asks all of them (`clustered`) and waits for the answers, and the same program runs in all of them. A network of cooperating nodes is a few lines, not a protocol.

> **Status.** A recent port of Transient, not yet mature for production. It is ready for **prototyping complex distributed systems and multi-user workflows** — and, of course, anything less complex — with code that stays at the level of the user requirements: the program reads like what it has to do. See *Status, Limits & Trust Model*.

---

## The 7 Pillars (TL;DR)

1. **No function coloring.** Same syntax for synchronous, asynchronous, streaming, and distributed code. A value, a late result, and a stream are all `Trans<A>`.
2. **Additive modularity.** Add features with `app() | feature()` — no shared `AppState`, no global channels, no interference.
3. **Backtracking & compensation.** Declarative rollbacks built into the computation graph, not scattered across error handlers.
4. **Structured error propagation.** Errors flow through the computation graph, not as uncontrolled panics.
5. **Automatic resource release.** `on_finish` guarantees cleanup across backtracking, failures, and node restarts.
6. **Durable computations.** Survive `kill -9` and resume from the last `job()` checkpoint. No external database, no manual state machine.
7. **Transparent distribution.** `abduce()` moves the continuation to another thread; `teleport()` makes the execution go on in another node, across a `wormhole`. Both take **no arguments**. Between nodes neither code nor the continuation travels: the program is already in every node, and `teleport()` sends only the values computed since the previous hop. What the other node already has in its execution stack is not sent again.

---

## The Core Philosophy: Formulas, Not Glue

### `|` is a merge, not a "wait for both"

`a | b` runs both computations and produces a single stream with the results of both, **in the order they arrive**.

```rust
let race = keep_all(slow(1, 30) | slow(2, 10)); // [2, 1]: results as they arrive
```

### Binary operators are live formulas, not zip

`lift2(f, a, b)` — and therefore `+`, `*`, `max`, `clift2`, and any user-defined binary operator — starts both terms at once and applies `f` **every time either term produces a result, using the latest result of the other**. Nothing is produced until both have given at least one value.

| Semantics | `a = [1,2,3]`, `b = [10,20]` | # results |
| :--- | :--- | :--- |
| `Iterator::zip` | `[11, 22]` (pairs by position, drops the rest) | `min(n,m)` |
| Cartesian product | `[11,21,12,22,13,23]` | `n*m` |
| **Transient `lift2`** | each value combined with the latest of the other | `n + m - 1` |

Trace for `a = 1,2,3` and `b = 10,20` arriving in the order `1, 10, 2, 20, 3`:

```
arrives 1  → b has no value yet → nothing emitted
arrives 10 → f(1, 10) = 11
arrives 2  → f(2, 10) = 12
arrives 20 → f(2, 20) = 22
arrives 3  → f(3, 20) = 23
```

This is the semantics of a spreadsheet cell: the formula recalculates when any input changes, using the current value of the others. Applied to terms that may live on other threads or other nodes, you get **live formulas over distributed data** — with no `select!`, no shared `Arc<Mutex<_>>`, no manual reconnection and no loops.

### The formula does not know where its terms run

```rust
fn stock(item: &'static str) -> Cloud<i64> {
    local(lift(move || if item == "bolts" { 40 } else { 2 }))
}

fn total(a: Node, b: Node) -> Cloud<i64> {
    clift2(|x: i64, y: i64| x + y,
           run_at(a, stock("bolts")),
           run_at(b, stock("nuts")))
}
```

To change the architecture, change the definition of a term (`run_at(a, ...)` for `abduce()`, a node for another one), **not the formula**. This is how a map-reduce, a quorum of answers, or a distributed query are written.

### A `Future` from another crate is one more term

`await_future(|| fut)` turns a future into a computation: it runs on Tokio, no thread waits for it, and the rest of the computation goes on with its output. It composes like any other term.

```rust
let total = keep_all(await_future(|| fetch_price("a")) + await_future(|| fetch_price("b")));  // both at once
```

A future that blocks inside (a synchronous call in an `async` block) holds a Tokio worker; such calls go in `async_`.

### Chaining steps: `and_then` or `tdo!` / `cdo!`

A step that needs the result of the previous one can be written as a method, the way `Option::and_then` is, or with the `tdo!` (for `Trans`) / `cdo!` (for `Cloud`) block. Both are the same chain: the block expands to `bind` / `cbind`, and `and_then` is `bind` as a method (also on `Cloud`).

```rust
fn read_order() -> Trans<i64>           { lift(|| 42) }
fn charge(amount: i64) -> Trans<String> { lift(move || format!("charged {amount}")) }
fn receipt(s: String) -> Trans<usize>   { once(s.len()) }

// each step is a function that takes the previous result: no names in between
let a = read_order().and_then(charge).and_then(receipt);

// the same with the block
let b = tdo! {
    let amount = read_order();
    let s = charge(amount);
    receipt(s)
};
```

Use `and_then` for short pipelines where each result goes only to the next step. Use the block when a value is used in several later steps: the steps are `Fn` closures that may run more than once, so with `and_then` you clone by hand what a nested closure needs, and the block does it for you.

---

## Durable Computations & Resource Safety

### Survive `kill -9` with `job()`

What each `local` step returns is remembered on disk. If the process dies, a restarted one goes on from the last `job()` and does not execute the steps before it again.

```rust
pub fn order() -> Cloud<()> {
    cdo! {
        local(option("go", "place an order"));
        let charged = local(lift(|| {
            println!("1. card charged");
            42i64
        }));
        job();                                        // checkpoint
        local(lift(|| {
            println!("2. shipping (kill me now)");
            std::thread::sleep(Duration::from_secs(10));
            0i64
        }));
        local(lift(move || println!("3. done: {charged} charged exactly once")))
    }
}
```

```bash
cargo run --offline --example durable -- --start localhost:8000 --go   # prints 1 and 2: kill -9 now
cargo run --offline --example durable -- --start localhost:8000 --jobs exec  # prints 2 and 3: card not charged again
```

The same holds for computations that span several nodes: a node that is restarted goes on with what it was sending and opens its connections again, and the others wait for it.

### Changing the program: the steps are the contract

The id of every stored continuation point is a hash of the path of steps that leads to it: the kind and the order of the steps, not their code and not their values. That hash is the version fingerprint of the program, and it is implicit in the identifiers of the closures.

- **What can change freely:** everything inside a step. The body of a `lift`, the functions it calls, the algorithms, the libraries. The stored logs and the in-flight computations of other nodes still replay, because they only hold the values that the steps returned.
- **What cannot:** adding, removing or reordering steps (`local`, `logged`, `job`, `teleport`, `run_at`, `option`...). The ids of the closures change and the program says so: a node that receives a call from another node for a closure that does not exist prints `closure not found`, with the closure and the caller, and a replay reports that the program has changed its steps. A value whose type changed is reported as a parse error of the log.

It is the same decoupling as in web services. The API of a component is the contract, and its implementation can change as long as the contract holds; here the contract is the sequence of steps and what they exchange. In a distributed program the nodes can run different builds while they respect it, and a node that does not respect it is detected when the first message reaches it. The hash does not tell apart two steps of the same kind that swap places.

### Replaying an uncaught exception

A panic or an exception that nobody catches prints where it happened (`at`), the log, its hash and the chain of closures that led there. In a `Cloud` program (under `init_node`), it also stores the failing path as one more closure in `.tcachedata` and prints the command that runs it again:

```text
  replay: mkdir -p /tmp/replay && cp -r .tcachedata /tmp/replay/ && cd /tmp/replay && RUST_BACKTRACE=1 ./order --start localhost:8001 --replay x570626443-0
```

The command starts the same executable on a copy of the node's `.tcachedata`. The program replays the stored logs up to the step that failed, without executing again the ones that were logged, and runs that step for real, in this process, with the same values. That gives a native backtrace, and a debugger can stop there. Exceptions that a handler catches are part of the flow of the program and store nothing.

The replay ends with one of these messages:

| Message | Meaning |
| :--- | :--- |
| `replay: reproduced` | It failed again, with the same hash. |
| `replay: the program has changed its steps` | The executable is not a build with the same steps as the one that failed. |
| `replay: the step that failed has run again without failing` | The failure depended on something that the log does not keep: the time, random numbers, files, the network, a global variable, the order of events of other threads, or the arguments and the environment of the process. |

The command does not repeat the options of the program (a `--go` would place the order again); add the arguments that the program needs to start. Environment variables are not stored, because they can hold secrets.

### `on_finish`: RAII for distributed, backtracking code

`on_finish` registers a cleanup action that runs when the computation that owns the resource ends — by success, failure, backtracking, or node restart. It tracks how many threads are using the resource and releases it when the last one finishes. Plain `Drop` is not enough when the computation can migrate across nodes or backtrack; `on_finish` is.

### Debugging: the log is a replayable execution record

A `local` step writes its result to the log. When a program is replayed, the steps that are in the log are **read from it instead of run again**, and only the step that was in flight when the process died runs for real. A failure is reproducible and deterministic: you do not have to guess the input that caused it.

This holds for any program written with `cdo!`, whether it ran on one node or on many. The log of the node that ran it has the whole path, **including the segments that ran on other nodes**: a `run_at` leaves the remote result in the caller's log (`u/10/`), so replaying it in the caller reads that result and does not call the remote node again. **The remote node does not have to exist**: the replay needs the local node and nothing else, not the other node, its address, or its code.

Three ways to debug with it, from the least to the most invasive:

1. **Read the log.** `get_log()` gives the execution record: which step produced which value, in order. It tells you *what* happened.
2. **Run the step that failed again.** The step in flight is recorded as `e/` and runs again on replay. A `println!` inside it fires. For an uncaught exception, the command above (`--replay`) does exactly this.
3. **Interleave `on_all` steps.** `on_all` is a step that is *not* logged but **runs in every replay**. Put it between `local` steps to print or check whatever you want, at any point, without changing the log:

```rust
cdo! {
    let a = local(lift(|| 1i64));
    on_all(lift(move || println!("DEBUG: a = {a}")));   // runs in every replay, the log is untouched
    let b = local(lift(|| 2i64));
    on_all(lift(move || println!("DEBUG: b = {b}")));
    conce(a + b)
}
```

Run it, take the log (`1/2/`), start a new context with `set_parse_string(&log)` and run the same program: the two `local` steps do not run, the two `DEBUG` lines print, and the result is the same (`transient-core/tests/log.rs`, `cloud_replays_like_trans`, has this round trip).

When the program also calls other nodes, the path is the chain of closures of the local node: each one holds a fragment of the log, and the remote results are in them. For `a`, `run_at(b, ..)`, `m`, `run_at(b, ..)`, `z` the fragments of the caller are `e/"go"/1/e/`, `u/10/`, `u/100/e/` and `u/1000/`. Sent to closure 0 of a node that runs the same program (`get_closure_log_from` and the same message that `--replay` sends), they replay it: the result is the same, no body of a remote step runs, and only the steps after the last fragment run for real. The test `transient-core/tests/replay_remote.rs` does this on a node whose `b` is an address where nothing listens, and it passes; with the last remote fragment removed the replay needs `b` and the result never arrives. A flat concatenation of those fragments fed to `set_parse_string` does not replay across a `run_at`: go through the closures.

Because `on_all` is not logged it never changes the record, and because it runs in every replay you can add as much instrumentation as you need and reproduce the failure until you find the exact spot. `on_all_deep` is the variant that makes a normal function run its body again on replay, for effects that have to be applied again (a `set_data` that must stay set).

---

## Transparent Distribution

`abduce()` and `teleport()` are symmetric operations that take **no arguments**: they make the rest of the computation go on in another thread or in another node. In another thread it is the continuation itself that goes on. Between nodes nothing of the program travels: the program is in every node, and `teleport()` sends only the values computed since the previous hop (the new part of the log), with which the other node brings its own stack to the same point and goes on. For the current thread/node it is as if the computation disappeared — that is exactly what allows composing independent features with `|` and composing formulas whose terms run in different threads or nodes.

Why `abduce()`, `teleport()` and many other primitives need fewer parameters, or none, is explained in the paper [*Unifying Async, Distributed, Reactive, and Transactional Code Under Two Binary Operators and Four Primitives*](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper_final.md) ([PDF](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper%20(40).pdf)): the context travels implicitly with the computation ([§4.2](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper_final.md#42-implicit-computation-context-typemap)), and a remote node continues the stack of the caller instead of receiving parameters ([§5.15](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper_final.md#515-distributed-execution-and-stack-continuity), [Appendix B.11](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper_final.md#b11-distributed-execution-and-stack-continuity)).

`wormhole(node, computation)` opens a persistent channel to `node` and runs `computation` in that context. Inside, each `teleport()` takes the execution to the other end of the most recently opened wormhole. Stacks migrate incrementally, node by node, and every value produced by a thread on one side appears on the other side as the next element of a stream. Since only the new variables are serialized and transfered there is no additional overhead over any RCP protocol.

```rust
// run_at(node, f) is equivalent to:
wormhole(node, cdo! {
    teleport();
    let x = f();
    teleport();
    conce(x)
})
```

### A stream from every node of the cluster

```rust
fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(option("fire", "fire"));
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local(lift(move || println!("{r}")))
    }
}

fn main() {
    let _: Result<(), String> = keep(init_node(input_nodes() | distrib_stream()));
}
```

```bash
cargo run --offline --example stream -- --start localhost:8000
cargo run --offline --example stream -- --start localhost:8001 --add localhost:8000 n  # type fire here
```

---

## Isomorphic by Default: One Program for Server and Browser

`axiom` has the widgets that run in the browser (text boxes, buttons, links, selects, DOM builders), drawn by Rust compiled to `wasm32-unknown-unknown`. They compose with the same operators as the rest. A page that reads a name on the browser and computes Fibonacci numbers on the server — in a single function:

```rust
pub fn feature() -> Cloud<()> {
    on_browser(cdo! {
        local(render(wlink("go".to_string(), h1("hello fibonacci numbers"))));
        let r = at_remote(cdo! {
            let r = local(threads(1, choose(fibs(10))));
            local(lift(move || {
                println!("{r}");
                std::thread::sleep(Duration::from_secs(1));
            }));
            conce(r)
        });
        local(render(raw_html(h2(r))))
    })
}
```

The same `feature()` is the program for both targets. Each target needs a one-line `main`:

```rust
// server (native)
fn main() { let _: Result<(), String> = keep(init_node(fib::feature())); }

// browser (wasm)
#[wasm_bindgen(start)]
pub fn main() { run(init_browser_app(fib::feature())); }
```

---

## Adding Features: One Line Each

```rust
pub fn master() -> Cloud<()> {
    on_server(input_nodes())
        | on_server(stream::distrib_stream())
        | on_server(purchase::order())
        | on_server(questions::app())
        | hello::feature()
        | widgets::feature()
        | chat::feature()
        | area::feature()
        | fib::feature()
}
```

Each feature is a function in a file of its own that returns a `Cloud<()>` and knows nothing about the others. To add one, write its function and add a line (`| my_feature()`): no other file is edited, and none of the others is disturbed.

### Console as a Composable Feature

The console is not a separate system — it is just another computation that composes with `|` like everything else. `option()` waits for a command-line flag, `input()` waits for user input, and `input_nodes()` is the console that adds nodes to the cluster. They run alongside your features without interfering.

```rust
fn my_feature() -> Cloud<()> {
    cdo! {
        // This option waits for --start in the command line
        local(option("start", "start the node"));
        
        // This input waits for the user to type something
        let value = local(input("Enter a value: "));
        
        local(lift(move || println!("You entered: {value}")));
    }
}

fn main() {
    // The console (input_nodes) runs alongside my_feature
    // They do not block each other
    let _: Result<(), String> = keep(init_node(input_nodes() | my_feature()));
}
```

Multiple features with console options can be combined, and each one reads its own flags from the command line in any order:

```rust
pub fn master() -> Cloud<()> {
    on_server(input_nodes())           // console: add nodes with "add <host> <port>"
        | on_server(purchase::order()) // option "go" waits for --go
        | on_server(questions::app())  // minput endpoints
        | fib::feature()               // browser widgets
}
```

Each `option` looks for its own `--name` in the command line when it is executed, so the options can be in any order. The console and your features run concurrently, and they do not disturb each other.

### Web Console: `minput` Endpoints in a Generic Browser Client

`minput` turns a point of the computation into an HTTP endpoint: the response says what to call next (`req.requrl`, with a `$string` where the value goes), so a client does not need to know the program. The node serves `./static/index.html` of its working directory when it is called without a path, and the Transient stack has a generic client for that (`static/` of `transient-stack`: `index.html` and `handlers.js`). Run the node from a directory with it and open `http://<host>:<port>/` in the browser:

```bash
cargo run --example hello_web -- --start localhost:8080
```

The page starts at the endpoint `start` (`GET /start/S0/u`), shows each message, asks for the values and follows the links. That name is written in the generic client, not required by the node: the program needs a `minput` called `start` for this client to find where to begin. To list what other users or sessions have available, publish the endpoints under a key with `publish` and send them to the client with `published`, as `web_demo` does:

```rust
minput::<(), _>("guessgame", "play guessgame") | published("lock");   // shows the endpoints published under "lock"
let guess = publish(true, "lock", minput::<i64, _>("enterguess", "guess the number"));  // and makes this one discoverable
```

The node serves the page and nothing more: it does not list the `minput`s by itself, the program decides what to publish. The same endpoints can be called from any HTTP client, without the page.

> **Do not confuse it with the isomorphic option** (see [Isomorphic by Default](#isomorphic-by-default-one-program-for-server-and-browser)). Here the browser is only a generic client of REST endpoints: no Transient code runs in it. In the isomorphic option, `axiom` compiles Rust to wasm and runs Transient nodes in the browser itself, with UI widgets (text boxes, buttons, links, selects, DOM builders) composed with the same operators.

---

## When NOT to Use This


- You need the absolute maximum throughput on a stateless HTTP proxy or a pure I/O fan-out. Use Tokio / hyper directly.
- Your system is 100% stateless and has no need for resumption after a crash.
- Your team refuses to use `tdo!` / `cdo!` macros and insists on the explicit verbosity of `Future`s.
- You need delivery guarantees across untrusted nodes. Delivery is at least once between the nodes of a cluster, and `idempotent` avoids the repetition where the called node has a job (see *Delivery*), but the cluster trusts every node that holds the cookie.

Skeptical? See [Objections and Answers](OBJECTIONS.md).


---

## Quick Start & Examples

Rust 1.85 or newer. No system libraries.

```bash
cargo build --examples      # the tests of several processes run the examples
cargo test --workspace      # a few minutes: some tests start, kill and restart nodes
cargo test --workspace --features tls  # and secure communications
```

| Example | What it shows |
| :--- | :--- |
| `parallel_terms` | Operators over computations in parallel: `+`, `|`, `lift2`. |
| `stream` | A stream from every node of the cluster; the console adds nodes with `input_nodes()`. |
| `durable` | A computation that survives `kill -9`. |
| `hello_web` | Two chained `minput` (name and surnames) and a page that follows the responses. |
| `web_demo` | Several `minput` programs: sessions, an applicative of inputs, a POST body, `collectc`. |
| `node_demo` | Programs of several nodes: calls, jobs, endpoints, ping. |
| `console` | The console: `option`, `input`, and how they compose with other features. |
| `axiom/examples/widgets` | A person, radio buttons, check boxes, a select and a link, drawn by Rust compiled to wasm. |

---

## Benchmarks

See answer [1.12] in [Objections and Answers](OBJECTIONS.md).

---

## Status, Limits & Trust Model

A recent port, not yet mature for production: it has the tests of this repository (265, some with processes that are killed and restarted) and no experience of deployment. Where it already pays off is prototyping: complex distributed systems and multi-user workflows, and anything simpler, written at the level of the requirements instead of the plumbing. Before betting a production project on it, try it with your own case.

**Trust.** What travels between nodes is not code: the program is in every node, and a message only says "go on at this point with these values". Even so, a node that can send messages can make another one run its own program with values of its choice, so the nodes of a cluster must trust each other:

- Connections are accepted with a shared secret, the cookie of the cluster (`--cookie`; the default, `cookie1`, is public: change it).
- With `init_tls` the traffic is encrypted; with `init_tls_verified` the caller also checks the certificate of the node that it calls. Neither of them checks who is calling.
- With `init_tls_mutual` both ends are checked (see below).
- The points where a node continues have no permissions of their own: whoever gets into the cluster can address any of them, unless the program checks who is calling (`get_peer`). It is made for a cluster of your own or a permissioned one, not for an open network.

**Mutual TLS** (feature `tls`) is an optional layer: without it nothing changes.

```rust
tdo! {
    init_tls_mutual("node-cert.pem", "node-key.pem", "ca.pem");
    init_node(app())
}
```

A node that connects has to use TLS, show a certificate signed by the authority in `ca.pem`, prove that it has its key, say a host name that is in that certificate, and know the cookie. Nothing is served in plain: browsers use `https` and `wss`, and need no certificate. All the nodes of a cluster have to switch at the same time. The identity of a node is its host name, so two nodes in the same host can not be told apart.

The authority is your own, not a public one: nobody gets a certificate unless you sign it. With a public authority in `ca.pem`, anybody could get one.

```bash
# once: the authority of the cluster. Keep ca-key.pem out of the nodes; ca.pem goes to every node
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca-key.pem -out ca.pem -days 3650 -subj "/CN=cluster"

# for each host
openssl req -newkey rsa:2048 -nodes -keyout node-key.pem -out node.csr -subj "/CN=host1"
openssl x509 -req -in node.csr -CA ca.pem -CAkey ca-key.pem -CAcreateserial -days 365 -out node-cert.pem \
        -extfile <(printf "subjectAltName=DNS:host1\nbasicConstraints=CA:FALSE\n")
```

To add a node, sign its certificate; the others do not change. There are no revocation lists: to be able to expel a node, make `ca.pem` the list of the self-signed certificates of the nodes instead of one authority, remove the one of that node and restart the others.

The program decides what each node can ask for:

```rust
let peer = local(get_peer());   // the host that the certificate of the caller proves
if peer == "admin.example.com" { shutdown() } else { cempty() }
```

**Delivery.** Writing a call in a socket is not delivering it, so a `job` that sends a call to another node is not closed until that node answers: it stays, marked as sent to it. If the link fails before the answer, or this node is stopped, the job is launched again when the connection is established again (`Ping`) or the node restarts. If the send itself fails, the record holds the node that it waits for (`ConnectionError`) and the job is launched when that node recovers. So a failed connection does not lose the message. Delivery between nodes is at least once: if what is lost is the answer, the call is executed again. What is left is recovery after a crash, which the checkpoints cover. A `job_task` that was interrupted is executed again from its start, so what it does must tolerate it: make idempotent the effects that must not be repeated (a payment).

To avoid the repetition, `idempotent()` before the `job` gives each call its own session, the same one when the job sends it again, and a called node that already has the call (running, or under a job that will resume it) drops the repetition. The called node must have a job for that: without it, a call that it had not stored is executed again.

**Changing the program.** A point where a node continues is named after its position in the program, so the names work as an implicit version of the interface between nodes (see [Changing the program](#changing-the-program-the-steps-are-the-contract)). If the steps change while there are computations in flight, a message for a point that no longer exists is not delivered, and the node that receives it prints `closure not found`. There is no migration of the computations in flight: let them end before updating, or keep the old program running until they end.

**Not provided.** Discovery and membership of nodes (they are added by hand, with the console command `add` or `add_nodes`), reaching nodes behind NAT, and any agreement between nodes (consensus): a protocol of that kind is written on top.

---

## Crates in This Workspace

| Crate | Role |
| :--- | :--- |
| `transient-loggable` | The text form of the values that are stored and sent (`Loggable`). |
| `transient-core` | Threads and continuations, state, backtracking, indeterminism, the operators over computations, the distributed layer (`run_at`, `clustered`, `wormhole`, `teleport`, jobs, `collectc`, nodes over TCP, optionally under TLS), HTTP/REST with `minput`, the console and the stored state of the computations. |
| `axiom` | The widgets that run in the browser, the cells and the builder of DOM: they are drawn by Rust compiled to wasm and compose with the same operators. |

---

## In one thread, `|` is an if-then-else

`|` is a merge because of threads. `a | b` runs `a` first, in the same thread, and runs `b` only if `a` gives no
result in that thread: when `a` ends with `empty()`, or when it moves the rest of the computation to another thread
(`abduce()`, `async_`, a `minput` that waits for its request...). If `a` gives a result in the same thread, `b` does not
run at all. So in one thread, with `empty()` as "false", `|` is an if-then-else:

```rust
keep_all(once(1) | once(2));                    // [1]: `b` does not run
keep_all(empty::<i32>() | once(2));             // [2]: the "else"
keep_all(tdo! { abduce(); once(1) } | once(2)); // [2, 1]: `a` went to another thread, both run
```

A computation that gives `empty()` when it does not apply is a condition: `a | b` reads "`a`, or else `b`".

To run both terms in one thread, in sequence, there is `branch()`: it is `abduce()` without a new thread. The rest of the
computation runs right there, and when it ends the alternative runs, in the same thread:

```rust
keep_all(tdo! { branch(); once(1) } | once(2)); // [1, 2]: in sequence, in the same thread
```

Two uses of this:

* **Parsers.** Each alternative is a rule tried on the same text: `a | b` tries `a`, and if it fails, `b`. The parse
  primitives are atomic (one that fails does not advance), but a rule of several steps that fails in the middle leaves
  the text consumed: `try_` puts the position back so that the next alternative sees the text intact.
* **Processing options for one input, added without touching the previous ones.** Each option checks whether it
  applies and gives `empty()` if not. A new option is one more `| option()`; the others do not change. If each option
  is wrapped in `try_`, a new one that shares a prefix with an old one (`add all` and `add <n>`) needs no change in the
  old one either. The "else" (an option that always applies) goes last.

```rust
fn add() -> Trans<String> { try_(tdo! { symbol("add "); let n = int(); once(format!("added {n}")) }) }
fn del() -> Trans<String> { try_(tdo! { symbol("del "); let n = int(); once(format!("deleted {n}")) }) }
fn list() -> Trans<String> { try_(tdo! { symbol("list"); once("listed".to_string()) }) }
fn add_all() -> Trans<String> { try_(tdo! { symbol("add all"); once("added all".to_string()) }) } // added later
fn unknown() -> Trans<String> { tdo! { let s = parse_string(); once(format!("unknown: {s}")) } }

let commands = || add() | del() | list() | add_all() | unknown();
keep_all(with_parse_string("add 3", commands()));   // ["added 3"]
keep_all(with_parse_string("add all", commands())); // ["added all"]
keep_all(with_parse_string("foo", commands()));     // ["unknown: foo"]
```

Without `try_` in `add`, `"add all"` gives `["unknown: all"]`: `add` consumed `"add "`, failed at `int()`, and the
alternatives that follow saw only `"all"`.

## License

MIT.