# transient-stack-rust

A port of [Transient](https://github.com/transient-haskell/transient-stack) to Rust: composable computations that run in
several threads and several nodes, with a log that makes them restart-proof.

It is a port, not a binding. The Haskell library is the specification: each behaviour that the port copies was checked by
running the original (see [`original-vs-rust`](original-vs-rust/README.md)), and where the original has a bug it is said
there and the Rust code does the right thing.

## What it is

A computation is a `Trans<A>`, a value that gives zero or more results, possibly in other threads. They are composed with
the same operators as in Haskell:

| Haskell | Rust |
|---|---|
| `do` | `tdo!` (and `cdo!` for `Cloud`) |
| `<\|>` | `a \| b` |
| `empty` | `empty()` |
| `abduce` | `abduce()` |
| `<*>` / `liftA2` | `lift2`, `clift2` |
| `clustered` | `clustered` |

## Two programs and their composition

These are the two programs of the README of Transient, translated (`transient-core/examples/stream.rs`). Both do their work in the
server, and the third line composes them, with the operator that composes alternatives (`<|>` in Haskell, `|` here).

**A stream from every node of the cluster**: when `fire` is entered in the console, each known node sends ten "hello world"
and this one prints them as they arrive.

```haskell
distribStream= do
      local $ option "fire" "fire"
      r <- clustered . local . choose $ repeat "hello world"
      localIO $ print r
```

```rust
fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(option("fire", "fire"));
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local_io(move || println!("{r}"))
    }
}
```

**A link in a page, and the server streams the Fibonacci numbers**: the server computes one per second, prints it, and
sends it to the browser, which shows each one as it arrives (`threads(1, ..)` makes the numbers come out one at a time).

```haskell
webFib= onBrowser $ do
    local . render $ wlink () (h1 "hello fibonacci numbers")
    r <- atRemote $ do
                r <- local . threads 1 . choose $ take 10 fibs
                localIO $ print r
                localIO $ threadDelay 1000000
                return r
    local . render . rawHtml $ (h2 r)
```

```rust
fn web_fib() -> Cloud<()> {
    cdo! {
        minput::<(), _>("fib", "hello fibonacci numbers");
        let n = local(threads(1, choose(fibs(10))));
        local_io(move || {
            println!("{n}");
            thread::sleep(Duration::from_secs(1));
        });
        moutput(&json!({ "fib": n }))
    }
}
```

**Both together, and the nodes that you add**: every part waits for its own event (a line in the console, a click in the page) and
they do not disturb each other.

```haskell
main= keep . initNode $ inputNodes <|> webFib <|> distribStream
```

```rust
fn main() {
    let _: Result<(), String> = keep(init_node(input_nodes() | web_fib() | distrib_stream()));
}
```

```bash
cargo run --offline --example stream -- --start localhost:8000
# open http://localhost:8000/ and click the link; type  fire  in the console
cargo run --offline --example stream -- --start localhost:8001 --add localhost:8000 n    # another node: type fire here
```

In the original the page is built by the code that runs in the browser (`onBrowser`, `render`, `atRemote`; see Axiom). Here it
is plain HTML, in `transient-core/examples/stream/static/`, that calls the endpoint; what the server does is the same. The original
streams "hello world" without end (`repeat`); the example sends ten.

* `Cloud<A>` is a computation that can go on in another node. What a `local` step gives is written to the log, so a node
  that dies can be restarted and the computation goes on from where it was (`job`, `collectc`, `endpoint`).
* The command line works as in Haskell: `--start localhost:8000`, `--start localhost/8000` and `-p start/localhost/8000`
  start a node. Each `option` looks for its own `--name` in the command line when it is executed, so the options can be in any
  order (see the documentation of `console.rs`).

## Crates

| Crate | |
|---|---|
| `transient-loggable` | The format of the log (`Loggable`): what each value looks like as text, compatible with the Haskell nodes. |
| `transient-core` | Threads and continuations, state, backtracking, indeterminism, the log and the applicative, the distributed layer (closures, endpoints, `run_at`, jobs, `collectc`, nodes over TCP), HTTP/REST with `minput`, the console and the cache of the closures. |

## Build and test

Rust 1.85 or newer. No system libraries.

```bash
cargo build --examples     # the tests of several processes run the examples
cargo test --workspace     # about two minutes: some tests start, kill and restart nodes
```

The tests that start processes use ports that the operating system gives. Do not kill `cargo test` in the middle (a
`timeout`, for example): the nodes it started keep running.

## Examples

Each one is in `transient-core/examples`.

| | |
|---|---|
| `stream` | The two programs above and their composition. |
| `hello_web` | Two chained `minput` (name and surnames) and a page that follows the responses. |
| `widgets` | The widgets of `axiom/tests/widgets.hs` (a person, radio buttons, check boxes, a select and a link) as endpoints, and a page that draws them. |
| `web_demo` | Several `minput` programs: sessions, an applicative of inputs, a POST body, `collectc`. |
| `node_demo` | Programs of several nodes: calls, jobs, endpoints, ping. |
| `bench`, `parallel_terms`, `console` | Small measurements and the console. |

```bash
cd transient-core/examples/hello_web
cargo run --offline --example hello_web -- --start localhost:8080     # open http://localhost:8080/
```

The page of an example is `./static/index.html`; the examples with a page use the one of their own directory if the current
one has none.

## What is not ported

* TLS (nodes and HTTPS), WebSockets and the code that runs in the browser (Axiom). The Haskell side has them.
* `connect'` (exchange of the lists of nodes when a node is added), the node services, the REST `api` and `relay`.
* `config` and `clear` of `Job.hs`.
* The handlers of `SIGSEGV`, `SIGFPE`, `SIGILL` and `SIGABRT`; the ones of `SIGINT` and `SIGTERM` are ported.
* Threads are operating system threads, not the lightweight threads of GHC: a program that launches thousands of them hits the
  limits of the system.

## Differences with the original

* Tuples are JSON in the log (`[1,"a"]`); Haskell writes `1/a`. The HTTP path of an endpoint does use the Haskell form.
* A request with a `state` cookie that names a session that the node does not know is treated as if it had none; the original
  answers with an error.
* `favicon.ico` is served from `./static` (or is a 404); the original takes it as the name of a closure.
* Strings in the log are JSON; the original writes truncated Latin-1.

## License

The same as Transient (MIT).
