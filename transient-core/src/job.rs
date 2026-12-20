//! Jobs (`Transient.Move.Job`): durable checkpoints. A `job` stores the closure where it is; if the process dies, a
//! restarted node (told `jobs exec` in the console; `init_node` has already set up the jobs) resumes it by replaying the log of the
//! closures up to there.
//!
//! A job is closed (its record removed) by the next `job`, or when a call to another node is answered: from then on the
//! rest of the computation is in the other node, with its own jobs. Writing the call in the socket is not delivering it,
//! so until the answer arrives the job stays, marked as sent to that node (`await_answer`); if the link fails before, or
//! this node stops, the job is launched again (`connection_lost`, `recover_sent_jobs`). So the call is done "at least
//! once": if what is lost is the answer, it is executed again. To avoid it, `idempotent`. With a connection that is not
//! between nodes (a browser, HTTP) no answer is expected: the job is closed when the call has been sent without error
//! (`finish_job`). A `job_task` protects a whole computation: it is closed only when the computation completes.
//!
//! A `Ping` of a node says that it is alive, and launches the jobs that were waiting for it: the ones whose call failed
//! because that node or the link with it was down.
//!
//! `config` asks the user to confirm a value that is then part of the journal; the console command `jobs clear` removes the
//! jobs that wait for the known nodes (`clear_jobs`).

use super::*;
use node::{MyNode, Node};

/// The error of a failed connection (`ConnectionError`)
#[derive(Clone, Debug)]
pub struct ConnectionError {
    pub msg: String,
    pub node: Node,
}

/// A durable checkpoint (`job`)
pub fn job() -> Cloud<()> {
    job_with(false, None)
}

/// A durable checkpoint with the name of its closure (`job'`), so that it can be found from outside
pub fn job_named(name: &str) -> Cloud<()> {
    job_with(false, Some(name.to_string()))
}

/// A job that protects a whole computation: it is closed only when `x` completes, not when a call that `x` sends to
/// another node is sent. If the program is interrupted before, `x` is executed again from the start when it is
/// restarted (the calls that `x` did are done again: "at least once").
pub fn job_task<A: Loggable + Clone + Send + Sync + 'static>(x: Cloud<A>) -> Cloud<A> {
    cdo! {
        [x]
        job_with(true, None);
        let r = x;
        on_all(Trans::new(|ctx| {
            if let Some(j) = ctx.get::<Job>() {
                job_remove(ctx, &j);
            }
            Some(())
        }));
        conce(r)
    }
}

fn job_with(scoped: bool, name: Option<String>) -> Cloud<()> {
    local(sandbox_data::<PrevClos, _>(Trans::new(move |ctx| {
        // the next job checkpoint eliminates the previous one, to reflect the advance of the computation
        if let Some(prev) = ctx.get::<Job>() {
            job_remove(ctx, &prev);
        }
        or(endpoint(name.clone()), once(())).run(ctx)?;
        let this = ctx.get::<PrevClos>().expect("no job state").prev.clone();
        let node = ctx.get::<MyNode>().expect("job: use init_node").0.clone();
        let job = Job { closure: this, node, error: None, scoped, sent: None };
        let table = closures(ctx);
        // a job asks for the state to be saved when the program ends (`writeIORef save True`)
        save_on_exit();
        table.write_job(job.clone());
        // a job is a promise that the computation will finish even if the process dies: it is on disk before going on
        if table.flush_on_job() {
            table.flush();
        }
        ctx.set(job.clone());
        // a failure is recorded in the job; a connection error also says which node it is waiting for
        on_exception(move |e: SomeException| {
            let (job, table) = (job.clone(), table.clone());
            lift(move || {
                let updated = match e.cast::<ConnectionError>() {
                    Some(c) => Job { node: c.node, error: Some(format!("{e}")), ..job.clone() },
                    None => Job { error: Some(format!("{e}")), ..job.clone() },
                };
                table.update_job(updated);
            })
        })
        .run(ctx)
    })))
}

fn job_remove(ctx: &mut Ctx, job: &Job) {
    let table = closures(ctx);
    table.remove_job(&job.closure);
    ctx.del::<Job>();
    // the endpoint of the job keeps a listener that is not needed any more: while it is there the thread of the job is
    // never inactive, so the finish of the call that started it (see `notify_calling_node`) would not fire
    table.release(&job.closure);
}

/// A job is finished when a later job is executed. When the later job is in another node, the job is finished when that
/// node answers the call (`confirm_job`): writing it in the socket is not delivering it. Until then the job is marked as
/// sent to that node (`await_answer`); if the link fails, it is launched again (`connection_lost`). If sending fails, the
/// handler of `job` writes the job again, to be retried when the node recovers.
///
/// With a connection that is not between nodes (a browser, HTTP) no answer is expected: the job is finished when the call
/// has been sent without error (`finish_job`).
///
/// The jobs of a `job_task` are not finished by a sending: they are finished when the task is completed.
pub(crate) fn finish_job(ctx: &mut Ctx) {
    if let Some(j) = ctx.get::<Job>().filter(|j| !j.scoped) {
        job_remove(ctx, &j);
    }
}

/// Marks the job of this computation as sent to the node of the connection, from the closure `from`, before sending: the
/// answer can arrive at any moment after. False if the job is not one that waits for an answer.
pub(crate) fn await_answer(ctx: &mut Ctx, conn: &Connection, from: &str) -> bool {
    let between_nodes = matches!(*conn.kind.lock().unwrap(), None | Some(ConnKind::Net(_)));
    let node = conn.remote_node.lock().unwrap().clone();
    match (ctx.get::<Job>().filter(|j| !j.scoped), node) {
        (Some(j), Some(node)) if between_nodes => {
            closures(ctx).mark_sent(&j.closure, &node, from);
            true
        }
        _ => false,
    }
}

/// The call of a job has been sent: its endpoint is released, but the job stays until the answer arrives
pub(crate) fn release_sent_job(ctx: &mut Ctx) {
    if let Some(j) = ctx.get::<Job>() {
        closures(ctx).release(&j.closure);
        ctx.del::<Job>();
    }
}

/// The reader of a connection has ended. The calls sent to that node that have not been answered may be lost: their jobs
/// are left to be launched again. Nothing else may be writing to that node, so the connection is tried here: when it is
/// established, the `Ping` launches them. If it is not, they wait for the `Ping` of that node.
pub(crate) fn connection_lost(table: &Arc<Closures>, node: &Node, mut ctx: Ctx) {
    if !table.lost_jobs(node) {
        return;
    }
    let node = node.clone();
    crate::sched::spawn_after(std::time::Duration::ZERO, Box::new(move || {
        let reconnect = catcht(tdo! { let _c = mconnect(node.clone()); once(()) }, |_: ConnectionError| once(()));
        reconnect.run(&mut ctx);
    }));
}

/// Resumes the pending jobs of this node on startup, when the console gets `jobs exec` (`runJobs`): each job replays
/// the log of its closure, so the computation continues from where it was interrupted.
///
/// Only `init_node` and `init_node_def` call it, first thing, in every node: it is not public, so there is exactly one per node.
pub(crate) fn run_jobs() -> Cloud<()> {
    let jobs = cdo! {
        let _jobs = local(option("jobs", "manage jobs"));
        local(clear_jobs_option()) | exec_jobs()
    };
    // `replay` hangs from the same fork: it does not add a step to the program
    fork_cloud(jobs | run_replay())
}

fn exec_jobs() -> Cloud<()> {
    cdo! {
        let _exec = local(option1("exec", "execute jobs for this node"));
        local(start_jobs()) | local(comm_jobs()) | ping_nodes()
    }
}

/// The console command `jobs clear`
fn clear_jobs_option() -> Trans<()> {
    tdo! {
        let _clear = option1("clear", "remove jobs in this node");
        clear_jobs()
    }
}

/// Removes the jobs that wait for the nodes that this node knows (`clearJobs`)
pub fn clear_jobs() -> Trans<()> {
    Trans::new(|ctx| {
        let table = closures(ctx);
        let nodes = get_nodes().run(ctx)?;
        for node in nodes {
            for job in table.jobs_for(&node) {
                table.remove_job(&job.closure);
            }
        }
        println!("jobs removed");
        Some(())
    })
}

/// Asks the user to confirm a value that the program needs (`config`): `mx` is executed, its result is stored as a job named
/// `name` (the question is not asked again after a restart) and, if the answer is not yes, `mx` is executed again.
/// Like a command line option, the configuration is part of the program: it is recovered from the journal when it restarts.
pub fn config<A: Loggable + Clone + Send + Sync + 'static>(name: &str, mx: Cloud<A>) -> Cloud<A> {
    let name = name.to_string();
    cdo! {
        [name, mx]
        let _c = local(lift({ let name = name.clone(); move || println!("Configuring: {name}") }));
        let r = mx.clone();
        let _j = job_named(&name);
        let ok = local(input_default('Y', |c: &char| "YyNn".contains(*c), "ok with this configuration? (Y/n) "));
        if ok == 'Y' || ok == 'y' { conce(r) } else { config(&name, mx.clone()) }
    }
}

/// Runs again the path of an exception that nobody caught, when the console gets `replay <closure>`: the message that `keep`
/// prints for the exception has the command (see `print_unhandled`).
fn run_replay() -> Cloud<()> {
    cdo! {
        let _replay = local(option("replay", "run again the path of an uncaught exception"));
        let key = local(input::<String>("closure? "));
        local(start_replay(key))
    }
}

fn start_replay(key: String) -> Trans<()> {
    Trans::new(move |ctx| {
        let key = key.replace("%3A", ":");
        let (_, name) = get_sess_closure(&key);
        *REPLAYING.lock().unwrap() = name.trim_start_matches('x').parse().ok();
        replay_closure(ctx, &key);
        None
    })
}

/// A node is alive: the jobs that wait for it can be launched. It is a mailbox message, emitted in these cases:
///
/// * a node that starts with its jobs greets the nodes that it knows. This is the only one that goes through the network;
/// * a connection from a node is accepted, or a connection to a node is established. It is local, and it covers a link
///   that recovers with both nodes alive.
///
/// So several of them can arrive for the same recovery: each job is claimed only once (`claim_jobs`).
#[derive(Clone, Debug)]
pub struct Ping(pub Node);

/// Launches the jobs that wait for the node that sends a `Ping` (`commJobs`)
fn comm_jobs() -> Trans<()> {
    tdo! {
        let Ping(node) = get_mailbox::<Ping>();
        launch_jobs_for_node(&node)
    }
}

/// A recovered node says hello to the other known nodes: it executes in each one the announcement of its ping. The
/// `comm_jobs` of that node launches the jobs that were waiting for this node (the ones whose sending failed, see `job`).
/// This is why `run_jobs` is a `Cloud` computation. These steps are logged: the node that receives the call replays
/// the program with the log, where `mynode` is the node that pings and `node` is the node that receives the ping.
fn ping_nodes() -> Cloud<()> {
    cdo! {
        let mynode = local(get_my_node());
        let nodes = local(get_nodes());
        let node = local(for_(nodes.iter().filter(|n| **n != mynode).cloned().collect::<Vec<_>>()));
        ping_one(mynode, node);
        cempty()
    }
}

fn ping_one(mynode: Node, node: Node) -> Cloud<()> {
    run_at(node, local(lift(move || put_mailbox(Ping(mynode.clone())))))
}

fn start_jobs() -> Trans<()> {
    Trans::new(|ctx| {
        let node = ctx.get::<MyNode>().expect("run_jobs: use init_node").0.clone();
        // the calls that this node had sent when it stopped may have been lost
        closures(ctx).recover_sent_jobs(&node);
        launch_jobs_for_node(&node).run(ctx)
    })
}

/// Sends the log of each job of `node` to the closure 0, which replays the program up to the job
fn launch_jobs_for_node(node: &Node) -> Trans<()> {
    let node = node.clone();
    Trans::new(move |ctx| {
        let table = closures(ctx);
        let owner = ctx.get::<MyNode>().expect("run_jobs: use init_node").0.clone();
        let mut jobs = table.claim_jobs(&node, &owner);
        jobs.reverse();
        for job in jobs {
            ctx.set(job.clone());
            replay_closure(ctx, &job.closure);
        }
        None
    })
}

/// Sends to the closure 0 the log that leads to the closure `key`, so that the program is replayed up to there
fn replay_closure(ctx: &mut Ctx, key: &str) {
    let table = closures(ctx);
    let (session, clos) = get_sess_closure(key);
    let (logs, target) = get_closure_log(&table, &session, &clos);
    let conn = ctx.get::<Connection>().map(|c| (*c).clone());
    let ev = target.evar.expect("replay: closure 0 is not alive");
    ev.write(Message { last: false, logs, session, clos: "0".into(), from_remote: false, conn, to_respond: None, headers: None });
}

/// `(abduce >> x >> empty) <|> return ()` logged: runs `x` aside and goes on (`forkCloud`)
pub fn fork_cloud(x: Cloud<()>) -> Cloud<()> {
    let aside = cdo! { [x] local(abduce()); x; cempty() };
    aside | conce(())
}

// ---------------------------------------------------------------------------------------------------------------
// collectc

/// The current time in microseconds (`getMicroSeconds`)
pub fn get_micro_seconds() -> u64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

/// The state of a thread: what `collectc` joins when its branches end (the `PolyMap` of the original, with the log in it)
#[derive(Clone)]
struct Merged {
    data: HashMap<TypeId, Arc<dyn Any + Send + Sync>>,
    log: Log,
}

impl Merged {
    fn of(ctx: &Ctx) -> Merged {
        Merged { data: (*ctx.data).clone(), log: ctx.log.clone() }
    }

    /// `merge x y`: what both have; for the same type the stacks of handlers are joined, the fragments that remain to be
    /// replayed are joined, and for any other type the value of `y` wins
    fn merge(x: &Merged, y: &Merged) -> Merged {
        let mergers = y.data.get(&TypeId::of::<back::Mergers>()).and_then(|m| m.downcast_ref::<back::Mergers>()).cloned().unwrap_or_default();
        let mut data = x.data.clone();
        for (t, v) in &y.data {
            let merged = match (data.get(t), mergers.0.get(t)) {
                (Some(old), Some(merge)) => merge(old, v),
                _ => v.clone(),
            };
            data.insert(*t, merged);
        }
        let rest_log = x.log.rest_log.iter().chain(&y.log.rest_log).cloned().collect();
        Merged { data, log: Log { rest_log, ..y.log.clone() } }
    }
}

/// Restores the previous closure when `x` ends, but with the `is_collect` it had before: the flag of an enclosing
/// `collectc` is not lost (`preserveCollectFlag`)
fn sandbox_collect_flag<A: Send + 'static>(x: Trans<A>) -> Trans<A> {
    Trans::new(move |ctx| {
        let saved = ctx.get::<PrevClos>().expect("PrevClos information");
        let restore = Arc::new(move |ctx: &mut Ctx| {
            let now = ctx.get::<PrevClos>().expect("PrevClos information");
            ctx.set(PrevClos { is_collect: saved.is_collect, ..(*now).clone() });
        });
        ops::after_each(x.clone(), restore).run(ctx)
    })
}

/// Persistent `collect` that preserves the backtracking handlers: gathers `n` results (all the ones that come, if `n`
/// is 0) of `action` and its threads, or those that arrive in `delta` microseconds (no limit if 0). Unlike `collect`, the
/// results are kept across restarts: every thread that reaches the end of `action` leaves a `job` and its path is added to
/// the one of the closure (see `endpoint`), so a restarted node replays them all and the collection goes on where it was.
/// The time is counted from the first execution, not from the restart.
pub fn collectc<A: Loggable + serde::Serialize + serde::de::DeserializeOwned + Clone + Send + Sync + 'static>(n: usize, delta: u64, action: Cloud<A>) -> Cloud<Vec<A>> {
    on_all(sandbox_collect_flag(collectc_inner(n, delta, action).un_cloud()))
}

fn collectc_inner<A: Loggable + serde::Serialize + serde::de::DeserializeOwned + Clone + Send + Sync + 'static>(n: usize, delta: u64, action: Cloud<A>) -> Cloud<Vec<A>> {
    cdo! {
        [action]
        on_all(Trans::new(|ctx| {
            let p = ctx.get::<PrevClos>().expect("collectc: no Previous closure");
            ctx.set(PrevClos { is_collect: true, ..(*p).clone() });
            Some(())
        }));
        let tinit = local(lift(|| get_micro_seconds()));
        let initial = on_all(Trans::new(|ctx| Some(Arc::new(Merged::of(ctx)))));
        let states = on_all(Trans::new(|_| Some(Arc::new(Mutex::new(None::<Merged>)))));
        let jobs = on_all(Trans::new(|_| Some(Arc::new(Mutex::new(Vec::<Job>::new())))));
        // `lift_cloud`: only the calling node goes on after the collection. A node that is called inside it replays the path through
        // the collection and must stop with the response of its endpoint, as with any other collect
        let r = lift_cloud(
            move |t| collect_for(n, (delta > 0).then(|| std::time::Duration::from_micros((tinit + delta).saturating_sub(get_micro_seconds()).max(1))), t),
            collected_branch(action.clone(), states.clone(), jobs.clone()),
        );
        on_all(Trans::new(move |ctx| {
            // the state that goes on is the join of the one at the start and the ones at the end of the branches
            let merged = match &*states.lock().unwrap() {
                Some(s) => Merged::merge(&initial, s),
                None => (*initial).clone(),
            };
            // the closure that follows is reached from the one before the collection, with the log that has the result of
            // the collection (written when `local` returned): not from the last branch, whose path is inside the collection
            let mut data = merged.data;
            let before = initial.data.get(&TypeId::of::<PrevClos>()).and_then(|p| p.downcast_ref::<PrevClos>());
            let last = data.get(&TypeId::of::<PrevClos>()).and_then(|p| p.downcast_ref::<PrevClos>());
            if let (Some(before), Some(last)) = (before, last) {
                // the session of the last call stays: the next endpoint belongs to it
                let new = PrevClos { prev: before.prev.clone(), ..last.clone() };
                data.insert(TypeId::of::<PrevClos>(), Arc::new(new));
            }
            ctx.data = Arc::new(data);
            ctx.log = Log { rest_log: merged.log.rest_log, ..ctx.log.clone() };
            // the jobs of the branches are not needed any more
            for j in jobs.lock().unwrap().drain(..) {
                job_remove(ctx, &j);
            }
            Some(())
        }));
        conce(r)
    }
}

/// What every thread of a `collectc` does: runs `action`, leaves a durable checkpoint with the path preserved, and joins
/// its state with the one of the other branches
fn collected_branch<A: Clone + Send + Sync + 'static>(action: Cloud<A>, states: Arc<Mutex<Option<Merged>>>, jobs: Arc<Mutex<Vec<Job>>>) -> Cloud<A> {
    cdo! {
        [action, states, jobs]
        let r = action.clone();
        on_all(Trans::new(|ctx| {
            let p = ctx.get::<PrevClos>().expect("no PrevClos state");
            ctx.set(PrevClos { preserve_path: true, ..(*p).clone() });
            Some(())
        }));
        job();
        on_all(Trans::new(move |ctx| {
            let j = ctx.get::<Job>().expect("collectc: no Job state");
            jobs.lock().unwrap().push((*j).clone());
            let mut acc = states.lock().unwrap();
            let now = Merged::of(ctx);
            *acc = Some(match &*acc {
                Some(before) => Merged::merge(before, &now),
                None => now,
            });
            Some(())
        }));
        conce(r)
    }
}
