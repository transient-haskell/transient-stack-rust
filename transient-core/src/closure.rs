//! Continuation points (`Transient.Move.Logged`): `endpoint`, the closure table (`LocalClosure`) and `PrevClos`.
//!
//! An `endpoint` stores the continuation of the program at that point under a stable name (the hash of the path, the
//! same in all the nodes that run the same code). Whoever knows the name can send it a log and the program
//! goes on from there, reading the steps already done from the log (see `logged`).
//!
//! * The continuation is the reader of an `EVar` (`read_evar`): it does not need to be stored in the table. The table
//!   keeps the log fragment since the previous closure, to be able to rebuild the path, and whether the continuation is alive.
//! * A `collectc` makes the closure keep every path that reached it (`Fragment::Collect`).

use super::*;
use std::time::Duration;
use web_time::Instant;

/// A stretch of the log between two continuation points (`FragmentType`): one path, or all the paths that a
/// `collectc` has gathered in a closure (`Collect`, oldest last)
#[derive(Clone, Debug, PartialEq)]
pub enum Fragment {
    Text(String),
    Collect(Vec<String>),
}

impl Fragment {
    pub fn text(s: impl Into<String>) -> Fragment {
        Fragment::Text(s.into())
    }

    /// The text of a single path
    pub fn as_text(&self) -> &str {
        match self {
            Fragment::Text(s) => s,
            Fragment::Collect(_) => panic!("a Collect fragment has several paths"),
        }
    }
}

/// The previous closure in the flow of the execution (`PrevClos`)
#[derive(Clone, Debug)]
pub struct PrevClos {
    pub prev: String,
    pub new_session: Option<String>,
    pub preserve_path: bool,
    pub is_applicativ: bool,
    pub is_collect: bool,
}

impl Default for PrevClos {
    fn default() -> Self {
        PrevClos { prev: CLOS0.into(), new_session: None, preserve_path: false, is_applicativ: false, is_collect: false }
    }
}

pub const CLOS0: &str = "0-0";
/// The origin of the message with which the caller orders the called node to stop what hangs from an endpoint (`killClosureId`)
pub const KILL_CLOSURE: &str = "kill";

/// The key of a closure: `<closure>-<session>` (`kLocalClos`)
pub fn k_local_clos(session: &str, clos: &str) -> String {
    format!("{clos}-{session}")
}

/// Separates a session from the random suffix that `idempotent` adds to it. It is not used in the keys of closures (`-`),
/// in the messages nor in the names of hosts
pub const IDEMPOTENT_MARK: char = '^';

/// A session made by `idempotent`: the calls sent from it are not executed twice in the called node
pub fn is_idempotent(session: &str) -> bool {
    session.contains(IDEMPOTENT_MARK)
}

/// The session and the closure of a key (`getSessClosure`)
pub fn get_sess_closure(key: &str) -> (String, String) {
    let (c, s) = key.split_once('-').unwrap();
    (s.to_string(), c.to_string())
}

/// What a continuation point receives: whether it is the last message, the fragments, the session and the closure of
/// the sender, and whether they come from another node
#[derive(Clone)]
pub struct Message {
    pub last: bool,
    pub logs: Vec<Fragment>,
    pub session: String,
    pub clos: String,
    pub from_remote: bool,
    /// the connection it arrived by, and the closure to respond to: they pass to the state of the continuation
    pub conn: Option<Connection>,
    pub to_respond: Option<ClosToRespond>,
    /// the headers of the HTTP request that sent it, if it was one
    pub headers: Option<HttpHeaders>,
}

#[derive(Clone)]
pub struct LocalClosure {
    pub session: String,
    pub clos: String,
    pub prev: String,
    pub local_log: LogB,
    /// the paths that a `collectc` gathered before `local_log`, the newest first (`Collect` of `localLog`)
    pub collected: Option<Vec<LogB>>,
    /// the closure this one is a copy of, when it was made by a jump to another session (`#<source>-<new>`)
    pub source: Option<String>,
    pub evar: Option<EVar<Message>>,
    /// the continuation is alive in this process (`localCont`)
    pub live: bool,
    /// the node that called this one when the closure was created by the arrival of a request (the first teleport of
    /// a `run_at`, in the called side). It is persisted: after a restart the connection to the caller does not exist
    /// and the second teleport opens it with this node (`localCaller`).
    pub caller: Option<Node>,
    /// the visits of a run to this point while its subscription is active (`localVisits`). It is not persisted. The
    /// subscription is kept until as many final messages as visits have arrived, since each visit expects its own
    pub visits: usize,
    /// the thread node where the endpoint was created: what hangs from it is the computation that the endpoint started, and
    /// it is what the kill order of the caller stops (`localCont`). It is not persisted
    pub cont: Option<Arc<TNode>>,
    /// how many jobs need this closure stored: the jobs created in it, the endpoints pinned in it, and one for each child
    /// closure that is itself needed (see `add_job_ref`). It is persisted. A closure with count 0 is not written (its file
    /// is removed): only the path from a job to the root is stored (`localJobs`)
    pub jobs: usize,
}

/// What of a closure is stored on disk (the TCache file of Haskell): the continuation, the event variable and
/// whether it is alive only exist in the process
#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    session: String,
    clos: String,
    prev: String,
    log: String,
    #[serde(default)]
    collected: Option<Vec<String>>,
    #[serde(default)]
    source: Option<String>,
    caller: Option<Node>,
    /// a file from before the counts has no count: the closure is kept
    #[serde(default = "keep_stored")]
    jobs: usize,
}

fn keep_stored() -> usize {
    1
}

impl LocalClosure {
    /// The log of the closure as it travels (`localLog`)
    pub fn fragment(&self) -> Fragment {
        match &self.collected {
            None => Fragment::Text(self.local_log.render()),
            Some(rest) => Fragment::Collect(std::iter::once(&self.local_log).chain(rest).map(LogB::render).collect()),
        }
    }

    fn is_resolved(&self) -> bool {
        self.local_log.is_resolved() && self.collected.iter().flatten().all(LogB::is_resolved)
    }
}

/// A job: a durable checkpoint (`Job`). It is the closure to resume, the node that has to be up for it to run, and the
/// last error.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Job {
    pub closure: String,
    pub node: Node,
    pub error: Option<String>,
    /// created by `job_task`: it is not closed by the sending of a call
    pub scoped: bool,
    /// A call has been sent to `node` from this closure and its answer is awaited (`jobSent`): the job is closed when
    /// the answer arrives (`confirm_job`). It is not a closure that descends from `closure`: what follows a `job` hangs
    /// from the closure that was before it
    #[serde(default)]
    pub sent: Option<String>,
}

/// What is waiting to be written to disk: closures and jobs to write, jobs to delete
#[derive(Default)]
struct Dirty {
    closures: std::collections::HashSet<String>,
    jobs: std::collections::HashSet<String>,
    removed_jobs: std::collections::HashSet<String>,
}

/// When the closures are written to disk and which ones stay in memory: the policy of the cache (`SyncMode` of TCache,
/// `savepol` of the console of Transient).
#[derive(Clone)]
pub struct SyncPolicy {
    /// Time between two writes of what has changed. `None`: only when `Closures::flush` is called (`SyncManual`)
    pub frequency: Option<std::time::Duration>,
    /// When the cache has more closures than this, the cold ones are dropped from memory after writing them; they are
    /// read from disk again if they are needed
    pub cache_size: usize,
    /// Which closures are cold: receives the current time, the last access to the closure and the last write
    pub check: fn(Instant, Instant, Instant) -> bool,
    /// A `job` writes what is pending before the computation goes on: it is the promise that it will finish even if the
    /// process dies. Without it, a job is as durable as the last write.
    pub flush_on_job: bool,
}

impl Default for SyncPolicy {
    /// The defaults of `savepol` in Transient: every 10 seconds, 1000 objects
    fn default() -> Self {
        SyncPolicy { frequency: Some(std::time::Duration::from_secs(10)), cache_size: 1000, check: default_check, flush_on_job: true }
    }
}

impl SyncPolicy {
    /// The default policy, with the period of the writes in the environment variable `TRANSIENT_SYNC_MS` (milliseconds)
    /// if it is set (the tests use a short one so that a process that is killed has written), and `TRANSIENT_FLUSH_ON_JOB=0`
    /// to make a `job` not write before going on
    pub fn from_env() -> SyncPolicy {
        let frequency = std::env::var("TRANSIENT_SYNC_MS").ok().and_then(|v| v.parse().ok()).map(std::time::Duration::from_millis);
        SyncPolicy {
            frequency: frequency.or(SyncPolicy::default().frequency),
            flush_on_job: std::env::var("TRANSIENT_FLUSH_ON_JOB").map_or(true, |v| v != "0"),
            ..SyncPolicy::default()
        }
    }
}

/// The closures not accessed since half the time between now and the last write are cold (`defaultCheck`)
pub fn default_check(now: Instant, last_access: Instant, last_sync: Instant) -> bool {
    let halftime = now - now.saturating_duration_since(last_sync) / 2;
    last_access <= halftime
}

struct Entry {
    lc: LocalClosure,
    last_access: Instant,
}

/// The closure table of a node. Each node has its own (in Haskell it is the TCache of the process): it is in the state,
/// and it is shared by all the threads born from it.
///
/// With a directory it is also persistent, with the policy of TCache. Every closure is a file named after its key. The
/// table is a cache: a closure is read from its file when it is needed and it is not in memory, so a node that starts
/// with the directory of its previous life finds the closures of that life (not alive). The writes are **deferred and
/// grouped**: a change only marks the entry as dirty, and the dirty entries are written every `frequency`, so the cost on
/// the path of the program is a set insertion, and an entry that changes many times (the closure of a stream) is
/// serialised once per period. The log is rendered when the file is written, so the holes of the applicative are resolved
/// if the terms are; an entry with a hole still waiting is kept dirty until it is resolved. After writing, if the cache
/// has more than `cache_size` closures, the cold ones that are not alive are dropped from memory.
///
/// What has not been written is lost if the process dies (as in Haskell, where the state is saved at the period, on
/// `save`, or on exit with `saveonexit`).
pub struct Closures {
    map: Mutex<HashMap<String, Entry>>,
    jobs: Mutex<HashMap<String, Job>>,
    dirty: Mutex<Dirty>,
    /// held by a visit of an endpoint until its closure has a reader (see `endpoint`)
    subscribing: Mutex<()>,
    /// held during a whole `flush` (`saving` of TCache): two flushes at once could write an old value over a newer one, or
    /// write again a job that the other has just removed
    flushing: Mutex<()>,
    /// held during a whole `add_job_ref`: the walk up the chain must not mix with another one
    counting: Mutex<()>,
    last_sync: Mutex<Instant>,
    /// how many closures have been serialised and written (to measure the policy)
    serialised: std::sync::atomic::AtomicUsize,
    dir: Option<std::path::PathBuf>,
    policy: Mutex<SyncPolicy>,
}

impl Default for Closures {
    fn default() -> Closures {
        Closures {
            map: Mutex::default(),
            jobs: Mutex::default(),
            dirty: Mutex::default(),
            subscribing: Mutex::default(), flushing: Mutex::default(), counting: Mutex::default(),
            last_sync: Mutex::new(Instant::now()),
            serialised: Default::default(),
            dir: None,
            policy: Mutex::new(SyncPolicy::default()),
        }
    }
}

impl Closures {
    /// A table persisted in `dir` with the default policy
    pub fn open(dir: &std::path::Path) -> Closures {
        Closures::open_with(dir, SyncPolicy::default())
    }

    /// A table persisted in `dir`. The jobs are loaded now (there are few and the node has to launch them); the closures
    /// are read when they are needed.
    pub fn open_with(dir: &std::path::Path, policy: SyncPolicy) -> Closures {
        std::fs::create_dir_all(dir).expect("closures directory");
        let jobs_dir = dir.join("jobs");
        std::fs::create_dir_all(&jobs_dir).expect("jobs directory");
        let jobs = std::fs::read_dir(&jobs_dir)
            .expect("jobs directory")
            .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
            .filter_map(|text| serde_json::from_str::<Job>(&text).ok())
            .map(|j| (j.closure.clone(), j))
            .collect();
        Closures { map: Mutex::default(), jobs: Mutex::new(jobs), dirty: Mutex::default(), subscribing: Mutex::default(), flushing: Mutex::default(), counting: Mutex::default(), last_sync: Mutex::new(Instant::now()), serialised: Default::default(), dir: Some(dir.to_path_buf()), policy: Mutex::new(policy) }
    }

    /// Starts the thread that writes the dirty entries at the period of the policy; it ends when the table is dropped.
    /// Nothing to do without a directory or in manual mode.
    pub fn start_flusher(self: &Arc<Self>) {
        self.start_flusher_for(None)
    }

    /// `start_flusher`, saying which `keep` the signals end
    pub(crate) fn start_flusher_for(self: &Arc<Self>, exit: Option<Arc<ExitSlot>>) {
        if self.dir.is_none() {
            return;
        }
        register(self, exit);
        let weak = Arc::downgrade(self);
        thread::spawn(move || loop {
            // the period can be changed while the node runs (`savepol`): it is looked at every tick, which is shorter
            // than the period or 100 ms; nothing is serialised unless the period has passed
            let frequency = match weak.upgrade() {
                Some(table) => table.policy.lock().unwrap().frequency,
                None => break,
            };
            thread::sleep(frequency.map_or(Duration::from_millis(100), |f| f.min(Duration::from_millis(100))));
            match weak.upgrade() {
                Some(table) => {
                    if frequency.is_some_and(|f| table.last_sync.lock().unwrap().elapsed() >= f) {
                        table.flush();
                    }
                }
                None => break,
            }
        });
    }

    /// Changes the period of the writes and the size of the cache while the node runs (`savepol`)
    pub fn set_policy(&self, frequency: Option<Duration>, cache_size: usize) {
        let mut p = self.policy.lock().unwrap();
        p.frequency = frequency;
        p.cache_size = cache_size;
    }

    /// Writes now what changed since the last write, and then drops the cold closures if the cache is too big
    /// (`syncCache`, `clearSyncCache`)
    pub fn flush(&self) {
        let Some(dir) = &self.dir else { return };
        let _only_one = self.flushing.lock().unwrap();
        let (closures, jobs, removed) = {
            let mut d = self.dirty.lock().unwrap();
            (std::mem::take(&mut d.closures), std::mem::take(&mut d.jobs), std::mem::take(&mut d.removed_jobs))
        };
        // the previous closure first: a crash leaves the chain of every stored closure complete
        for key in self.previous_first(closures) {
            let Some(lc) = self.peek(&key) else { continue };
            // a hole of the log that waits for a term: the file is written later, with its value
            if !lc.is_resolved() {
                self.dirty.lock().unwrap().closures.insert(key.clone());
            }
            // no job needs it: it is not stored, and its file, from the time when it was needed, is removed
            if lc.jobs == 0 {
                let _ = std::fs::remove_file(dir.join(fs_key(&key)));
                continue;
            }
            let stored = Stored { session: lc.session, clos: lc.clos, prev: lc.prev, log: lc.local_log.render(), collected: lc.collected.as_ref().map(|c| c.iter().map(LogB::render).collect()), source: lc.source, caller: lc.caller, jobs: lc.jobs };
            write_atomically(&dir.join(fs_key(&key)), &serde_json::to_string(&stored).unwrap());
            self.serialised.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        for closure in jobs {
            if let Some(job) = self.jobs.lock().unwrap().get(&closure).cloned() {
                write_atomically(&dir.join("jobs").join(fs_key(&closure)), &serde_json::to_string(&job).unwrap());
            }
        }
        for closure in removed {
            let _ = std::fs::remove_file(dir.join("jobs").join(fs_key(&closure)));
        }
        let (now, last) = (Instant::now(), std::mem::replace(&mut *self.last_sync.lock().unwrap(), Instant::now()));
        self.clear_cold(now, last);
    }

    /// The keys ordered so that each closure comes after its previous one, when the previous one is also in the set
    fn previous_first(&self, keys: std::collections::HashSet<String>) -> Vec<String> {
        fn go(table: &Closures, key: &str, keys: &std::collections::HashSet<String>, done: &mut std::collections::HashSet<String>, out: &mut Vec<String>) {
            if !keys.contains(key) || !done.insert(key.to_string()) {
                return;
            }
            if let Some(lc) = table.peek(key) {
                go(table, &lc.prev, keys, done, out);
            }
            out.push(key.to_string());
        }
        let (mut done, mut out) = (Default::default(), Vec::new());
        for key in &keys {
            go(self, key, &keys, &mut done, &mut out);
        }
        out
    }

    /// Adds `d` (+1 or -1) to the job count of a closure. When the count changes between 0 and non zero, the previous
    /// closure is counted too, so that the path from a job to the root is stored while the job exists, and only that path
    /// (`addJobRef`). The invariant: a closure with count > 0 has all its previous closures with count > 0.
    pub fn add_job_ref(&self, key: &str, d: isize) {
        let _one = self.counting.lock().unwrap();
        let mut key = key.to_string();
        while key != CLOS0 {
            self.read(&key); // loaded from its file if it is not in memory
            let step = self.map.lock().unwrap().get_mut(&key).map(|e| {
                let n = e.lc.jobs;
                e.lc.jobs = n.saturating_add_signed(d);
                (n, e.lc.jobs, e.lc.prev.clone())
            });
            let Some((n, n2, prev)) = step else { return };
            if self.dir.is_some() {
                self.dirty.lock().unwrap().closures.insert(key);
            }
            // the walk stops at the first closure whose count does not change between zero and non zero
            if (n == 0) == (n2 == 0) {
                return;
            }
            key = prev;
        }
    }

    /// An endpoint that was pinned is not needed any more after a restart, unless a job needs it
    pub fn unpin(&self, key: &str) {
        if self.peek(key).is_some_and(|c| c.jobs > 0) {
            self.add_job_ref(key, -1);
        }
    }

    /// Drops from memory the cold closures, if there are more than `cache_size`. Only the ones that are written and not
    /// alive: a live closure is the way to its continuation. The ones that
    /// are not stored (no job needs them) have no file to be read again, so they stay.
    fn clear_cold(&self, now: Instant, last_sync: Instant) {
        let mut map = self.map.lock().unwrap();
        let policy = self.policy.lock().unwrap().clone();
        if map.len() <= policy.cache_size {
            return;
        }
        let dirty = self.dirty.lock().unwrap();
        map.retain(|key, e| e.lc.live || e.lc.jobs == 0 || dirty.closures.contains(key) || !(policy.check)(now, e.last_access, last_sync));
    }

    /// Stores a job (`newDBRef`, `writeDBRef`)
    pub fn write_job(&self, job: Job) {
        let mut d = self.dirty.lock().unwrap();
        d.removed_jobs.remove(&job.closure);
        d.jobs.insert(job.closure.clone());
        drop(d);
        let closure = job.closure.clone();
        // a replay after a restart executes the job again: it is already counted
        let new = self.jobs.lock().unwrap().insert(closure.clone(), job).is_none();
        if new {
            self.add_job_ref(&closure, 1);
        }
    }

    /// Writes a job only if it still exists. A job is removed when its send succeeds, and the failure of an earlier
    /// attempt can be reported after it: writing it again would leave a pending job for a released closure
    pub fn update_job(&self, job: Job) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(current) = jobs.get_mut(&job.closure) {
            let mut d = self.dirty.lock().unwrap();
            d.jobs.insert(job.closure.clone());
            *current = job;
        }
    }

    /// Removes a job (`delDBRef`)
    pub fn remove_job(&self, closure: &str) {
        let mut d = self.dirty.lock().unwrap();
        d.jobs.remove(closure);
        d.removed_jobs.insert(closure.to_string());
        drop(d);
        if self.jobs.lock().unwrap().remove(closure).is_some() {
            self.add_job_ref(closure, -1);
        }
    }

    /// The jobs that wait for `node` to be up, the oldest first (`jobNode .==. node`)
    pub fn jobs_for(&self, node: &Node) -> Vec<Job> {
        let mut js: Vec<Job> = self.jobs.lock().unwrap().values().filter(|j| &j.node == node).cloned().collect();
        js.sort_by(|a, b| a.closure.cmp(&b.closure));
        js
    }

    /// The jobs that wait for `node`, to be launched now: in the same step they are marked as of `owner`, the node that
    /// launches them. Several `Ping`s of a node can arrive at once (it connects, this node connects to it, it announces
    /// itself) and each job has to be launched only once. A job whose send fails again waits for `node` again
    pub fn claim_jobs(&self, node: &Node, owner: &Node) -> Vec<Job> {
        let mut jobs = self.jobs.lock().unwrap();
        // the ones with a call sent wait for its answer, they are not launched (see `lost_jobs`)
        let mut claimed: Vec<Job> = jobs.values_mut().filter(|j| &j.node == node && j.sent.is_none()).map(|j| {
            j.node = owner.clone();
            j.clone()
        }).collect();
        let mut d = self.dirty.lock().unwrap();
        d.jobs.extend(claimed.iter().map(|j| j.closure.clone()));
        claimed.sort_by(|a, b| a.closure.cmp(&b.closure));
        claimed
    }

    /// The job has sent its call to `node` from the closure `from`: it waits for the answer (`awaitAnswer`)
    pub fn mark_sent(&self, closure: &str, node: &Node, from: &str) {
        if let Some(j) = self.jobs.lock().unwrap().get_mut(closure) {
            j.node = node.clone();
            j.sent = Some(from.to_string());
            self.dirty.lock().unwrap().jobs.insert(closure.to_string());
        }
    }

    /// The other node answers to the closure `from`: the job that sent its call from there is done (`confirmJob`)
    pub fn confirm_job(&self, from: &str) {
        let done: Vec<String> = self.jobs.lock().unwrap().values().filter(|j| j.sent.as_deref() == Some(from)).map(|j| j.closure.clone()).collect();
        for closure in done {
            self.remove_job(&closure);
        }
    }

    /// The link with `node` has ended: the calls sent to it that have not been answered may be lost, so their jobs are left
    /// to be launched again. True if there is some (`connectionLost`)
    pub fn lost_jobs(&self, node: &Node) -> bool {
        let mut jobs = self.jobs.lock().unwrap();
        let mut d = self.dirty.lock().unwrap();
        let mut any = false;
        for j in jobs.values_mut().filter(|j| &j.node == node && j.sent.is_some()) {
            j.sent = None;
            d.jobs.insert(j.closure.clone());
            any = true;
        }
        any
    }

    /// On startup: the calls that this node had sent when it stopped may have been lost, their jobs are launched again
    /// (`recoverSentJobs`)
    pub fn recover_sent_jobs(&self, owner: &Node) {
        let mut jobs = self.jobs.lock().unwrap();
        let mut d = self.dirty.lock().unwrap();
        for j in jobs.values_mut().filter(|j| j.sent.is_some()) {
            j.node = owner.clone();
            j.sent = None;
            d.jobs.insert(j.closure.clone());
        }
    }

    /// Whether a call of an idempotent session (`idempotent`) that arrives with this closure of origin has already
    /// arrived: it is being executed here (the closure is alive), or a job of this node hangs from it and will resume it
    /// from the disk. A closure that is only stored does not mean it: the node could have stopped before the call had a job.
    pub fn is_repeated_call(&self, origin: &str) -> bool {
        if self.peek(origin).is_some_and(|c| c.live) {
            return true;
        }
        let closures: Vec<String> = self.jobs.lock().unwrap().values().map(|j| j.closure.clone()).collect();
        closures.into_iter().any(|job| {
            let mut key = job;
            // the path up from the job; the root closure has the key `0-0`
            while let Some(c) = self.read(&key) {
                if key == origin {
                    return true;
                }
                if c.prev == key {
                    return false;
                }
                key = c.prev;
            }
            false
        })
    }

    /// Whether some closure of the session exists, in memory or on disk
    pub fn knows_session(&self, session: &str) -> bool {
        let suffix = format!("-{session}");
        if self.map.lock().unwrap().keys().any(|k| k.ends_with(&suffix)) {
            return true;
        }
        self.dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()).is_some_and(|mut files| files.any(|f| f.is_ok_and(|f| f.file_name().to_string_lossy().ends_with(&fs_key(&suffix)))))
    }

    /// The closure in memory, without touching its access time
    fn peek(&self, key: &str) -> Option<LocalClosure> {
        self.map.lock().unwrap().get(key).map(|e| e.lc.clone())
    }

    /// The closure, from memory or else from its file (`readDBRef`). The table is not locked while the file is read: a slow disk (the
    /// flusher writing thousands of files) must not stop the threads that only need what is in memory.
    pub fn read(&self, key: &str) -> Option<LocalClosure> {
        if let Some(e) = self.map.lock().unwrap().get_mut(key) {
            e.last_access = Instant::now();
            return Some(e.lc.clone());
        }
        let text = std::fs::read_to_string(self.dir.as_ref()?.join(fs_key(key))).ok()?;
        let s: Stored = serde_json::from_str(&text).ok()?;
        let lc = LocalClosure { session: s.session, clos: s.clos, prev: s.prev, local_log: LogB::from(s.log), collected: s.collected.map(|c| c.into_iter().map(LogB::from).collect()), source: s.source, evar: None, live: false, caller: s.caller, visits: 1, cont: None, jobs: s.jobs };
        // someone may have written it while the file was read: that one is newer than the file
        let mut map = self.map.lock().unwrap();
        let e = map.entry(key.to_string()).or_insert(Entry { lc, last_access: Instant::now() });
        e.last_access = Instant::now();
        Some(e.lc.clone())
    }

    pub fn write(&self, key: String, mut lc: LocalClosure) {
        // the count is of the table, not of the closure that is written: jobs may have counted it since it was read
        if let Some(current) = self.read(&key) {
            lc.jobs = current.jobs;
        }
        if self.dir.is_some() {
            self.dirty.lock().unwrap().closures.insert(key.clone());
        }
        self.map.lock().unwrap().insert(key, Entry { lc, last_access: Instant::now() });
    }

    /// Reads a closure and writes it again in one step: the visits of the same point of a program can be concurrent (the
    /// calls of a loop, the answers that arrive while it goes on)
    fn visit<T>(&self, key: &str, f: impl FnOnce(Option<&LocalClosure>) -> (LocalClosure, T)) -> T {
        self.read(key); // it is loaded from its file if it is not in memory
        let mut map = self.map.lock().unwrap();
        let (lc, r) = f(map.get(key).map(|e| &e.lc));
        if self.dir.is_some() {
            self.dirty.lock().unwrap().closures.insert(key.to_string());
        }
        map.insert(key.to_string(), Entry { lc, last_access: Instant::now() });
        r
    }

    fn update<T>(&self, key: &str, f: impl FnOnce(&mut LocalClosure) -> T) -> Option<T> {
        self.map.lock().unwrap().get_mut(key).map(|e| f(&mut e.lc))
    }

    /// Leaves a closure without subscription: nothing else is expected there. A later message for it replays the log from
    /// an ancestor that is alive
    pub(crate) fn release(&self, key: &str) {
        let ev = self.update(key, |lc| {
            lc.live = false;
            lc.evar.take()
        });
        // outside the lock: the node that waited can become quiet and run hooks
        if let Some(ev) = ev.flatten() {
            ev.clean();
        }
    }

    /// The keys of the closures in memory, sorted (to debug and to compare with Haskell)
    pub fn keys(&self) -> Vec<String> {
        let mut ks: Vec<String> = self.map.lock().unwrap().keys().cloned().collect();
        ks.sort();
        ks
    }

    /// The policy asks a `job` to write before going on
    pub fn flush_on_job(&self) -> bool {
        self.policy.lock().unwrap().flush_on_job
    }

    /// How many closures have been serialised and written to disk so far
    pub fn serialised(&self) -> usize {
        self.serialised.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many closures are in memory
    pub fn cached(&self) -> usize {
        self.map.lock().unwrap().len()
    }
}

impl Drop for Closures {
    fn drop(&mut self) {
        self.flush();
    }
}

/// The file name of a key. A key may contain `host:port`, and Windows does not accept `:`, among other characters, in a
/// file name: there they are written as `%` and their code. Elsewhere the name is the key.
fn fs_key(key: &str) -> String {
    if cfg!(windows) {
        escape_file_name(key)
    } else {
        key.to_string()
    }
}

fn escape_file_name(key: &str) -> String {
    key.chars().map(|c| if c < ' ' || "<>:\"/\\|?*%".contains(c) { format!("%{:02X}", c as u32) } else { c.to_string() }).collect()
}

/// Written to a temporary file and renamed: a node killed while writing leaves the previous version
fn write_atomically(file: &std::path::Path, text: &str) {
    // a name of its own for each write: two threads flushing at once must not share the temporary file
    let tmp = file.with_file_name(format!(".{}.{}.tmp", file.file_name().unwrap().to_string_lossy(), gen_new_id()));
    let f = std::fs::File::create(&tmp).expect("write closure");
    std::io::Write::write_all(&mut &f, text.as_bytes()).expect("write closure");
    f.sync_all().expect("write closure");
    drop(f);
    // on Windows a rename fails while another thread has the target open: it is tried again
    let mut tries = 0;
    while let Err(e) = std::fs::rename(&tmp, file) {
        tries += 1;
        assert!(cfg!(windows) && tries < 100, "write closure: {e}");
        std::thread::sleep(Duration::from_millis(10));
    }
    // the rename is durable only when the directory is synced. On Unix a directory can be opened as a file and fsynced;
    // on Windows `File::open` refuses directories (os error 5), so there we fall back to flushing what the OS has buffered
    #[cfg(unix)]
    {
        std::fs::File::open(file.parent().expect("write closure")).and_then(|d| d.sync_all()).expect("write closure");
    }
}

/// The closure table of the node; created the first time
pub(crate) fn closures(ctx: &mut Ctx) -> Arc<Closures> {
    if let Some(c) = ctx.get::<Arc<Closures>>() {
        return (*c).clone();
    }
    let c = Arc::new(Closures::default());
    ctx.set(c.clone());
    c
}

pub fn get_closures() -> Trans<Arc<Closures>> {
    Trans::new(|ctx| Some(closures(ctx)))
}

/// Leaves the log as what has to be replayed: the first fragment is parsed and the rest waits for the next
/// continuation points (`setLogFromFile`). The paths of a `Collect` are replayed one after the other, the oldest
/// first, each one in this thread (`firstFragment`).
fn set_log_from_file(logs: Vec<Fragment>) -> Trans<()> {
    let Some((first, rest)) = logs.split_first() else { return once(()) };
    let rest = rest.to_vec();
    // a single path goes on in this same thread: a loop would run the whole replay in a copy of the state, and what the replay
    // registers (the `on_finish` of `teleport`) would never reach the thread that ends
    let paths = match first {
        Fragment::Text(s) => once(s.clone()),
        Fragment::Collect(ps) => for_(ps.iter().rev().cloned().collect::<Vec<_>>()),
    };
    tdo! {
        [rest]
        let path = paths.clone();
        Trans::new(move |ctx| {
            set_parse_string(&path).run(ctx);
            ctx.log.recover = true;
            ctx.log.rest_log = rest.clone();
            Some(())
        })
    }
}

/// What the reader of a continuation point does when it receives a message (`receive1`). `is_teleport` is true when the point
/// is the one of a `teleport` (it has no name): only then the session of the responses is adopted; the named points (`minput`)
/// keep theirs.
///
/// The points of the arrival of the request in the called node (the second) and of the return in the calling node (the fourth)
/// are read once: both have a closure to respond to and are created in a replay. The others stay active.
fn receive1(is_teleport: bool, ev: EVar<Message>, key: String) -> Trans<()> {
    // the state on entry: the first point of a call is the one of the caller that is not in a replay
    let on_entry = Trans::new(|ctx| {
        let once = ctx.get::<ClosToRespond>().is_some() && ctx.log.recover;
        // a call to the own node has the sessions already equal: there is nothing to adopt
        let first_of_call = ctx.get::<Connection>().map(|c| c.calling && !matches!(*c.kind.lock().unwrap(), Some(ConnKind::Self_) | None)).unwrap_or(false) && !ctx.log.recover;
        Some((once, first_of_call))
    });
    tdo! {
        [ev, key, on_entry]
        let (once, first_of_call) = on_entry.clone();
        let m = Trans::new({ let ev = ev.clone(); move |ctx| (if once { read_evar1(&ev) } else { read_evar(&ev) }).run(ctx) });
        take_message(is_teleport && first_of_call, ev, key, m)
    }
}

/// What the continuation point does with the message that it got: the connection, the closure to respond to and the headers
/// go to the state, and the log of the message is what is replayed. With `adopt_session`, the endpoints that follow are
/// created in the session of the remote closure that answered: the names of the endpoints are the same in all the nodes,
/// and so must be their sessions
fn take_message(adopt_session: bool, ev: EVar<Message>, key: String, m: Message) -> Trans<()> {
    let logs = m.logs.clone();
    // a request of another node arrives at the root closure, from the network or from the storage (a job that is launched
    // again): the execution goes on in the session of the caller (see `caller_session`). The web sessions are not adopted
    let request_of_node = key == CLOS0 && m.session.contains('~');
    let prelude = Trans::new(move |ctx| {
        if m.last {
            // each visit of a run expects its own final message: the subscription is removed when the last one arrives
            let last_visit = closures(ctx).update(&key, |lc| {
                if lc.visits > 1 {
                    lc.visits -= 1;
                    return false;
                }
                lc.evar = None;
                true
            });
            if last_visit.unwrap_or(true) {
                ev.clean();
            }
            // the finish of the called node (`notify_calling_node`) carries no log: there is nothing to continue with
            if m.logs.is_empty() {
                return None;
            }
        }
        if let Some(c) = &m.conn {
            let own = ctx.get::<Connection>().expect("receive1: no connection");
            ctx.set(Connection { calling: own.calling, ..c.clone() });
        }
        if let Some(r) = &m.to_respond {
            ctx.set(r.clone());
        }
        if let Some(h) = &m.headers {
            ctx.set(h.clone());
        }
        if request_of_node {
            let prev = ctx.get::<PrevClos>().expect("receive1");
            ctx.set(PrevClos { new_session: Some(m.session.clone()), ..(*prev).clone() });
        }
        // a closure within an applicative term can not be the last one: the other term would not be resolved
        if m.from_remote {
            let app = ctx.get::<PrevClos>().expect("receive1").is_applicativ;
            if !app {
                let conn_id = ctx.get::<Connection>().expect("receive1: no connection").id;
                set_last_closure_for_connection(conn_id, k_local_clos(&m.session, &m.clos)).run(ctx);
            }
            if adopt_session {
                let prev = ctx.get::<PrevClos>().expect("receive1");
                ctx.set(PrevClos { new_session: Some(m.session.clone()), ..(*prev).clone() });
            }
        }
        Some(())
    });
    tdo! {
        [logs]
        prelude.clone();
        set_log_from_file(logs.clone())
    }
}

/// Stores the continuation under `name` (or the hash of the path) and waits for messages. In normal execution the
/// computation ends here (`empty`); in a replay it injects the next fragment of the log. To go on in normal
/// execution, use `endpoint_here`.
pub fn endpoint(name: Option<String>) -> Trans<()> {
    endpoint_with(name, once(()), false)
}

/// `endpoint` that counts as a job that never ends, so that its closure and the path to it are stored: the one of a request,
/// that can arrive after a restart (`endpointPinned`)
pub fn endpoint_pinned(name: Option<String>) -> Trans<()> {
    endpoint_with(name, once(()), true)
}

/// `endpoint`, running `on_subscribe` if this visit is the one that subscribes to the point: of the concurrent visits of
/// the same point only one does
pub(crate) fn endpoint_with(name: Option<String>, on_subscribe: Trans<()>, pin: bool) -> Trans<()> {
    Trans::new(move |ctx| {
        let log = ctx.log.clone();
        let clos_name = name.clone().unwrap_or_else(|| log.hash.to_string());
        let prev = ctx.get::<PrevClos>().expect("endpoint: use first_cont to start distributed computing");
        let session = prev.new_session.clone().unwrap_or_else(|| get_sess_closure(&prev.prev).0);
        let key = k_local_clos(&session, &clos_name);
        ctx.log = Log { part_log: LogB::default(), ..log.clone() };

        // the first teleport of a `run_at` in the called side: remember who called, to respond after a restart
        let caller = ctx.get::<Connection>().and_then(|c| {
            let is_self = matches!(*c.kind.lock().unwrap(), Some(ConnKind::Self_) | None);
            if log.recover && !c.calling && !is_self { c.remote_node.lock().unwrap().clone() } else { None }
        });
        let node = ctx.node.clone();
        // a concurrent visit of this point that finds it active goes on to send its call: the reader has to be there by
        // then, or the answer is lost. So the visits pass one at a time until the subscription is done
        let table = closures(ctx);
        let subscribing = table.subscribing.lock().unwrap_or_else(|e| e.into_inner());
        // an active endpoint that a run (not a replay) visits again keeps its single subscription: another one would run
        // its continuation twice for each message. The visits are counted in `visits`
        let (closure, reused, subscribes, is_new) = table.visit(&key, |existing| {
            let Some(lc) = existing else {
                let closure = LocalClosure {
                    session: session.clone(),
                    clos: clos_name.clone(),
                    prev: prev.prev.clone(),
                    local_log: log.part_log.clone(),
                    collected: None,
                    source: None,
                    evar: Some(EVar::new()),
                    live: true,
                    caller,
                    visits: 1,
                    cont: Some(node.clone()),
                    jobs: 0,
                };
                return (closure.clone(), (closure, false, true, true));
            };
            let subscribe = |lc: LocalClosure| LocalClosure { evar: Some(EVar::new()), live: true, visits: 1, cont: Some(node.clone()), ..lc };
            let (mut reused, mut subscribes) = (false, false);
            let mut subscribe = |lc| {
                subscribes = true;
                subscribe(lc)
            };
            let closure = if log.part_log.is_null() {
                // two consecutive endpoints: it is reused
                if lc.evar.is_some() { lc.clone() } else { subscribe(lc.clone()) }
            } else {
                // in a `collectc` every visit adds its path to those of the closure
                let (local_log, collected) = if log.recover {
                    (lc.local_log.clone(), lc.collected.clone())
                } else if prev.is_collect {
                    (log.part_log.clone(), Some(std::iter::once(lc.local_log.clone()).chain(lc.collected.clone().into_iter().flatten()).collect()))
                } else {
                    (log.part_log.clone(), None)
                };
                if lc.evar.is_some() && !log.recover {
                    // the endpoint is active: it keeps its subscription, but the response to send is the one of this visit
                    reused = true;
                    LocalClosure { local_log, collected, visits: lc.visits + 1, ..lc.clone() }
                } else {
                    subscribe(LocalClosure { local_log, collected, ..lc.clone() })
                }
            };
            // a replay that returns to a point whose continuation is still alive does not replace it: the messages
            // for the point must reach the continuation of the execution that created it, and the order to kill what hangs
            // from it, which can arrive after other calls to the same point, must not reach them
            let stored = if log.recover && lc.live { LocalClosure { evar: lc.evar.clone(), live: lc.live, cont: lc.cont.clone(), ..closure.clone() } } else { closure.clone() };
            (stored, (closure, reused, subscribes, false))
        });
        // a pinned endpoint that subscribes is needed (not in a replay, where the count is the one that was stored)
        if pin && (is_new || (subscribes && !log.recover && !log.part_log.is_null())) {
            table.add_job_ref(&key, 1);
        }
        if subscribes {
            on_subscribe.run(ctx);
        }
        ctx.set(PrevClos { prev: key.clone(), new_session: None, preserve_path: true, ..(*prev).clone() });
        // in a `collectc` the stored closure keeps the paths of all the visits (to replay them all after a restart), but what this
        // visit sends is its own path (when it has one: two consecutive endpoints reuse the closure as it is)
        let own = if prev.is_collect && !log.recover && !log.part_log.is_null() { LocalClosure { local_log: log.part_log.clone(), collected: None, ..closure.clone() } } else { closure.clone() };
        ctx.set(Visit(own));

        let inject_next = inject_next_segment(log.clone(), closure.clone());
        // subscribing gives no result: the continuation waits for the messages
        let received = if reused { None } else { receive1(name.is_none(), closure.evar.clone().unwrap(), key.clone()).run(ctx) };
        drop(subscribing);
        // as `receive <|> inject_next`
        if !reused && ctx.mode == Mode::Remote {
            return received;
        }
        received.or_else(|| inject_next.run(ctx))
    })
}

/// `endpoint` followed by "go on only in normal execution": in a replay the computation stops here, because it
/// goes on through the message that it injects
pub fn endpoint_here() -> Trans<()> {
    here_after(endpoint(None))
}

/// `endpoint_here` for an endpoint that can be reached after a restart (see `endpoint_pinned`)
pub fn endpoint_pinned_here() -> Trans<()> {
    here_after(endpoint_pinned(None))
}

fn here_after(endpoint: Trans<()>) -> Trans<()> {
    Trans::new(move |ctx| {
        let recover = ctx.log.recover;
        or(endpoint.clone(), Trans::new(move |_| (!recover).then_some(()))).run(ctx)
    })
}

fn inject_next_segment(log: Log, closure: LocalClosure) -> Trans<()> {
    Trans::new(move |ctx| {
        let first = log.rest_log.first()?;
        let isw = matches!(first, Fragment::Text(s) if s.starts_with("w/"));
        if log.recover && !isw {
            let msg = Message {
                last: false,
                logs: log.rest_log.clone(),
                session: closure.session.clone(),
                clos: closure.clos.clone(),
                from_remote: false,
                conn: None,
                to_respond: None,
                headers: None,
            };
            closure.evar.clone().unwrap().write(msg);
            ctx.log.part_log = LogB::default();
            ctx.log.rest_log = log.rest_log[1..].to_vec();
        }
        // leave_to_alternative
        if log.recover {
            if !isw {
                return None;
            }
            let mode = ctx.mode;
            set_parse_string(&first.as_text()[2..]).run(ctx);
            ctx.mode = mode;
            // the hash advances as the execution that wrote the "w/" did: the statement that was skipped (the `local` of the teleport
            // that sent the request, which began at this endpoint) is not replayed, so its steps must be applied here: in an
            // applicative the term (see `add_wait` in `logged`), if not, the execution of the statement and its wait. Otherwise the
            // endpoints of the alternative that follows get names different from those that the node that wrote the log gave
            let hash = if ctx.is_applicative { hash_step(log.hash, HASH_TERM) } else { hash_step(hash_step(log.hash, HASH_EXEC), HASH_WAIT) };
            ctx.log = Log { recover: true, part_log: LogB::default(), rest_log: log.rest_log[1..].to_vec(), hash, ..ctx.log.clone() };
        } else {
            ctx.log = Log {
                part_log: LogB::from("w/"),
                rest_log: log.rest_log[1..].to_vec(),
                hash: hash_step(log.hash, HASH_WAIT),
                ..log.clone()
            };
        }
        None
    })
}

/// The first continuation point of a distributed program: closure 0 (`firstCont`, `firstEndpoint`)
pub fn first_cont() -> Trans<()> {
    Trans::new(|ctx| {
        ctx.set(PrevClos::default());
        let ev = EVar::new();
        let log = ctx.log.clone();
        closures(ctx).write(
            CLOS0.into(),
            LocalClosure {
                session: "0".into(),
                clos: "0".into(),
                prev: CLOS0.into(),
                local_log: log.part_log,
                collected: None,
                source: None,
                evar: Some(ev.clone()),
                live: true,
                caller: None,
                visits: 1,
                cont: Some(ctx.node.clone()),
                // the root is not counted by `add_job_ref`: it is always stored
                jobs: 1,
            },
        );
        receive1(false, ev, CLOS0.into()).run(ctx)
    })
}

/// Sends a log to a live continuation point (`sendToClosure`)
pub fn send_to_closure(table: &Closures, session: &str, clos: &str, logs: Vec<Fragment>, last: bool) {
    let key = k_local_clos(session, clos);
    let lc = table.read(&key).unwrap_or_else(|| panic!("request received for non existent closure {key}"));
    let ev = lc.evar.unwrap_or_else(|| panic!("no EVar in closure {key}"));
    ev.write(Message { last, logs, session: session.into(), clos: clos.into(), from_remote: true, conn: None, to_respond: None, headers: None });
}

/// The last closure reached in a connection, to route the next messages (`setLastClosureForConnection`)
pub fn set_last_closure_for_connection(conn_id: usize, key: String) -> Trans<()> {
    set_index_rdata(conn_id, key)
}

pub fn get_last_closure_for_connection(conn_id: usize) -> Trans<String> {
    Trans::new(move |ctx| get_index_rdata::<usize, String>(conn_id).run(ctx)?)
}

/// The fragments of the path from `remclos` (not included) to `prevclos`, which are sent to the other node so that
/// it rebuilds the state (`getClosureLogFrom`)
pub fn get_closure_log_from(table: &Closures, prevclos: &str, remclos: &str) -> Vec<Fragment> {
    if prevclos == CLOS0 || prevclos == remclos {
        return Vec::new();
    }
    let reg = table.read(prevclos).unwrap_or_else(|| panic!("closure not found in DB: {prevclos}"));
    let mut log = get_closure_log_from(table, &reg.prev, remclos);
    log.push(reg.fragment());
    log
}

/// The closure as the last endpoint of this computation left it. The stored one is shared by the concurrent visits of the
/// same point, and has the log of the latest of them: what a computation sends is its own.
#[derive(Clone)]
pub(crate) struct Visit(pub LocalClosure);

/// `get_closure_log_from` the closure `prevclos` of this computation
pub(crate) fn log_to_send(ctx: &Ctx, table: &Closures, prevclos: &str, remclos: &str) -> Vec<Fragment> {
    match ctx.get::<Visit>() {
        Some(v) if prevclos != CLOS0 && prevclos != remclos && k_local_clos(&v.0.session, &v.0.clos) == prevclos => {
            let mut log = get_closure_log_from(table, &v.0.prev, remclos);
            log.push(v.0.fragment());
            log
        }
        _ => get_closure_log_from(table, prevclos, remclos),
    }
}

/// The log needed to reach a closure from the nearest ancestor whose continuation is alive, and that ancestor
/// (`getClosureLog`). A closure that was alive is its own ancestor.
pub fn get_closure_log(table: &Closures, session: &str, clos: &str) -> (Vec<Fragment>, LocalClosure) {
    let key = k_local_clos(session, clos);
    let reg = table.read(&key).unwrap_or_else(|| panic!("closure not found in DB: {key}"));
    if reg.live {
        return (Vec::new(), reg);
    }
    let (psession, pclos) = get_sess_closure(&reg.prev);
    let (mut log, ancestor) = get_closure_log(table, &psession, &pclos);
    log.push(reg.fragment());
    (log, ancestor)
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_names_have_no_characters_that_windows_rejects() {
        assert_eq!(super::escape_file_name("0-localhost:8000"), "0-localhost%3A8000");
        assert_eq!(super::escape_file_name("a%3A"), "a%253A");
        assert_eq!(super::escape_file_name("x570626443-k3Qz_9a~"), "x570626443-k3Qz_9a~");
    }

    /// Two threads that write and remove the same job and flush at once: when they are done, the disk has to say what the
    /// table says (without the lock of `flush` a job removed by one is written again by the other)
    #[test]
    fn concurrent_flushes_leave_the_disk_as_the_table() {
        use super::{Closures, Job};
        let dir = std::env::temp_dir().join(format!("tr-flush-{}", crate::gen_new_id()));
        let table = std::sync::Arc::new(Closures::open(&dir));
        let node = crate::node::create_node("localhost", 1);
        let job = |closure: &str| Job { closure: closure.to_string(), node: node.clone(), error: None, scoped: false, sent: None };
        // one thread only writes the job and flushes, the other only removes it and flushes
        let writer = { let (table, job) = (table.clone(), job("0-0")); std::thread::spawn(move || for _ in 0..300 { table.write_job(job.clone()); table.flush(); }) };
        let remover = { let table = table.clone(); std::thread::spawn(move || for _ in 0..300 { table.remove_job("0-0"); table.flush(); }) };
        let threads = vec![writer, remover];
        for t in threads {
            t.join().unwrap();
        }
        table.flush();
        let on_disk = |t: &Closures| t.jobs_for(&node).into_iter().map(|j| j.closure).collect::<Vec<_>>();
        assert_eq!(on_disk(&Closures::open(&dir)), on_disk(&table));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
