//! The same component written twice: as an active object (threads, channels, callbacks) and as a Transient computation.
//!
//! ```text
//! cargo run --offline --example object_vs_component
//! ```
//!
//! The component is a temperature monitor. It receives readings from a sensor (a callback API), receives commands from
//! outside (`set threshold`), keeps a threshold that both of those use, has a background task that reports statistics,
//! and produces a stream of alerts. See `book/OBJECTS-AND-COMPONENTS.md`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use transient_core::*;

// ---- the outside world: a callback API and a source of commands (the same for both versions) ----

type Handler = Arc<dyn Fn(f64) + Send + Sync>;

/// A sensor driver as frameworks offer them: you register a handler and a thread of the driver calls it.
fn sensor_subscribe(handler: Handler) {
    thread::spawn(move || {
        for r in [20.0, 35.0, 25.0, 40.0] {
            thread::sleep(Duration::from_millis(100));
            handler(r);
        }
    });
}

#[derive(Clone, Debug)]
enum Command {
    SetThreshold(f64),
}

#[derive(Clone, Debug, PartialEq)]
enum Alert {
    TooHot(f64),
}

/// An internal function, common to both versions
fn classify(reading: f64, threshold: f64) -> Option<Alert> {
    (reading > threshold).then_some(Alert::TooHot(reading))
}

// ---- version 1: the active object ----

/// Fields: shared variables. Threads: one per activity. Interface: `command`, `on_alert` (push), `next_alert` (pull).
struct MonitorObject {
    threshold: Arc<Mutex<f64>>,
    readings: Arc<AtomicUsize>,
    alert_handlers: Arc<Mutex<Vec<Box<dyn Fn(&Alert) + Send>>>>,
    alerts_rx: Mutex<mpsc::Receiver<Alert>>,
    commands_tx: mpsc::Sender<Command>,
}

impl MonitorObject {
    /// The interface function that starts the processes
    fn start(threshold: f64) -> MonitorObject {
        let threshold = Arc::new(Mutex::new(threshold));
        let readings = Arc::new(AtomicUsize::new(0));
        let handlers: Arc<Mutex<Vec<Box<dyn Fn(&Alert) + Send>>>> = Arc::new(Mutex::new(vec![]));
        let (alerts_tx, alerts_rx) = mpsc::channel::<Alert>();
        let (commands_tx, commands_rx) = mpsc::channel::<Command>();

        // activity 1: readings from the sensor (a callback registered in an external API)
        {
            let (threshold, readings, handlers) = (threshold.clone(), readings.clone(), handlers.clone());
            sensor_subscribe(Arc::new(move |r| {
                readings.fetch_add(1, Ordering::SeqCst);
                if let Some(a) = classify(r, *threshold.lock().unwrap()) {
                    handlers.lock().unwrap().iter().for_each(|h| h(&a)); // push
                    let _ = alerts_tx.send(a); // pull
                }
            }));
        }
        // activity 2: commands, a thread that loops on a channel
        {
            let threshold = threshold.clone();
            thread::spawn(move || {
                while let Ok(Command::SetThreshold(t)) = commands_rx.recv() {
                    *threshold.lock().unwrap() = t;
                }
            });
        }
        // activity 3: statistics
        {
            let readings = readings.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(250));
                println!("  [object]    stats: {} readings so far", readings.load(Ordering::SeqCst));
            });
        }
        MonitorObject { threshold, readings, alert_handlers: handlers, alerts_rx: Mutex::new(alerts_rx), commands_tx }
    }
    fn command(&self, c: Command) {
        let _ = self.commands_tx.send(c);
    }
    fn on_alert(&self, h: impl Fn(&Alert) + Send + 'static) {
        self.alert_handlers.lock().unwrap().push(Box::new(h));
    }
    fn next_alert(&self, timeout: Duration) -> Option<Alert> {
        self.alerts_rx.lock().unwrap().recv_timeout(timeout).ok()
    }
}

fn run_object() -> Vec<Alert> {
    let m = MonitorObject::start(30.0);
    m.on_alert(|a| println!("  [object]    push: {a:?}"));
    thread::sleep(Duration::from_millis(150));
    m.command(Command::SetThreshold(22.0)); // from outside
    let mut out = vec![];
    while let Some(a) = m.next_alert(Duration::from_millis(400)) {
        // pull
        out.push(a);
    }
    let _ = (&m.threshold, &m.readings);
    out
}

// ---- version 2: the Transient component ----

/// The shared variable is a state cell, created before the features so that all of them are born seeing it.
#[derive(Clone)]
struct Threshold(f64);
#[derive(Clone)]
struct Count(usize);

/// Feature 1: every reading of the sensor. Produces an alert, or ends (`stop`) if there is none.
fn readings() -> Trans<Alert> {
    tdo! {
        let r = react1(|cb| sensor_subscribe(cb));
        modify_rstate(|c: Count| Count(c.0 + 1));
        let Threshold(t) = get_rstate::<Threshold>();
        match classify(r, t) {
            Some(a) => once(a),
            None => stop(),
        }
    }
}

/// Feature 2: commands from outside, through a mailbox. Changes the state and ends: it produces no alert.
fn commands() -> Trans<Alert> {
    tdo! {
        let Command::SetThreshold(t) = get_mailbox::<Command>();
        set_rstate(Threshold(t));
        stop()
    }
}

/// Feature 3: statistics, in a thread of its own. It produces no alert either.
fn statistics() -> Trans<Alert> {
    tdo! {
        abduce();
        sleep(Duration::from_millis(250));
        let Count(n) = get_rstate::<Count>();
        lift(move || println!("  [component] stats: {n} readings so far"));
        stop()
    }
}

/// The component: initialization, then the features merged. Its results are its output stream.
fn monitor(threshold: f64) -> Trans<Alert> {
    tdo! {
        new_rstate(Threshold(threshold));
        new_rstate(Count(0));
        readings() | commands() | statistics()
    }
}

fn run_component() -> Vec<Alert> {
    // the consumer is the rest of the program: it receives each alert as it is produced (push and pull are the same here)
    let program = monitor(30.0).and_then(|a| {
        println!("  [component] stream: {a:?}");
        once(a)
    }) | tdo! {
        // the outside world sends a command: any thread can write in the mailbox
        abduce();
        sleep(Duration::from_millis(150));
        lift(|| put_mailbox(Command::SetThreshold(22.0)));
        stop()
    };
    // the stream of a component has no end of its own: the consumer decides how long it listens (here, 700 ms)
    keep_all(collect_for(usize::MAX, Some(Duration::from_millis(700)), program)).remove(0)
}

fn main() {
    println!("active object:");
    let a = run_object();
    println!("transient component:");
    let b = run_component();
    println!("object alerts:    {a:?}\ncomponent alerts: {b:?}");
    assert_eq!(a, b, "both versions must produce the same stream");
    let _ = Command::SetThreshold;
}
