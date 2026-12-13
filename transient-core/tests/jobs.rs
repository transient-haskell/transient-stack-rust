//! `job`, `job_task`: when the record of a job is created and removed (`Transient.Move.Job`).

use std::sync::{Arc, Mutex};
use transient_core::*;

fn node() -> Node {
    create_node("127.0.0.1", 9741)
}

/// Runs `prog` in a node and returns the number of jobs of the node that `observe` saw at each of its calls
fn run(prog: impl Fn(Arc<dyn Fn() -> Trans<()> + Send + Sync>) -> Cloud<()>) -> (Vec<usize>, usize) {
    let mut ctx = Ctx::new();
    init_node_at(node()).run(&mut ctx);
    let table = get_closures().run(&mut ctx).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observe: Arc<dyn Fn() -> Trans<()> + Send + Sync> = {
        let (table, seen) = (table.clone(), seen.clone());
        Arc::new(move || {
            let (table, seen) = (table.clone(), seen.clone());
            lift(move || seen.lock().unwrap().push(table.jobs_for(&node()).len()))
        })
    };
    prog(observe).run(&mut ctx);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let seen = seen.lock().unwrap().clone();
    (seen, table.jobs_for(&node()).len())
}

#[test]
fn the_next_job_removes_the_previous_one() {
    let (seen, last) = run(|observe| {
        cdo! {
            [observe]
            job();
            on_all(observe());
            job();
            on_all(observe())
        }
    });
    assert_eq!(seen, vec![1, 1]);
    assert_eq!(last, 1);
}

#[test]
fn a_job_task_is_closed_when_its_computation_ends() {
    let (seen, last) = run(|observe| {
        cdo! {
            [observe]
            let _r = job_task(cdo! {
                [observe]
                on_all(observe());
                local(lift(|| 5i64))
            });
            on_all(observe())
        }
    });
    assert_eq!(seen, vec![1, 0]);
    assert_eq!(last, 0);
}

fn closures_of_a_new_node() -> Arc<Closures> {
    let mut ctx = Ctx::new();
    init_node_at(node()).run(&mut ctx);
    get_closures().run(&mut ctx).unwrap()
}

/// Several `Ping`s of a node can arrive at once: the job that waits for it is launched only once
#[test]
fn a_job_is_claimed_only_once() {
    let table = closures_of_a_new_node();
    let (owner, down) = (node(), create_node("127.0.0.1", 9742));
    table.write_job(Job { closure: "claimed-once".into(), node: down.clone(), error: None, scoped: false });
    assert_eq!(table.claim_jobs(&down, &owner).len(), 1);
    assert_eq!(table.claim_jobs(&down, &owner).len(), 0);
    table.remove_job("claimed-once");
}

/// The failure of an earlier attempt can be reported after the job has been closed: it does not bring it back
#[test]
fn a_late_failure_does_not_bring_back_a_closed_job() {
    let table = closures_of_a_new_node();
    let down = create_node("127.0.0.1", 9743);
    let job = Job { closure: "closed-job".into(), node: down.clone(), error: Some("late".into()), scoped: false };
    table.write_job(job.clone());
    table.remove_job("closed-job");
    table.update_job(job);
    assert!(table.jobs_for(&down).is_empty());
}
