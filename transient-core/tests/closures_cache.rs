//! The policy of the closure cache (`SyncPolicy`): when the closures are written and which ones stay in memory, as in
//! TCache (`syncWrite`, `clearSyncCacheProc`, `defaultCheck`).

use std::sync::Arc;
use std::time::Duration;
use transient_core::*;

fn closure(i: usize, live: bool) -> LocalClosure {
    LocalClosure {
        session: "0".into(),
        clos: i.to_string(),
        prev: "0-0".into(),
        local_log: LogB::from("e/1/2/3/"),
        collected: None,
        source: None,
        evar: live.then(EVar::new),
        live,
        caller: None,
        visits: 1,
        cont: None,
        jobs: 1,
    }
}

fn dir(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("transient-cache-{name}-{}", std::process::id()))
}

fn files(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count()
}

fn policy(frequency: Option<Duration>) -> SyncPolicy {
    SyncPolicy { frequency, ..SyncPolicy::default() }
}

/// A closure that changes all the time (the one of a stream) is serialised once per period, not once per change
#[test]
fn a_closure_that_changes_all_the_time_is_written_once_per_period() {
    let d = dir("coalesce");
    let table = Arc::new(Closures::open_with(&d, policy(Some(Duration::from_millis(300)))));
    table.start_flusher();
    for _ in 0..5000 {
        table.write("7-0".into(), closure(7, false));
    }
    assert_eq!(table.serialised(), 0, "nothing is written on the path of the program");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(table.serialised(), 1);
    assert!(d.join("7-0").exists());
    drop(table);
    let _ = std::fs::remove_dir_all(d);
}

/// In manual mode nothing is written until `flush` (`SyncManual` and `syncCache`)
#[test]
fn in_manual_mode_the_closures_are_written_when_asked() {
    let d = dir("manual");
    let table = Arc::new(Closures::open_with(&d, policy(None)));
    table.start_flusher();
    table.write("1-0".into(), closure(1, false));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(files(&d), 0);
    table.flush();
    assert_eq!(files(&d), 1);
    // and nothing changed since: nothing is written again
    table.flush();
    assert_eq!(table.serialised(), 1);
    drop(table);
    let _ = std::fs::remove_dir_all(d);
}

/// Past `cache_size`, the cold closures that are written leave memory and come back from disk when they are needed; the
/// live ones never leave, since they are the way to their continuation
#[test]
fn the_cache_drops_the_cold_closures_and_reads_them_back() {
    let d = dir("evict");
    let always_cold = SyncPolicy { frequency: None, cache_size: 10, check: |_, _, _| true, flush_on_job: true };
    let table = Closures::open_with(&d, always_cold);
    for i in 0..100 {
        table.write(format!("{i}-0"), closure(i, i == 42));
    }
    assert_eq!(table.cached(), 100);
    table.flush();
    assert_eq!(table.cached(), 1, "only the live closure stays");
    assert!(table.read("42-0").unwrap().live);
    // a dropped closure is read from its file
    let c = table.read("7-0").unwrap();
    assert_eq!((c.clos.as_str(), c.local_log.render().as_str(), c.live), ("7", "e/1/2/3/", false));
    assert_eq!(table.cached(), 2);
    assert!(table.read("999-0").is_none());
    drop(table);
    let _ = std::fs::remove_dir_all(d);
}

/// The default check keeps what was used recently (`defaultCheck`)
#[test]
fn the_default_check_keeps_what_was_used_recently() {
    use std::time::Instant;
    let (last_sync, now) = (Instant::now(), Instant::now() + Duration::from_secs(10));
    assert!(!default_check(now, now - Duration::from_secs(1), last_sync), "used a second ago");
    assert!(default_check(now, last_sync + Duration::from_secs(1), last_sync), "not used since the first second");
}

/// Only the path from a job to the root is stored, and only while the job exists (`localJobs`)
#[test]
fn only_the_closures_on_the_path_of_a_job_are_stored() {
    let d = dir("path");
    let table = Closures::open_with(&d, policy(None));
    let new = |i: usize, prev: &str| LocalClosure { prev: prev.into(), jobs: 0, ..closure(i, false) };
    table.write("1-0".into(), new(1, "0-0"));
    table.write("2-0".into(), new(2, "1-0"));
    table.write("3-0".into(), new(3, "2-0"));
    table.write("9-0".into(), new(9, "0-0"));
    table.flush();
    assert_eq!(files(&d), 0, "no job needs them");

    table.add_job_ref("3-0", 1);
    table.add_job_ref("2-0", 1);
    table.flush();
    let stored = || { let mut f: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n != "jobs").collect(); f.sort(); f };
    assert_eq!(stored(), ["1-0", "2-0", "3-0"], "the path to the job, not the other branch");

    table.add_job_ref("3-0", -1);
    table.flush();
    assert_eq!(stored(), ["1-0", "2-0"], "the other job still needs its path");
    table.add_job_ref("2-0", -1);
    table.flush();
    assert!(stored().is_empty());
    // what is not stored is still in memory: the live computation goes on through it
    assert!(table.read("3-0").is_some());
    let _ = std::fs::remove_dir_all(d);
}
