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
    table.write_job(Job { closure: "claimed-once".into(), node: down.clone(), error: None, scoped: false, sent: None });
    assert_eq!(table.claim_jobs(&down, &owner).len(), 1);
    assert_eq!(table.claim_jobs(&down, &owner).len(), 0);
    table.remove_job("claimed-once");
}

/// The failure of an earlier attempt can be reported after the job has been closed: it does not bring it back
#[test]
fn a_late_failure_does_not_bring_back_a_closed_job() {
    let table = closures_of_a_new_node();
    let down = create_node("127.0.0.1", 9743);
    let job = Job { closure: "closed-job".into(), node: down.clone(), error: Some("late".into()), scoped: false, sent: None };
    table.write_job(job.clone());
    table.remove_job("closed-job");
    table.update_job(job);
    assert!(table.jobs_for(&down).is_empty());
}

fn job_for(closure: &str, node: &Node) -> Job {
    Job { closure: closure.into(), node: node.clone(), error: None, scoped: false, sent: None }
}

/// A job whose call has been sent waits for the answer: it is not launched, and the answer closes it
#[test]
fn a_job_with_its_call_sent_is_closed_by_the_answer() {
    let (node, other) = (create_node("127.0.0.1", 9751), create_node("127.0.0.1", 9752));
    let table = closures_of_a_new_node();
    table.write_job(job_for("sent-job", &node));
    table.mark_sent("sent-job", &other, "7-s");
    assert!(table.claim_jobs(&other, &node).is_empty(), "a sent job waits for the answer");
    table.confirm_job("8-s");
    assert_eq!(table.jobs_for(&other).len(), 1, "the answer of another closure does not close it");
    table.confirm_job("7-s");
    assert!(table.jobs_for(&other).is_empty());
}

/// If the link with the node ends before the answer, the job is launched again; also when this node was stopped
#[test]
fn a_job_whose_answer_is_lost_is_launched_again() {
    let (node, other) = (create_node("127.0.0.1", 9753), create_node("127.0.0.1", 9754));
    let table = closures_of_a_new_node();
    table.write_job(job_for("lost-job", &node));
    table.mark_sent("lost-job", &other, "9-s");
    assert!(!table.lost_jobs(&node), "the jobs sent to another node are not affected");
    assert!(table.lost_jobs(&other));
    assert_eq!(table.claim_jobs(&other, &node).len(), 1);
    table.mark_sent("lost-job", &other, "9-s");
    table.recover_sent_jobs(&node);
    assert_eq!(table.claim_jobs(&node, &node).len(), 1, "a restarted node launches what it had sent");
    table.remove_job("lost-job");
}

#[test]
fn clear_removes_the_jobs_that_wait_for_the_known_nodes() {
    let mut ctx = Ctx::new();
    init_node_at(node()).run(&mut ctx);
    let table = get_closures().run(&mut ctx).unwrap();
    let prog = cdo! { job(); on_all(lift(|| ())) };
    prog.run(&mut ctx);
    assert_eq!(table.jobs_for(&node()).len(), 1);
    clear_jobs().run(&mut ctx);
    assert_eq!(table.jobs_for(&node()).len(), 0);
}

/// `config`: the value is asked again until the answer is yes, and it is the last one that goes on
#[test]
fn config_repeats_the_step_until_the_answer_is_yes() {
    let prog = cdo! {
        let v = config("limit", {
            let runs = Arc::new(Mutex::new(0i64));
            local(lift(move || { let mut r = runs.lock().unwrap(); *r += 1; *r }))
        });
        on_all(exit(v))
    };
    let result: Result<i64, String> = keep_with(|| std::io::Cursor::new("n
n
y
"), init_web_app(node(), prog));
    assert_eq!(result, Ok(3));
}
