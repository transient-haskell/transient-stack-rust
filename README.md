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

## A program, and another one next to it

A program of the README of Transient, translated (`transient-core/examples/stream.rs`). It works in the servers, and the last
line puts it next to another one with the operator of alternatives (`<|>` in Haskell, `|` here).

**A stream from every node of the cluster**: when `fire` is entered in the console, each known node sends ten "hello world"
and this one prints them as they arrive.

```haskell
distribStream= do
      local $ option "fire" "fire"
      r <- clustered . local . choose $ repeat "hello world"
      localIO $ print r

main= keep $ initNode $ inputNodes <|> distribStream
```

```rust
fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(option("fire", "fire"));
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local_io(move || println!("{r}"))
    }
}

fn main() {
    let _: Result<(), String> = keep(init_node(input_nodes() | distrib_stream()));
}
```

```bash
cargo run --offline --example stream -- --start localhost:8000
cargo run --offline --example stream -- --start localhost:8001 --add localhost:8000 n    # another node: type fire here
```

`inputNodes` lets the console add nodes (`add <host> <port> <y|n>`); `fire` is the other alternative. Each one waits for its own
line and they do not disturb each other. The original streams "hello world" without end (`repeat`); the example sends ten.

The other program of that README, `webFib`, is written with the widgets of Axiom, which run in the browser; it is translated in
`axiom/examples/webfib` (see "Axiom"). Both programs together are, there too, the same one in the server and in the browser:

```haskell
main= keep . initNode $ inputNodes <|> webFib <|> distribStream
```

```rust
pub fn main_app() -> Cloud<()> {
    on_server(input_nodes()) | web_fib() | on_server(distrib_stream())     // the console is only in the server
}
// the server:  keep(init_node(main_app()))        the browser:  run(init_browser_app(main_app()))
```

* `Cloud<A>` is a computation that can go on in another node. What a `local` step gives is written to the log, so a node
  that dies can be restarted and the computation goes on from where it was (`job`, `collectc`, `endpoint`).
* The command line works as in Haskell: `--start localhost:8000`, `--start localhost/8000` and `-p start/localhost/8000`
  start a node. Each `option` looks for its own `--name` in the command line when it is executed, so the options can be in any
  order (see the documentation of `console.rs`).

## Crates

| Crate | |
|---|---|
| `transient-loggable` | The format of the log (`Loggable`): what each value looks like as text, compatible with the Haskell nodes. |
| `axiom` | The widgets that run in the browser (`GHCJS.HPlay.View`, `Cell`, and Perch, the builder of DOM): they are drawn by Rust compiled to wasm and compose with the same operators. |
| `transient-core` | Threads and continuations, state, backtracking, indeterminism, the log and the applicative, the distributed layer (closures, endpoints, `run_at`, jobs, `collectc`, nodes over TCP, optionally under TLS), HTTP/REST with `minput`, the console and the cache of the closures. |

## Axiom: widgets in the browser

`axiom` is a port of `GHCJS.HPlay.View` and `Cell`: widgets that draw HTML and read the page, and that compose with the operators
of Transient (`|`, `lift2`, `at_end_again`, `and_then`...). They run in the browser, compiled to `wasm32-unknown-unknown`.

```rust
fn page() -> Trans<()> {
    tdo! {
        // a text box and a button: the button makes the box be read
        let name = render(input_string(Some("world")).within(div).at_end_again(input_submit("greet".to_string()).fire(BrowserEvent::OnClick)));
        render(raw_html(p(format!("hello {name}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
```

The core runs in the browser with a cooperative scheduler (`sched.rs`): there are no threads there, so a task is a callback of
the event loop, and `sleep`/`threads n` work as they do with threads. `axiom/examples` has the scenarios of the Haskell tests for
wasm (`axiom/tests/wasm`), and `axiom/browser/all.sh` runs all of them in Chromium (playwright):

```bash
rustup target add wasm32-unknown-unknown        # or the rust-std of that target
cargo install wasm-bindgen-cli --version 0.2.130
WASM_BINDGEN=wasm-bindgen axiom/browser/all.sh   # PASS/FAIL for each scenario
```

The browser calls the server through a WebSocket (`at_remote`, `run_at`): the server accepts them on the port where it serves the
page, and the messages of the nodes go in text frames. The program is the same in both (`on_browser` / `on_server` choose the part):
`axiom/examples/remote`, `area2` and `webfib` are a server (native) and a browser (wasm) that run one source. In `webfib` the server
computes the Fibonacci numbers one per second and sends each one to the page, as the program of the README of Transient does.

```rust
// axiom/examples/remote/app.rs
pub fn app() -> Cloud<()> {
    on_browser(cdo! {
        let r = at_remote(cdo! {
            local_io(|| println!("SERVER: request received"));
            local_io(|| "hello from the server".to_string())
        });
        local(render(raw_html(p(format!("BROWSER: {r}")))))
    })
}
// the server:  keep(init_node(app()))          the browser:  run(init_browser_app(app()))
```

## All the examples in one program

`axiom/examples/master` is a single page and a single server that run, together, the examples of this repository: a call to the
server (`hello`), the forms and links of `widgets`, the `chat`, the server that measures a text (`area`), the Fibonacci numbers that
the server sends one per second (`fib`), and in the server's console the stream from every node (`fire`), the order of the
durable example and the questions of `hello_web`.

```rust
// axiom/examples/master/app.rs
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

Each example is a function in a file of its own that returns a `Cloud<()>` and knows nothing about the others. The page and the
server are the lines above: to add a functionality, write its function and add one line (`| my_feature()`). No other example is
edited, and none is disturbed by it. The same file is compiled to the server (native) and to the browser (wasm); the part that is
for only one of them is marked with `on_server` and `on_browser`.

```bash
axiom/browser/remote.sh master master      # builds both, serves the page, and a browser (Chromium) uses every functionality in the same page
```

## Secure communications (TLS)

`transient-core` has the feature `tls` (off by default; it brings `rustls` with `ring`), the port of `Transient.TLS`:

```rust
init_tls("cert.pem", "key.pem")      // before `init_node`: the certificate and the key of this node
```

From then on every connection to another node is encrypted, and the node also accepts `https` and `wss` from the browsers: the
first byte of a connection (`0x16`, the start of a TLS handshake) tells it from a plain one, and the same port serves both.
`init_tls_default()` takes `cert.pem` and `key.pem` of the current directory (`initTLS`). A certificate for testing:

```bash
openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 365 -subj "/CN=localhost" \
        -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" -addext "basicConstraints=critical,CA:FALSE"
```

Like the Haskell version, `init_tls` encrypts and does not verify who is at the other end: it stops whoever listens to the network,
not whoever impersonates a node. `init_tls_verified(cert, key, trusted)` also checks that the certificate of the node that is called
is signed by one of those of the PEM file `trusted` (a self-signed certificate is its own authority, if it is not marked as a
certificate authority) and is valid for the host that is called.

The code is in `stream.rs` (a `Stream` is a TCP socket or a TLS one, and the network code does not know which) and `tls.rs`.

## Build and test

Rust 1.85 or newer. No system libraries.

```bash
cargo build --examples     # the tests of several processes run the examples
cargo test --workspace     # about two minutes: some tests start, kill and restart nodes
cargo test --workspace --features tls   # and the secure communications (`tests/tls.rs`: needs the command `openssl` and `curl`)
```

The distributed tests of the Haskell suite (`AssertTests.hs`) are in `tests/distributed.rs` and `tests/cleanup.rs`, with the names of
the Haskell ones in their documentation, each one in four nodes of the same process. They check also that, when a computation ends,
nothing hangs from the thread where the calls started (the endpoints of the calls are cleaned), and that a `collect` that has
enough results stops the called node, also through a chain of calls (`FinishInRemote`, in `distributed.rs`). The map-reduce of
`checkMapReduce` is not ported.

The tests that start processes use ports that the operating system gives. Do not kill `cargo test` in the middle (a
`timeout`, for example): the nodes it started keep running.

## Examples

Each one is in `transient-core/examples`.

| | |
|---|---|
| `stream` | `distribStream` composed with `inputNodes`, in several nodes. |
| `axiom/examples/widgets` | `axiom/tests/widgets.hs` as it is: a person, radio buttons, check boxes, a select and a link, drawn by Rust compiled to wasm (see Axiom). |
| `hello_web` | Two chained `minput` (name and surnames) and a page that follows the responses. |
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

* The formulas of the spreadsheet cells of Axiom (`scell`, `calc`, `gcell`): they need the server to keep the state of the cells
  for all the nodes (`setCloudState`).
* `editW` (the editor of the page) of Axiom.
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
* TLS: only versions 1.3 and 1.2 (the original offers 1.0 to 1.2 with SHA-1 and CBC suites); with TLS on, a node that speaks
  without encryption is refused (the original accepts it); and `init_tls_verified` verifies the certificate of the node that is called.
* The cleanup of the endpoints of a call, in the called node and in the caller, and the order to stop what the called node was
  producing when the caller has no use for it any more, are those of the Haskell version (`notifyCallingNode`, `notifyCalledNode`).

## License

The same as Transient (MIT).
