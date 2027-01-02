//! Carries edits to the engine off the UI thread, in order, and brings back
//! what the engine says afterwards.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::audio::{Client, Desktop, Levels, Mixer};

/// How often the engine is asked for news while nothing is being edited.
const IDLE: Duration = Duration::from_secs(1);
/// How often a screen without apps or devices on it reloads everything, to
/// pick up what the mixer state does not carry.
const REPAIR: Duration = Duration::from_secs(5);
/// The longest a run of edits goes without showing what the engine has.
const BUSY: Duration = Duration::from_millis(250);

/// Asks for a full snapshot; not an engine method.
pub const REFRESH: &str = "refresh";

/// Actions that may outlast an ordinary reply. They run beside the mixer
/// commands, so faders keep working meanwhile.
const SLOW: [&str; 6] = [
    "check_update",
    "install_update",
    "launch_update",
    "reset_engine",
    "reset_app",
    "configure_hotkeys",
];

pub fn is_slow(action: &str) -> bool {
    SLOW.contains(&action)
}

pub struct Action {
    pub seq: u64,
    pub method: &'static str,
    pub params: Value,
}

impl Action {
    fn name(&self) -> &str {
        self.params["action"].as_str().unwrap_or_default()
    }

    /// The field a drag keeps replacing, when this is one step of a drag that
    /// sets a complete value. Toggles and relative steps have none.
    fn dragged(&self) -> Option<&'static str> {
        match (self.method, self.name()) {
            ("set_mix_volume" | "set_input_volume", _) => Some("volume"),
            ("set_route", _)
                if self.params["enabled"].is_null() && self.params["muted"].is_null() =>
            {
                Some("send")
            }
            ("desktop", "set_eq") => Some("config"),
            ("desktop", "set_fx") => Some("fx"),
            ("desktop", "set_app_volume") => Some("volume"),
            _ => None,
        }
    }

    /// Whether `next` makes this action pointless: the same control, dragged
    /// further.
    fn superseded_by(&self, next: &Self) -> bool {
        let Some(field) = self.dragged() else {
            return false;
        };
        let target = |action: &Self| {
            let mut params = action.params.clone();
            params[field] = Value::Null;
            params
        };
        self.method == next.method && next.dragged() == Some(field) && target(self) == target(next)
    }

    /// Plain mixer edits show up in the small mixer state.
    fn needs_snapshot(&self) -> bool {
        matches!(self.method, "desktop" | "load_profile" | REFRESH)
    }
}

/// Drop every queued drag step that the very next action replaces.
fn collapse(queue: &mut VecDeque<Action>) {
    let mut kept: VecDeque<Action> = VecDeque::with_capacity(queue.len());
    for action in queue.drain(..) {
        if kept.back().is_some_and(|last| last.superseded_by(&action)) {
            kept.pop_back();
        }
        kept.push_back(action);
    }
    *queue = kept;
}

pub enum View {
    Everything(Box<Desktop>),
    Mixer(Mixer),
}

pub enum Event {
    Reply(String, Value),
    /// A slow action ended.
    Job(String, Result<Value, String>),
    /// Everything sent up to `seq` has been handled, and this is the result.
    Synced {
        seq: u64,
        failures: Vec<(u64, String)>,
        view: Result<View, String>,
    },
}

/// Edits sent and handled, so the window can close without losing the last.
static SENT: AtomicU64 = AtomicU64::new(0);
static HANDLED: AtomicU64 = AtomicU64::new(0);

pub fn next_seq() -> u64 {
    SENT.fetch_add(1, Ordering::AcqRel) + 1
}

/// Wait for edits still queued when the window closes.
pub fn finish() {
    let until = Instant::now() + Duration::from_secs(3);
    while HANDLED.load(Ordering::Acquire) < SENT.load(Ordering::Acquire) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What a layout change looks like in the mixer state: anything here means
/// the rest of the snapshot is out of date too.
fn layout(mixer: &Mixer) -> Value {
    json!([
        mixer.active_profile,
        mixer.profiles,
        mixer
            .inputs
            .iter()
            .map(|i| (&i.id, &i.label))
            .collect::<Vec<_>>(),
        mixer
            .mixes
            .iter()
            .map(|m| (&m.id, &m.label))
            .collect::<Vec<_>>(),
    ])
}

struct Worker {
    client: Client,
    events: mpsc::Sender<Event>,
    /// A screen showing apps or devices wants them fresh every second.
    watching: Arc<AtomicBool>,
    handled: u64,
    failures: Vec<(u64, String)>,
    layout: Value,
    stale: bool,
    loaded: Instant,
    synced: Instant,
}

pub fn spawn(
    client: Client,
    watching: Arc<AtomicBool>,
) -> (mpsc::Sender<Action>, mpsc::Receiver<Event>) {
    let (actions, requests) = mpsc::channel();
    let (events, inbound) = mpsc::channel();
    std::thread::spawn(move || {
        let mut worker = Worker {
            client,
            events,
            watching,
            handled: 0,
            failures: Vec::new(),
            layout: Value::Null,
            stale: true,
            loaded: Instant::now(),
            synced: Instant::now(),
        };
        worker.run(&requests);
    });
    (actions, inbound)
}

impl Worker {
    /// Ends once the window is gone and its last edit is through.
    fn run(&mut self, requests: &mpsc::Receiver<Action>) {
        let mut queue = VecDeque::new();
        let mut open = true;
        self.sync();
        while open {
            match requests.recv_timeout(IDLE) {
                Ok(action) => queue.push_back(action),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => open = false,
            }
            loop {
                queue.extend(requests.try_iter());
                collapse(&mut queue);
                let Some(action) = queue.pop_front() else {
                    break;
                };
                self.perform(action);
                if !queue.is_empty() && self.synced.elapsed() >= BUSY {
                    self.sync();
                }
            }
            if open {
                self.sync();
            }
        }
    }

    fn perform(&mut self, action: Action) {
        let seq = action.seq;
        self.stale |= action.needs_snapshot();
        let name = action.name().to_owned();
        if is_slow(&name) {
            let (client, events) = (self.client.clone(), self.events.clone());
            std::thread::spawn(move || {
                let result = client.call(action.method, action.params);
                let _ = events.send(Event::Job(name, result));
            });
        } else if action.method != REFRESH {
            match self.client.call(action.method, action.params) {
                Ok(Value::Null) => {}
                Ok(value) => {
                    let _ = self.events.send(Event::Reply(name, value));
                }
                Err(error) => self.failures.push((seq, error)),
            }
        }
        self.handled = seq;
        HANDLED.store(seq, Ordering::Release);
    }

    fn sync(&mut self) {
        let age = if self.watching.load(Ordering::Relaxed) {
            // Just under the idle wait, so every quiet pass reloads.
            IDLE / 2
        } else {
            REPAIR
        };
        let mut view = None;
        if !self.stale && self.loaded.elapsed() < age {
            match self.client.state() {
                Ok(mixer) if layout(&mixer) == self.layout => view = Some(Ok(View::Mixer(mixer))),
                // Something changed elsewhere, or the engine went away.
                _ => self.stale = true,
            }
        }
        let view = view.unwrap_or_else(|| {
            let desktop = self.client.snapshot();
            self.stale = desktop.is_err();
            self.loaded = Instant::now();
            desktop.map(|desktop| {
                self.layout = layout(&desktop.mixer);
                View::Everything(Box::new(desktop))
            })
        });
        self.synced = Instant::now();
        let _ = self.events.send(Event::Synced {
            seq: self.handled,
            failures: std::mem::take(&mut self.failures),
            view,
        });
    }
}

/// The meter feed, connected only while a screen shows meters.
#[derive(Default)]
pub struct Meters {
    pub levels: Mutex<Levels>,
    wanted: Mutex<bool>,
    wake: Condvar,
    stream: Mutex<Option<std::os::unix::net::UnixStream>>,
    closed: AtomicBool,
}

impl Meters {
    pub fn spawn(client: Client) -> Arc<Self> {
        let meters = Arc::new(Self::default());
        let feed = meters.clone();
        std::thread::spawn(move || {
            loop {
                let wanted = lock(&feed.wanted);
                drop(
                    feed.wake
                        .wait_while(wanted, |wanted| {
                            !*wanted && !feed.closed.load(Ordering::Acquire)
                        })
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                if feed.closed.load(Ordering::Acquire) {
                    return;
                }
                let result = client.follow_levels(
                    |stream| {
                        *lock(&feed.stream) = Some(stream);
                        // Asked to stop while connecting.
                        *lock(&feed.wanted)
                    },
                    |levels| {
                        if *lock(&feed.wanted) {
                            *lock(&feed.levels) = levels;
                        }
                    },
                );
                *lock(&feed.stream) = None;
                *lock(&feed.levels) = Levels::default();
                if result.is_err() && *lock(&feed.wanted) {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        });
        meters
    }

    /// Start or stop the feed. Stopping closes the connection, which also
    /// wakes a reader waiting through silence.
    pub fn want(&self, want: bool) {
        let mut wanted = lock(&self.wanted);
        if *wanted == want {
            return;
        }
        *wanted = want;
        if want {
            self.wake.notify_all();
        } else {
            *lock(&self.levels) = Levels::default();
            self.hang_up();
        }
    }

    fn hang_up(&self) {
        if let Some(stream) = lock(&self.stream).take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        *lock(&self.wanted) = false;
        self.wake.notify_all();
        self.hang_up();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn a_drag_collapses_to_its_last_value_but_never_across_other_edits() {
    let run = |actions: &[(&'static str, Value)]| -> Vec<u64> {
        let mut queue = actions
            .iter()
            .enumerate()
            .map(|(seq, (method, params))| Action {
                seq: seq as u64,
                method,
                params: params.clone(),
            })
            .collect();
        collapse(&mut queue);
        queue.iter().map(|action| action.seq).collect()
    };
    let send = |mix: &str, send: u8| ("set_route", json!({"input":"mic","mix":mix,"send":send}));
    let eq = |id: &str, gain: i32| {
        (
            "desktop",
            json!({"action":"set_eq","id":id,"config":{"preamp_db":gain}}),
        )
    };
    assert_eq!(run(&[send("a", 1), send("a", 2), send("a", 3)]), [2]);
    assert_eq!(run(&[send("a", 1), send("b", 2), send("a", 3)]), [0, 1, 2]);
    assert_eq!(run(&[eq("x", 1), eq("x", 2), eq("y", 3)]), [1, 2]);
    let profile = ("load_profile", json!({"name":"Calls"}));
    assert_eq!(run(&[send("a", 1), profile, send("a", 3)]), [0, 1, 2]);
    let toggle = || {
        (
            "toggle_route",
            json!({"input":"mic","mix":"a","field":"muted"}),
        )
    };
    assert_eq!(run(&[toggle(), toggle()]), [0, 1]);
    let step = || ("adjust_mix_volume", json!({"mix":"a","delta":5}));
    assert_eq!(run(&[step(), step()]), [0, 1]);
    // A route edit that also switches the cell on is not a drag.
    let on = || {
        (
            "set_route",
            json!({"input":"mic","mix":"a","send":5,"enabled":true}),
        )
    };
    assert_eq!(run(&[on(), send("a", 6)]), [0, 1]);
}
