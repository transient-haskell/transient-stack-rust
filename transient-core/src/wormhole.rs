//! The movement primitives: `wormhole`, `teleport`, `at_remote`, `run_at` (`Transient.Move.Internals`).
//!
//! * A call from a node to itself (`Self` connection) does not use the network: `teleport` only changes the execution
//!   mode and the continuation points get created, so the log is the same as that of a remote call.
//! * With another node, the first `teleport` sends the log from the last closure up to here; the remote node replays it
//!   up to the point where it stopped and goes on. The second `teleport` (in the remote node) sends the result back.

use super::*;
use node::{connection, MyNode, Node};

/// Opens a connection to `node` and runs `comp` there (`wormhole`). All of it is a single `local`: the log inside is
/// compacted by the continuation points that `comp` creates.
pub fn wormhole<A: Loggable + Send + Sync + 'static>(node: Node, comp: Cloud<A>) -> Cloud<A> {
    local(Trans::new(move |ctx| {
        let oldconn = ctx.get::<Connection>();
        let recover = ctx.log.recover;
        let comp = comp.clone().un_cloud();
        if !recover {
            tdo! {
                [node, comp]
                abduce();
                call_node(node, comp)
            }
            .run(ctx)
        } else {
            let conn = oldconn.expect("wormhole: no connection in remote node");
            ctx.set(Connection { calling: false, ..(*conn).clone() });
            // the remote computation does not execute alternatives afterwards (problemsol 12)
            or(comp, Trans::new(|ctx| {
                ctx.mode = Mode::Remote;
                None
            }))
            .run(ctx)
        }
    }))
}

/// Runs `comp` with a connection to `node` of its own: a `Self` one if it is this node, a network one if not. The connection
/// and the closure to respond to of the state are restored afterwards.
fn call_node<A: Send + 'static>(node: Node, comp: Trans<A>) -> Trans<A> {
    Trans::new(move |ctx| {
        let my = ctx.get::<MyNode>().expect("wormhole: use init_node").0.clone();
        let conn = ctx.get::<Connection>().expect("wormhole: no connection");
        let (node, comp) = (node.clone(), comp.clone());
        let body = if node == my {
            // a call to this node: a `Self` connection of its own, so as not to modify the one in the state (the one
            // of whoever called this node)
            Trans::new(move |ctx| {
                ctx.del::<ClosToRespond>();
                ctx.set(Connection {
                    kind: Arc::new(Mutex::new(Some(ConnKind::Self_))),
                    remote_node: Arc::new(Mutex::new(Some(node.clone()))),
                    calling: true,
                    ..(*conn).clone()
                });
                comp.run(ctx)
            })
        } else {
            // a new call to another node is not the response to whoever called this one: the `ClosToRespond` of
            // a request that has not been answered must not be the destination closure of the first teleport
            Trans::new(move |ctx| {
                caller_session(ctx, &my);
                ctx.del::<ClosToRespond>();
                let c = mconnect(node.clone()).run(ctx)?;
                *c.remote_node.lock().unwrap() = Some(node.clone());
                let id = c.id;
                ctx.set(Connection { synchronous: conn.synchronous, calling: true, ..c });
                // a call inside a `collect` starts at the root of the called node, not at the closure where the previous call
                // left the dialogue (successive calls outside of a collect do continue there: they share the stack of the called
                // node). That closure can be gone by then: the finish of the previous call arrives when its thread ends, which is
                // concurrent with the calls that follow it (the rounds of successive `collectc`)
                if ctx.get::<PrevClos>().is_some_and(|p| p.is_collect) {
                    set_last_closure_for_connection(id, CLOS0.to_string()).run(ctx);
                }
                let r = comp.run(ctx);
                ctx.del::<ClosToRespond>();
                r
            })
        };
        sandbox_data::<ClosToRespond, _>(sandbox_data::<Connection, _>(body)).run(ctx)
    })
}

/// The closures of a call have the same name and session in the two nodes. The names depend only on the position in the
/// program, so a node that calls from the session 0 starts the session `host:port~0`: otherwise its closures would be the
/// same than the ones that it creates when it serves a call of other node at the same point of the program. The called
/// node adopts the session when the request arrives (`callerSession`).
pub(crate) fn caller_session(ctx: &mut Ctx, my: &Node) {
    let prev = ctx.get::<PrevClos>().expect("wormhole: no execution state");
    let session = prev.new_session.clone().unwrap_or_else(|| get_sess_closure(&prev.prev).0);
    if session == "0" && !is_browser_instance() {
        // `-` separates the parts of the key of a closure and of a jump between sessions
        let own = format!("{}:{}~{session}", my.host.replace('-', "_"), my.port);
        ctx.set(PrevClos { new_session: Some(own), ..(*prev).clone() });
    }
}

/// Makes the calls that follow idempotent: a call that is sent again (because its caller was restarted, see `job`) is not
/// executed again in the called node if it already has it.
///
/// ```ignore
/// idempotent();
/// job();
/// let r = run_at(node1, task);
/// ```
///
/// It goes before the `job`: what follows a job is executed again from the job when it is launched, and it would make a new
/// session. Before it, the session is part of what the job stores, and the call is sent again with the same one. The
/// session is a new one made of the current one and a random suffix (it is logged). The call carries the closure of origin,
/// whose name has the session, so it is different for each call even if the data are the same. The called node drops a call
/// of such a session whose closure of origin it already has alive, or under a job (`Closures::is_repeated_call`); if it
/// did not store anything, the call is executed again.
///
/// Without it the session is the same in all the calls and repeated calls are not distinguished: it is what is wanted when
/// only the last data matters (a temperature every minute).
pub fn idempotent() -> Cloud<()> {
    cdo! {
        let suffix = local(lift(gen_session_id));
        on_all(Trans::new(move |ctx| {
            let my = ctx.get::<MyNode>().expect("idempotent: use init_node").0.clone();
            caller_session(ctx, &my);
            let prev = ctx.get::<PrevClos>().expect("idempotent: no execution state");
            let session = prev.new_session.clone().unwrap_or_else(|| get_sess_closure(&prev.prev).0);
            let base = session.split(IDEMPOTENT_MARK).next().unwrap_or_default();
            ctx.set(PrevClos { new_session: Some(format!("{base}{IDEMPOTENT_MARK}{suffix}")), ..(*prev).clone() });
            Some(())
        }))
    }
}

/// Moves the execution to the other end of the connection; a second `teleport` brings it back
pub fn teleport() -> Cloud<()> {
    let setup = Trans::new(|ctx| {
        ctx.mode = if ctx.mode == Mode::Remote { Mode::Remote } else { Mode::Parallel };
        Some(())
    });
    // the state on entry: in a replay (`recover`) nothing is sent
    let entry = Trans::new(|ctx| Some((ctx.log.clone(), (*connection(ctx)).clone())));
    cdo! {
        [setup, entry]
        on_all(setup);
        let lc = on_all(entry);
        // The arrival of the call in the called node: the thread that arrives does not go on, the computation goes on by the
        // message injected in the endpoint. The alternatives after the term of the call belong to the caller, so they must not
        // be executed here, except if the term is skipped by a "w/" in the log: then it is the alternative which has to run.
        // In an applicative the next term must run, so nothing is marked there
        on_all(Trans::new({
            let (log, conn) = lc.clone();
            move |ctx| {
                let (log, calling) = (log.clone(), conn.calling);
                let kill_order = if calling && !log.recover { notify_called_node(conn.clone()) } else { once(()) };
                or(endpoint_with(None, kill_order, calling && !log.recover), Trans::new(move |ctx| {
                    let applicative = ctx.is_applicative;
                    let skipped = matches!(log.rest_log.first(), Some(Fragment::Text(s)) if s.starts_with("w/"));
                    if log.recover && !calling && !applicative && !skipped {
                        ctx.mode = Mode::Remote;
                    }
                    (!log.recover).then_some(())
                }))
                .run(ctx)
            }
        }));
        on_all(Trans::new({
            let (log, conn) = lc.clone();
            move |ctx| {
                if log.recover && !conn.calling {
                    let prev = ctx.get::<PrevClos>().expect("teleport");
                    ctx.set(ClosToRespond(prev.prev.clone()));
                }
                Some(())
            }
        }));
        local(Trans::new({
            let (log, conn) = lc.clone();
            move |ctx| {
                if log.recover {
                    notify_calling_node(ctx, &conn);
                    return Some(());
                }
                let conn = called_conn(ctx, &conn);
                let kind = conn.kind.lock().unwrap().clone();
                match kind {
                    Some(ConnKind::Self_) => {
                        ctx.mode = Mode::Parallel;
                        let remote = conn.remote_node.lock().unwrap().clone().expect("teleport: no connection?");
                        *conn.my_node.lock().unwrap() = remote;
                        Some(())
                    }
                    Some(ConnKind::Net(_) | ConnKind::Http(_) | ConnKind::WebSocket(_) | ConnKind::Web2Node(_)) => send_and_leave(ctx, &conn, &log),
                    None if !log.recover => {
                        reconnect_if_closed(ctx, &conn);
                        send_and_leave(ctx, &conn, &log)
                    }
                    None => panic!("teleport: connection closed"),
                }
            }
        }))
    }
}

/// In the calling node, at the visit that subscribes to the endpoint of the call: when no threads are left under it (the
/// caller does not wait for more answers: a `collect` that has enough), it orders the called node to kill what hangs from
/// the endpoint of the arrival, which has the same name here and there (`notifyCalledNode`). The other visits of an
/// active endpoint do not have its listener in their scope, so only the one that owns it gives the order
fn notify_called_node(conn: Connection) -> Trans<()> {
    Trans::new(move |ctx| {
        let prev = ctx.get::<PrevClos>().expect("teleport");
        let sess = prev.new_session.clone().unwrap_or_else(|| get_sess_closure(&prev.prev).0);
        let clos = ctx.log.hash.to_string();
        let key = k_local_clos(&sess, &clos);
        let (conn, wire) = (conn.clone(), Wire { last: true, clos_to: clos, sess_to: sess, clos_from: KILL_CLOSURE.into(), sess_from: get_sess_closure(CLOS0).0, logs: vec![] });
        on_finish_with(false, move |_| {
            let (conn, wire, key) = (conn.clone(), wire.clone(), key.clone());
            Trans::new(move |ctx| {
                // the endpoint that waited for the responses is not needed any more after a restart, unless a job needs it
                closures(ctx).unpin(&key);
                msend(&conn, &encode(&wire));
                Some(())
            })
        })
        .run(ctx)
    })
}

/// In the called node: when no threads are left under this point, it tells the calling node that nothing more will arrive
/// from this call, with a `SLast` without log to the closure to respond to. The calling node removes the subscription of
/// that endpoint (`notifyCallingNode`). It does not open a new thread, so the alternatives that follow keep their hash
fn notify_calling_node(ctx: &mut Ctx, conn: &Connection) {
    let Some(ClosToRespond(to_respond)) = ctx.get::<ClosToRespond>().map(|r| (*r).clone()) else { return };
    let conn = conn.clone();
    let (sess_to, clos_to) = get_sess_closure(&to_respond);
    let (sess_from, clos_from) = get_sess_closure(CLOS0);
    on_finish_with(false, move |_| {
        let (conn, wire) = (conn.clone(), Wire { last: true, clos_to: clos_to.clone(), sess_to: sess_to.clone(), clos_from: clos_from.clone(), sess_from: sess_from.clone(), logs: vec![] });
        Trans::new(move |_| {
            msend(&conn, &encode(&wire));
            Some(())
        })
    })
    .run(ctx);
}

/// The connection to respond to. In a called side whose connection is a `Self` connection (the replay of a job after a
/// restart, which has no connection to the caller), it is opened to the node of the caller, stored in the closure with
/// the same key as the closure to respond to (`calledConn`).
fn called_conn(ctx: &mut Ctx, conn: &Connection) -> Connection {
    let is_self = matches!(*conn.kind.lock().unwrap(), Some(ConnKind::Self_));
    let to_respond = ctx.get::<ClosToRespond>();
    match (is_self, to_respond) {
        (true, Some(r)) if !conn.calling => match closures(ctx).read(&r.0).and_then(|c| c.caller) {
            Some(caller) => {
                let c = mconnect(caller).run(ctx).expect("called_conn: connection");
                let c = Connection { calling: false, ..c };
                ctx.set(c.clone());
                c
            }
            None => conn.clone(),
        },
        _ => conn.clone(),
    }
}

/// The teleport through the network: sends the log and the computation goes on in the other node. It ends here (`empty`).
fn send_and_leave(ctx: &mut Ctx, conn: &Connection, log: &Log) -> Option<()> {
    let table = closures(ctx);
    // the closure to respond to: the one that sent the request being served, or the last one of this connection, or 0
    let remote_clos = match ctx.get::<ClosToRespond>() {
        Some(r) => {
            let r = r.0.clone();
            ctx.del::<ClosToRespond>();
            r
        }
        None => get_last_closure_for_connection(conn.id).run(ctx).unwrap_or_else(|| CLOS0.to_string()),
    };
    let prev = ctx.get::<PrevClos>().expect("teleport: no execution state").prev.clone();
    let mut tosend = log_to_send(ctx, &table, &prev, &remote_clos);
    // "e/" because the log was obtained before the `local`, which writes it
    tosend.push(Fragment::text("e/"));
    let (sess_remote, clos_remote) = get_sess_closure(&remote_clos);
    let (id_session, clos) = get_sess_closure(&prev);
    let awaited = await_answer(ctx, conn, &prev);
    msend_reconnecting(ctx, conn, &encode(&Wire { last: false, clos_to: clos_remote, sess_to: sess_remote, clos_from: clos, sess_from: id_session, logs: tosend }));
    // the rest of the computation goes on in the other node, with its own jobs: the job of this one is finished when that
    // node answers; with a connection that is not between nodes, there is no answer to wait for
    if awaited {
        release_sent_job(ctx)
    } else {
        finish_job(ctx)
    }
    // the computation goes on in the other node, with its own thread: this one ends. In the called side nothing else is
    // left to run here: the alternatives (e.g. the second term of an applicative) belong to the caller
    let (recover, calling) = (log.recover, conn.calling);
    let leave = tdo! {
        abduce();
        empty()
    };
    let r = or(leave, Trans::new(move |ctx| {
        if recover || !calling {
            ctx.mode = Mode::Remote;
        }
        None
    }))
    .run(ctx);
    r
}

/// `teleport`, the computation in the other node and `teleport` back (`atRemote`)
pub fn at_remote<A: Loggable + Clone + Send + Sync + 'static>(proc: Cloud<A>) -> Cloud<A> {
    at_remote_with(false, proc)
}

pub fn at_remote_with<A: Loggable + Clone + Send + Sync + 'static>(compact: bool, proc: Cloud<A>) -> Cloud<A> {
    cdo! {
        [proc]
        teleport();
        // the recovery runs in serial mode
        on_all(Trans::new(|ctx| {
            ctx.mode = if ctx.mode == Mode::Parallel { Mode::Parallel } else { Mode::Serial };
            Some(())
        }));
        let r = loggedc_with(compact, proc);
        teleport();
        conce(r)
    }
}

/// Opens a wormhole to `node` and runs `proc` there; the result returns to the calling node (`runAt`)
pub fn run_at<A: Loggable + Clone + Send + Sync + 'static>(node: Node, proc: Cloud<A>) -> Cloud<A> {
    wormhole(node, at_remote(proc))
}

/// `callTo` is `runAt`
pub fn call_to<A: Loggable + Clone + Send + Sync + 'static>(node: Node, proc: Cloud<A>) -> Cloud<A> {
    run_at(node, proc)
}
