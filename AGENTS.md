# AGENTS.md — Writing programs with `transient-stack-rust`

Guide for LLMs that write programs with this library. It says how the model works, what to do and not to do when
generating code, and where to look for each topic. Do not invent APIs: use only what appears here, in the README, in the
examples (`transient-core/examples`, `axiom/examples`) and in the tests (`transient-core/tests`). When unsure of a
signature, read the example or test that uses it.

## 1. Where to look

| Topic | Read |
| :--- | :--- |
| Operators, `lift2`, `and_then` / `tdo!`, futures | [README.md](README.md) *Core Philosophy* |
| Durable computations, `job()`, changing a program, replay, debugging with the log | [README.md](README.md) *Durable Computations*; `examples/durable.rs`; tests `jobs.rs`, `restart.rs`, `log.rs`, `replay_remote.rs` |
| `on_finish`, exceptions, backtracking | [README.md](README.md) *Durable Computations & Resource Safety*; tests `cleanup.rs`, `exceptions.rs`, `state_react_back.rs` |
| Nodes, `run_at`, `clustered`, `wormhole`, `teleport` | [README.md](README.md) *Transparent Distribution*; examples `node_demo`, `stream`; tests `run_at.rs`, `distributed.rs`, `two_nodes.rs`, `connect.rs` |
| Console (`option`, `input`) | [README.md](README.md) *Console as a Composable Feature*; example `console` |
| Web endpoints (`minput`) | [README.md](README.md) *Web Console*; examples `hello_web`, `web_demo`; tests `web.rs`, `websocket.rs` |
| Browser code (WASM, widgets) | [README.md](README.md) *Isomorphic by Default*; `axiom/examples` (`widgets`, `chat`, `master`, `area`, `webfib`) |
| Adding features to a node | [README.md](README.md) *Adding Features*; `axiom/examples/master/app.rs` |
| Parsing | tests `parse.rs`; section 6 below |
| Security, trust model, delivery guarantees | [README.md](README.md) *Status, Limits & Trust Model* |
| Objections and design reasons | [OBJECTIONS.md](OBJECTIONS.md) |
| Porting a Haskell program | [PORTING.md](PORTING.md) |
| Why the primitives take so few parameters | Paper [transient_paper_final.md](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper_final.md): §4.2 (implicit computation context), §5.15 and Appendix B.11 (distributed execution) |

Build and run: Rust 1.85 or newer, `cargo build --examples`, `cargo test --workspace` (some tests start, kill and restart
nodes). Run one test with `cargo test -p transient-core --test <file> <name>`.

## 2. The model in brief

* A computation is a `Trans<A>` (local) or `Cloud<A>` (may run in other nodes). A value, a late result and a stream are
  all the same type: there is no `async fn`, no `.await`, no `Send + Sync + 'static` bounds to write.
* Computations are composed with operators (`+`, `*`, `|`, `lift2`, `clift2`) and chained with `and_then` or the blocks
  `tdo! { ... }` (for `Trans`) and `cdo! { ... }` (for `Cloud`).
* `local(t)` lifts a `Trans` into a `Cloud` step and writes its result to the log (the log is what makes a program
  durable and what is sent between nodes).
* A feature is a function that returns `Cloud<()>`. Several features are joined with `|` and none depends on another:

```rust
pub fn master() -> Cloud<()> {
    on_server(input_nodes())
        | on_server(stream::distrib_stream())
        | on_server(purchase::order())
        | hello::feature()
        | chat::feature()
}
```

* Entry point of a program: `init_node(app)` run with `keep_args(&args, ...)`, as in `examples/durable.rs`. Command line:
  `--start host:port` starts a node, `--go` runs the console option `go`, `--jobs exec` runs pending jobs.

### Rules for generating code

1. A new feature is a new function `fn feature() -> Cloud<()>` added with `| feature()`. Do not edit the other features
   and do not add shared state (`Arc<Mutex<_>>`, global channels, an `AppState`).
2. Use `and_then` when each result goes only to the next step (a function with a name can be passed as it is). Use the
   block when a value is used by several later steps: the steps are `Fn` closures that can run more than once, so with
   `and_then` the values that a nested closure uses have to be cloned by hand (rustc says "cannot move out of `x`, a
   captured variable in an `Fn` closure"). The block clones the values bound with `let` and those listed at the start in
   `[name, data]`.
3. Anything that must survive a restart or travel to another node is written as `local(...)` steps in a `cdo!`, and must
   implement `Loggable` (text form, crate `transient-loggable`).
4. Put `job()` after the step whose effect must not be repeated (a payment) and before the steps that are expensive or
   slow. A restarted process replays the log up to the last `job()`.
5. Do not write the distribution in the formula: where a term runs is a property of the term (`run_at(node, term)`), not
   of the formula that combines it (section 3.4).
6. Absence and caught exceptions are normal flow (`empty()`, `|`, `continue`); do not model them as `Result` plumbing.
7. A blocking call (`std::thread::sleep`, a synchronous library) goes in `lift_io`/`async_` after `abduce()`, not in code that
   runs on a Tokio worker.

## 3. Semantics where the model is most often got wrong

### 3.1. No function coloring: `abduce()` and futures

```rust
fn slow(n: u64, ms: u64) -> Trans<u64> {
    tdo! {
        abduce();
        lift_io(move || { sleep(Duration::from_millis(ms)); n })
    }
}

let sum  = keep_all(slow(1, 30) + slow(2, 10) + slow(3, 20)); // [6], ~50 ms
let race = keep_all(slow(1, 30) | slow(2, 10));                // [2, 1]
```

A `Future` from another crate is one more term: `await_future(|| fut)` runs it on Tokio without a thread waiting for it,
and the rest of the computation goes on with its output. It composes like any other term
(`await_future(|| a()) + await_future(|| b())` runs both at once). A future that blocks inside (a synchronous call in an
`async` block) holds a Tokio worker; such calls go in `async_`.

### 3.2. Chaining: `and_then` or `tdo!` / `cdo!`

`and_then` is `bind` as a method (`Trans::and_then`, `Cloud::and_then`, which calls `cbind`); `tdo!` / `cdo!` expand to the
same chain. They are interchangeable.

```rust
fn read_order() -> Trans<i64>           { lift(|| 42) }
fn charge(amount: i64) -> Trans<String> { lift(move || format!("charged {amount}")) }
fn receipt(s: String) -> Trans<usize>   { once(s.len()) }

let a = read_order().and_then(charge).and_then(receipt);   // result: Some(10)
let b = tdo! { let amount = read_order(); let s = charge(amount); receipt(s) };   // the same
```

### 3.3. `|` is a merge, not a "wait for both"

`a | b` runs both computations and produces a single stream with the results of both, **in the order they arrive**. If
`a` produces `[1, 2, 3]` and `b` produces `[10, 20]`, `a | b` produces a stream of 5 values, not a pair. (In one thread
it is an if-then-else: see section 6.)

### 3.4. `lift2` / binary operators are neither zip nor cartesian product

`lift2(f, a, b)` — and therefore `+`, `*`, `max`, `clift2`, and any user-defined binary operator — starts both terms at
once and applies `f` **every time either term produces a result, using the latest result of the other**. Nothing is
produced until both have given at least one value.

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

It is the semantics of a spreadsheet cell: the formula recalculates when any input changes, using the current value of the
others. The order of the results over streams depends on the order in which the terms produce them, so it is not
deterministic across runs. With one result per term it is.

The formula does not know where its terms run:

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

To change the architecture, change the definition of a term (`run_at(a, ...)` for `abduce()`, a node for another one), not
the formula. A map-reduce, a quorum of answers or a distributed query are written this way.

### 3.5. `abduce()` and `teleport()` take no arguments

They do not receive the destination or the payload. They make **the rest of the computation** go on in another thread
(`abduce`) or in another node (`teleport`, across the active `wormhole`). Between nodes the continuation is **not**
serialized: the program is in every node, and only the values computed since the previous hop are sent (the new part of
the log). What the other node already has in its execution stack is not sent again.

`run_at(node, f)` is equivalent to:

```rust
wormhole(node, cdo! {
    teleport();
    let x = f();
    teleport();
    x
})
```

`wormhole(node, computation)` opens a persistent channel to `node` and runs `computation` in that context. Each
`teleport()` inside takes the execution to the other end of the most recently opened wormhole. `clustered(c)` runs `c` on
every known node and merges the results as a stream:

```rust
fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(option("fire", "fire"));
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local(lift(move || println!("{r}")))
    }
}
```

### 3.6. Durable programs: `job()`

A `job()` call is a checkpoint. If the process dies, the restarted process replays the log up to the last `job()` and
goes on from there without repeating the steps before it. No external database.

```rust
pub fn order() -> Cloud<()> {
    cdo! {
        run_jobs();
        local(option("go", "place an order"));
        let charged = local(lift(|| { println!("1. card charged"); 42i64 }));
        job();                                        // checkpoint
        local(lift(|| { println!("2. shipping"); 0i64 }));
        local(lift(move || println!("3. done: {charged} charged exactly once")))
    }
}
```

Changing a program that has jobs in flight: the steps are the contract (README *Changing the program*). Between nodes of
a cluster the delivery is at least once: a `job` stays until the called node answers, and is launched again if the link
fails or the node restarts; `idempotent()` before the `job` makes the called node drop the repetition.

### 3.7. `on_finish`: cleanup

`on_finish` registers a cleanup action that runs when the computation that owns the resource ends: by success, failure,
backtracking or node restart. It counts the threads using the resource and releases it when the last one finishes. Use it
for resources, not `on_exception`. Handlers (`on_exception`, `on_undo`, `on_finish`) are inherited by child threads;
`on_exception` handlers run in reverse order of definition, and `continue` resumes the execution after the handler's
scope, not at the failure point. See `tests/cleanup.rs` and `tests/exceptions.rs`.

### 3.8. `on_all`: instrumentation of a durable program

A `local` step writes its result to the log; on replay, the steps that are in the log are read from it instead of run
again. `on_all` is the opposite: it does **not** touch the log, but it **runs in every replay**. Interleave `on_all` steps
between `local` steps to print or check whatever you want at any point, without changing the log:

```rust
cdo! {
    let a = local(lift(|| 1i64));
    on_all(lift(move || println!("DEBUG: a = {a}")));   // runs in every replay, the log is untouched
    let b = local(lift(|| 2i64));
    on_all(lift(move || println!("DEBUG: b = {b}")));
    conce(a + b)
}
```

It works for any `cdo!` program, on one node or on many: the log of the node that ran it has the whole path, including
the segments that ran on other nodes (a `run_at` leaves the remote result, `u/10/`, in the caller's log), so a replay does
not need the other nodes (`tests/replay_remote.rs`). Without remote steps: `get_log()` to read the log,
`set_parse_string(&log)` in a new context to replay it (`cloud_replays_like_trans` in `tests/log.rs`). With
`run_at`/`teleport`: replay through the closures of the local node (`get_closure_log_from`, sent to closure 0, as
`--replay` does); a flat string with `set_parse_string` does not cross a `run_at`. To debug a failure, replay the log; do
not guess the failing input. `on_all_deep` makes a normal function run its body again on replay, for effects that must be
applied again.

## 4. Limits to keep in mind when writing code

* The nodes of a cluster trust each other (shared cookie, optionally TLS). There is no client certificate authentication
  and no permission system on the continuation points. Do not write programs for an open network.
* Delivery between nodes is at least once (section 3.6).
* Service discovery, NAT traversal and consensus are not included: write them on top.
* For a stateless proxy or a pure I/O fan-out, use Tokio/hyper directly.

## 5. Crates in this workspace

| Crate | Role |
| :--- | :--- |
| `transient-loggable` | Text form of the values that are stored and sent (`Loggable`). |
| `transient-core` | Threads, continuations, state, backtracking, indeterminism, operators, distributed layer (`run_at`, `clustered`, `wormhole`, `teleport`, jobs, `collectc`, TCP nodes, optional TLS), HTTP/REST with `minput`, console, stored state. |
| `axiom` | Widgets that run in the browser, drawn by Rust compiled to WASM, composing with the same operators. |

## 6. In one thread, `|` is an if-then-else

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
