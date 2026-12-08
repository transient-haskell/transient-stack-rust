# Objections and Answers

Opinions of skeptical programmers, translated to English and otherwise as they were written. Each objection is marked with a number in brackets and answered
below the opinion.

---

## 1. A C/C++ programmer who moved to Rust

> Look, I'm telling you this as someone who has spent years fighting with C and C++ and who moved to Rust precisely because he was fed up with memory bugs, leaks, and codebases that become unmaintainable after three years. The repo looks interesting as an idea and worrying in its execution and its philosophy. What attracts me is that it tackles a real problem head-on: the "async tax" and the amount of glue you have to write in Rust to do distributed or reactive things. The promise of composing things with | and with operators that behave like live formulas, without having to deal with select!, channels and Arc<Mutex<_>> everywhere, sounds good. And job() surviving a kill -9 without an external database is the kind of thing a systems person could be interested in for certain prototypes. That it tries to be isomorphic (the same code on the server and in the browser) is nice too. But then I look at how it's built and my hair stands on end. It is basically an interpreter of a monadic mini-language written on top of Rust. **[1.1]** Macros (cdo!, tdo!) that hide a continuation machine, **[1.2]** type erasure all over the place (dyn Any, maps keyed by TypeId), **[1.3]** downcasts that can panic, **[1.4]** thread-local state, **[1.5]** a scheduler of its own on top of Tokio… **[1.6]** It is the kind of abstraction we have seen a thousand times in C++ and that usually ends up being a trap. Today it gives you productivity; in two years whoever has to maintain it **[1.7]** (or whoever has to debug a weird distribution bug) **[1.8]** runs into a wall of indirection and magic. And Rust doesn't save you from that; on the contrary, the ownership model becomes almost irrelevant because almost everything goes through Arc and 'static. **[1.9]** About the AI part: I can read the README paragraph ("without selling your soul to the gods of AI") as irony, as you say. But the subtext still bothers me. I have been watching for a while how people use LLMs to generate the very glue this project tries to eliminate. The problem is not only "depending on AI"; it's that both Tokio glue and these giant monadic abstractions end up hiding the real cost of things. **[1.10]** In the end, software quality depends on someone understanding what is going on when something fails. And both "do it with AI" and "do it with this mega-abstraction" reduce that understanding. In short: as an experiment, or as a tool to quickly prototype certain distributed systems, it can make sense. As the foundation of something meant to live for years and be maintainable by normal humans, it scares me. It is the kind of project that attracts people who want to "reclaim the joy of programming" and then leave behind code nobody wants to touch. **[1.11]** And that, for someone who comes from C/C++ and moved to Rust looking for exactly the opposite, is a red flag.

A later comment (written by us, to sum up an objection that comes up often):

> And then there is the performance. Every step of a `tdo!` or `cdo!` goes through closures in an `Arc`, a stack of continuations and
> type erasure, and allocates. In plain Rust a step is a function call that the compiler inlines. Each step pays an overhead that
> straight code does not pay, and in a program with thousands of steps it adds up. **[1.12]**

### Answers

**[1.1] "An interpreter of a monadic mini-language written on top of Rust."** There is no instruction set and no interpreter loop
over an AST. A `Trans<A>` is a closure, and `bind` composes closures. The one piece that is data is the stack of pending continuations,
which `run_stack` runs in order. It plays the role that an executor plays when it polls the state machine of a `Future`. It is a library
of combinators, the same kind of thing as iterator adapters, the combinators of `futures` or `nom`. The difference from `async`/`await`
is that the continuation is a value that the library can move. `abduce` moves it to another thread, `teleport` to another node, and
`job` to disk. That is what pays for the features the opinion finds attractive: `|` as a formula, `job()` surviving `kill -9`, and the
same code in the browser.

**[1.2] "Macros that hide a continuation machine."** `tdo!` and `cdo!` expand to nested calls to `bind` and nothing else.
`a.and_then(f).and_then(g)` writes the same chain without a macro. `async`/`await` hides a bigger machine, and nobody calls it magic
because the compiler writes it. The real cost of the macros is the compiler errors: they point into the expansion. The usual one,
`cannot move out of 'x', a captured variable in an 'Fn' closure`, is fixed by adding `x` to the list at the start of the block
(`tdo! { [x] ... }`). The documentation says so; rustc does not.

**[1.3] "Type erasure everywhere: `dyn Any`, maps keyed by `TypeId`."** Two different things:

- The continuations are stored erased so that one stack can hold steps of different types. The erasure is internal. The public API is
  typed (`Trans<A>`, `Cloud<A>`), and `bind` only pushes a continuation that receives the type that the previous step produces.
- The state of a computation (`set_data`, `get_state`, `get_rstate`...) is a map from type to value that travels with it. This is
  deliberate. It works like `http::Extensions` or the resources of Bevy, and it is what lets a feature be added as
  `app() | feature()` without a shared `AppState` that every module has to know. A state that does not exist is a valid and
  informative result, not an error. The step gives no value, and the alternative runs:
  `get_rstate::<u16>() | once(8080)`. Deciding what absence means at each point is the job of the programmer, as with `Option`.

**[1.4] "Downcasts that can panic."** They are invariants of the engine, not checks of input. In `bind` the continuation receives what
the previous step produced, whose type is fixed by the signatures. In the state map the key is `TypeId::of::<T>()` and the value is
downcast to that same `T`. They can only fail if the engine has a bug, and user code cannot make them fail.

**[1.5] "Thread-local state."** The state of a program lives in `Ctx`, which is passed explicitly through every step and cloned when
the computation forks. It is not thread-local. There are three `thread_local!` in the crates, and none holds program state:

| Name | What it holds |
| :--- | :--- |
| `HELD` | The slot of the running task inside a `threads(n, ...)` scope, so that a `sleep` keeps its slot. |
| `PANIC_AT` | Where the last `panic!` of the thread happened. The panic hook writes it and the catch reads it, in the same thread. |
| `SOCKETS` | The open WebSockets, only in the browser, which has a single thread. |

**[1.6] "A scheduler of its own on top of Tokio."** There is none. `sched.rs` is an adapter of about a hundred lines. With the
`tokio-sched` feature, a task is a Tokio task, and blocking I/O uses the facility that Tokio provides for blocking code. Without the
feature, a task is an operating system thread. In the browser, it is a callback of the event loop. What Transient adds on top is the
tree of threads: who hangs from whom, so that a branch can be cancelled and a computation knows when everything it started has ended.
That is structured concurrency, not scheduling.

**[1.7] "The abstraction that ends up as a trap: in two years, a wall of indirection and magic."** The abstractions that became traps
in C++ grew with the application, and they leaked: using them required knowing how they were implemented. Here the abstraction is
fixed and small: two binary operators and four primitives
([paper](https://github.com/transient-haskell/transient-stack/blob/master/docs/transient_paper_final.md)). `transient-core`, with the
distributed layer, HTTP, the console and TLS, is about 9,400 lines. The application does not add indirection of its own: its code
stays at the level of the requirements.

The alternative is not "no abstraction". It is the glue: channels, `select!`, `Arc<Mutex<_>>`, retry state machines and persistence
by hand. That is also indirection, but it is spread through the application, written again in every project, and never tested as a
whole. What is fair is that this library is young and has few maintainers. The README says it is not yet mature for production.

**[1.8] "Debugging a strange distribution bug."** What the library gives today:

- An exception carries the line where it was thrown, even inside a `tdo!` block (`e.at()`). It also carries the state where it was
  first caught (`e.context()`): the log, and the chain of continuation points that led there, each one with the values logged on the
  way to it. `keep` prints both.
- `ps`, in the console, shows every thread, whether it is running, dead or waiting for an event, and the line where it was born.
- The log is the exact input that takes the program to a point with the same values. A fragment captured from a failing node can be
  replayed in a test (`send_to_closure`).
- The protocol between nodes is text, readable in a network capture. The stored continuation points are JSON files.

What is missing: the log is positional, so reading it requires the program at hand. A tool that annotates a log with the lines that
produced it is planned. A fingerprint of the program version in the stored state is also missing.

**[1.9] "Ownership becomes irrelevant: everything goes through `Arc` and `'static`."** That is the constraint of every
asynchronous runtime: `tokio::spawn` asks for `'static + Send` for the same reason. What crosses a thread, or a suspension point, has
to own its data. Inside each step the borrow checker works as usual. `Send` and `Sync` still check everything that is shared. There
is no `unsafe` except two blocks in the code that watches sockets. Memory safety and freedom from data races, the reason to move from
C++ to Rust, are kept. What is lost is borrowing across steps, and that is lost across an `.await` in a spawned task too.

**[1.10] "Abstractions that hide the real cost of things."** The costs here are few and explicit:

- `abduce` is a task.
- `logged` is an entry in the log.
- `teleport` sends the values computed since the previous hop, not the code and not the stack.
- `job` is a stored record.

`ps` shows what is alive at any moment. Understanding what happens when something fails starts with being able to read the program.
A program that reads like its requirement is easier to understand than the same logic spread through glue, whoever wrote the glue.

**[1.11] "Not maintainable for years by normal humans: code that nobody wants to touch."** What has to live for years is the
application. Here a new feature is added as an alternative or as an extra term, `app() | feature()`, without touching the code that
was already there. That is the property that keeps a code base maintainable as it grows. The library is one dependency, maintained
in one place, instead of a different glue in each application. What is fair is that this has not been proven yet in a system that
has lived for years in production.

**[1.12] "Every step pays an overhead."** It does, and it can be measured with `cargo run --release --example bench`. On a
development machine, a `tdo!` step costs about 53 ns and 4 allocations, against 0.2 ns for a step of straight code. A `cdo!` step also
writes its result to the log. Two things put that number in its place.

**A step can hold any amount of Rust.** A step is a closure: `lift(|| ...)` can call a whole function of plain Rust, with its loops,
borrows and inlining. The overhead is paid per step, not per line of code. The benchmark shows how it dilutes with the work that the
step does:

| Work done by the step | Overhead of `tdo!` |
| :--- | ---: |
| 10 ns | 526 % |
| 100 ns | 53 % |
| 1 µs | 5 % |
| 10 µs | 0.5 % |
| 100 µs | 0.05 % |

**Steps are needed only at the jumps.** A step is the place where something can happen between two pieces of code:

- a change of thread (`abduce`, `async_`, `wait_events`);
- an event that arrives later (`react`, `option`, `input`, `minput`);
- a hop to another node (`teleport`, `run_at`);
- a durable point (`job`, `local`, `logged`).

Everything between two jumps can be a single step of plain Rust. A hot loop does not go through `tdo!` or `cdo!`.

```rust
cdo! {
    [node]
    let order = minput::<Order, _>("order", "the order");  // jump: an event from the browser
    let total = local(once(price(&order)));                // plain Rust: any amount of work in one step
    job();                                                 // jump: durable point
    run_at(node, charge(total))                            // jump: another node
}
```

At the jumps the comparison is with the work that the jump replaces, and there the library is cheaper:

| Jump | `transient-rs` | Reference |
| :--- | ---: | ---: |
| A new thread, waited for until it ends | 72 µs (`keep_all(abduce >> lift)`) | 101 µs (`std::thread::spawn` + `join`) |
| One event of a stream, each in its own thread | 1.9 µs (`parallel`) | 86 µs (`std::thread::spawn` per event) |
| One event of a stream, in the same thread | 0.3 µs (`parallel` under `threads(0)`) | |

A hop to another node costs a round trip on the network, which is several orders of magnitude above 53 ns.
