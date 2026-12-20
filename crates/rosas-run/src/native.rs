//! The host module `rosas_native`: the whole Colibri-to-Rune surface.
//!
//! * `send(line)`: one NDJSON `HostCommand` for Rune.
//! * `next_event() -> str`: JSON of the next event; waits through `Ctx::run_async`.
//! * `try_next_event() -> str`: the same without waiting; "" when no event is queued.
//! * `wake()`: pushes a synthetic `{"type":"wake"}` event into the same channel, so a coroutine
//!   that changed state can end the app loop's wait without a UI event.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use colibri_runtime::{Ctx, Error, Vm};
use rosas_embed::{EmbedEvent, EmbedHandle, HeadlessEmbed, HostCommand, TreeOp};
use rune::Env;

use crate::tray::{MockTray, TrayBackend};

/// Map of open secondary headless embeds keyed by window id.
pub type SecondaryMap = Rc<RefCell<HashMap<String, Rc<RefCell<HeadlessEmbed>>>>>;

/// What the event channel carries: a Rune event, a secondary-window event, a tray event, or a wake-up.
#[derive(Debug)]
pub enum Incoming {
    Rune(EmbedEvent),
    Secondary { window: String, event: EmbedEvent },
    Tray(rune::TrayEvent),
    Wake,
}

/// How far the program is behind on events, for the headless driver (`Headless::settle`): the
/// program is caught up when everything that was put into the channel has been taken out by
/// `next_event` and it is waiting in `next_event` again.
#[derive(Default)]
pub struct Counters {
    /// Events and wake-ups put into the channel.
    pub incoming: AtomicUsize,
    /// Events `next_event` has returned (counted on the `Vm` thread, after the wait).
    pub taken: AtomicUsize,
    /// Whether the program is inside `next_event`.
    pub waiting: AtomicBool,
}

impl Counters {
    pub fn caught_up(&self) -> bool {
        self.waiting.load(Ordering::SeqCst)
            && self.incoming.load(Ordering::SeqCst) == self.taken.load(Ordering::SeqCst)
    }
}

/// One command the program sent, as the headless backend saw it (for tests).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// `replace_tree`, `patch`, ...
    pub cmd: String,
    /// For a `patch`: the kind of each op, in order (`create`, `set_text`, `remove`, ...).
    pub ops: Vec<&'static str>,
}

fn op_name(op: &TreeOp) -> &'static str {
    match op {
        TreeOp::Clear => "clear",
        TreeOp::SetRoot { .. } => "set_root",
        TreeOp::Create { .. } => "create",
        TreeOp::SetKey { .. } => "set_key",
        TreeOp::SetProps { .. } => "set_props",
        TreeOp::PatchProps { .. } => "patch_props",
        TreeOp::SetText { .. } => "set_text",
        TreeOp::SetValue { .. } => "set_value",
        TreeOp::SetChildren { .. } => "set_children",
        TreeOp::InsertChild { .. } => "insert_child",
        TreeOp::RemoveChild { .. } => "remove_child",
        TreeOp::MoveChild { .. } => "move_child",
        TreeOp::Remove { .. } => "remove",
        TreeOp::WantRects { .. } => "want_rects",
        TreeOp::Focus { .. } => "focus",
        TreeOp::Blur => "blur",
        TreeOp::ScrollTo { .. } => "scroll_to",
        TreeOp::ScrollIntoView { .. } => "scroll_into_view",
    }
}

fn summarize(cmd: &HostCommand) -> Sent {
    match cmd {
        HostCommand::ReplaceTree { .. } => Sent {
            cmd: "replace_tree".into(),
            ops: Vec::new(),
        },
        HostCommand::Patch { ops } => Sent {
            cmd: "patch".into(),
            ops: ops.iter().map(op_name).collect(),
        },
        HostCommand::PatchAnimated { ops } => Sent {
            cmd: "patch".into(),
            ops: ops.iter().map(op_name).collect(),
        },
        _ => Sent {
            cmd: "other".into(),
            ops: Vec::new(),
        },
    }
}

/// Where `send` goes.
pub enum Sink {
    /// A real window on the main thread, driven through its thread-safe handle.
    Window(EmbedHandle),
    /// A GPU-free runtime that lives on the `Vm` thread (it is not `Send`).
    Headless(Rc<RefCell<HeadlessEmbed>>),
}

/// Everything `rosas_native`'s functions share.
pub struct Backend {
    pub sink: Sink,
    /// Events from Rune, and wake-ups. The receiver is behind a mutex because the wait runs on a
    /// pool thread.
    pub events: Arc<Mutex<Receiver<Incoming>>>,
    /// The sending side of `events`, for `wake()`.
    wake: Sender<Incoming>,
    /// How many `send` calls succeeded (the headless driver waits on this).
    pub sent: Rc<Cell<usize>>,
    /// What the headless sink received, in order (empty for a window).
    pub log: Rc<RefCell<Vec<Sent>>>,
    /// For each entry of `log`: was it a `patch_animated`?
    pub animated: Rc<RefCell<Vec<bool>>>,
    closed: Rc<Cell<bool>>,
    /// Event bookkeeping (see [`Counters`]); the sender of `events` must call `incoming += 1`.
    pub counters: Arc<Counters>,
    /// System tray backend (real `rune::Tray` for windows, `MockTray` for headless tests).
    pub tray: Rc<RefCell<TrayBackend>>,
    /// Headless tray snapshot when backed by `Sink::Headless`.
    pub mock_tray: Option<Rc<RefCell<MockTray>>>,
    /// Open secondary headless windows (empty for `Sink::Window`).
    pub secondary: SecondaryMap,
    /// Sender for injecting synthetic events (used by headless tray and window tests).
    pub tx: Sender<Incoming>,
}

impl Backend {
    /// `events` and `tx` are the two ends of one channel; Rune's `set_on_event` callback sends
    /// `Incoming::Rune` into it.
    pub fn new(
        sink: Sink,
        events: Receiver<Incoming>,
        tx: Sender<Incoming>,
        counters: Arc<Counters>,
    ) -> Backend {
        let (tray, mock_tray) = match &sink {
            Sink::Window(_) => (
                TrayBackend::Window {
                    tray: None,
                    tx: tx.clone(),
                    counters: Arc::clone(&counters),
                },
                None,
            ),
            Sink::Headless(_) => {
                let mock = Rc::new(RefCell::new(MockTray::default()));
                (TrayBackend::Headless(Rc::clone(&mock)), Some(mock))
            }
        };
        Backend {
            counters,
            sink,
            events: Arc::new(Mutex::new(events)),
            wake: tx.clone(),
            sent: Rc::new(Cell::new(0)),
            log: Rc::new(RefCell::new(Vec::new())),
            animated: Rc::new(RefCell::new(Vec::new())),
            closed: Rc::new(Cell::new(false)),
            tray: Rc::new(RefCell::new(tray)),
            mock_tray,
            secondary: Rc::new(RefCell::new(HashMap::new())),
            tx,
        }
    }
}

fn encode_secondary_event(window: &str, event: &EmbedEvent) -> String {
    if matches!(event, EmbedEvent::Unmounted) {
        return serde_json::json!({
            "type": "window_closed",
            "window": window,
        })
        .to_string();
    }
    let Ok(raw) = rosas_embed::encode_event_json(event) else {
        return serde_json::json!({
            "type": "error",
            "window": window,
            "message": "failed to encode secondary window event",
        })
        .to_string();
    };
    let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return raw;
    };
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "window".to_string(),
            serde_json::Value::String(window.to_string()),
        );
    }
    val.to_string()
}

fn encode_tray_event(event: &rune::TrayEvent) -> String {
    match event {
        rune::TrayEvent::Activate { .. } => r#"{"type":"tray_activate"}"#.to_string(),
        rune::TrayEvent::Menu(id) => serde_json::json!({
            "type": "tray_menu",
            "item_id": id,
        })
        .to_string(),
        rune::TrayEvent::MenuOpened => r#"{"type":"tray_menu_opened"}"#.to_string(),
        rune::TrayEvent::HostChanged(shown) => serde_json::json!({
            "type": "tray_host",
            "shown": shown,
        })
        .to_string(),
        _ => r#"{"type":"tray_other"}"#.to_string(),
    }
}

const UNMOUNTED: &str = r#"{"type":"unmounted"}"#;
const WAKE: &str = r#"{"type":"wake"}"#;

/// Registers `rosas_native` into `vm`. Must happen before a program is loaded.
pub fn register(vm: &mut Vm, backend: Backend) -> Result<(), Error> {
    let Backend {
        sink,
        events,
        wake,
        sent,
        log,
        animated,
        closed,
        counters,
        tray,
        mock_tray: _,
        secondary,
        tx,
    } = backend;
    let mut module = vm.module("rosas_native");
    let events_for_try = Arc::clone(&events);

    let sent_count = Rc::clone(&sent);
    let sink_for_send = match &sink {
        Sink::Window(h) => Sink::Window(h.clone()),
        Sink::Headless(e) => Sink::Headless(Rc::clone(e)),
    };
    module.register_fn("send", move |line: String| -> Result<(), String> {
        if let Some(res) = tray.borrow_mut().dispatch(&line) {
            res?;
            sent_count.set(sent_count.get() + 1);
            return Ok(());
        }
        let result = match &sink_for_send {
            Sink::Window(handle) => rosas_embed::dispatch_ndjson_line(handle, &line).map(|_| ()),
            Sink::Headless(embed) => rosas_embed::parse_command_json(line.trim()).and_then(|cmd| {
                let summary = summarize(&cmd);
                let was_animated = matches!(cmd, HostCommand::PatchAnimated { .. });
                embed.borrow_mut().dispatch(cmd)?;
                log.borrow_mut().push(summary);
                animated.borrow_mut().push(was_animated);
                Ok(())
            }),
        };
        result.map_err(|e| e.to_string())?;
        sent_count.set(sent_count.get() + 1);
        Ok(())
    })?;

    let wake_counters = Arc::clone(&counters);
    module.register_fn("next_event", move |ctx: &mut Ctx| -> String {
        if closed.get() {
            return UNMOUNTED.to_string();
        }
        let events = Arc::clone(&events);
        counters.waiting.store(true, Ordering::SeqCst);
        // Blocks a pool thread, not the Vm: other coroutines run meanwhile.
        let event =
            ctx.run_async(move || events.lock().unwrap_or_else(|p| p.into_inner()).recv().ok());
        counters.waiting.store(false, Ordering::SeqCst);
        counters.taken.fetch_add(1, Ordering::SeqCst);
        match event {
            Some(Incoming::Rune(EmbedEvent::Unmounted)) | None => {
                closed.set(true);
                UNMOUNTED.to_string()
            }
            Some(Incoming::Wake) => WAKE.to_string(),
            Some(Incoming::Secondary { window, event }) => encode_secondary_event(&window, &event),
            Some(Incoming::Tray(ev)) => encode_tray_event(&ev),
            Some(Incoming::Rune(event)) => rosas_embed::encode_event_json(&event)
                .unwrap_or_else(|e| format!(r#"{{"type":"error","message":"{e}"}}"#)),
        }
    })?;

    // The same without waiting: the next event if one is already queued, else "" (so the app
    // loop can handle a burst of events, pointer moves for instance, before rendering once).
    let try_events = Arc::clone(&events_for_try);
    let try_counters = Arc::clone(&wake_counters);
    module.register_fn("try_next_event", move || -> String {
        let next = try_events
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .try_recv()
            .ok();
        let Some(event) = next else {
            return String::new();
        };
        try_counters.taken.fetch_add(1, Ordering::SeqCst);
        match event {
            Incoming::Rune(EmbedEvent::Unmounted) => UNMOUNTED.to_string(),
            Incoming::Wake => WAKE.to_string(),
            Incoming::Secondary { window, event } => encode_secondary_event(&window, &event),
            Incoming::Tray(ev) => encode_tray_event(&ev),
            Incoming::Rune(event) => rosas_embed::encode_event_json(&event)
                .unwrap_or_else(|e| format!(r#"{{"type":"error","message":"{e}"}}"#)),
        }
    })?;

    let wake_counters_for_win = Arc::clone(&wake_counters);
    module.register_fn("wake", move || {
        // A closed channel means the program is ending; nobody is left to wake.
        wake_counters.incoming.fetch_add(1, Ordering::SeqCst);
        let _ = wake.send(Incoming::Wake);
    })?;

    // Secondary windows: `open_window`, `close_window`, `send_to`.
    let open_sink = match &sink {
        Sink::Window(h) => Some(h.clone()),
        Sink::Headless(_) => None,
    };
    let open_sec = Rc::clone(&secondary);
    let open_tx = tx.clone();
    let open_counters = Arc::clone(&wake_counters_for_win);
    module.register_fn(
        "open_window",
        move |id: String, title: String, w: f64, h: f64| -> Result<(), String> {
            let size = (w as f32, h as f32);
            if let Some(handle) = &open_sink {
                let ev_tx = open_tx.clone();
                let ev_counters = Arc::clone(&open_counters);
                let win_id = id.clone();
                handle.open_secondary(id, title, size, move |event| {
                    ev_counters.incoming.fetch_add(1, Ordering::SeqCst);
                    let _ = ev_tx.send(Incoming::Secondary {
                        window: win_id.clone(),
                        event,
                    });
                })
            } else {
                let mut map = open_sec.borrow_mut();
                if map.contains_key(&id) {
                    return Err(format!("window `{id}` is already open"));
                }
                let embed = HeadlessEmbed::new(size, Env::new(true, 1.0));
                let ev_tx = open_tx.clone();
                let ev_counters = Arc::clone(&open_counters);
                let win_id = id.clone();
                embed.set_on_event(move |event| {
                    ev_counters.incoming.fetch_add(1, Ordering::SeqCst);
                    let _ = ev_tx.send(Incoming::Secondary {
                        window: win_id.clone(),
                        event,
                    });
                });
                map.insert(id, Rc::new(RefCell::new(embed)));
                Ok(())
            }
        },
    )?;

    let close_sink = match &sink {
        Sink::Window(h) => Some(h.clone()),
        Sink::Headless(_) => None,
    };
    let close_sec = Rc::clone(&secondary);
    let close_tx = tx;
    let close_counters = wake_counters_for_win;
    module.register_fn("close_window", move |id: String| -> Result<(), String> {
        if let Some(handle) = &close_sink {
            handle.close_secondary(&id)
        } else if close_sec.borrow_mut().remove(&id).is_some() {
            close_counters.incoming.fetch_add(1, Ordering::SeqCst);
            let _ = close_tx.send(Incoming::Secondary {
                window: id,
                event: EmbedEvent::Unmounted,
            });
            Ok(())
        } else {
            Err(format!("unknown window `{id}`"))
        }
    })?;

    let send_sink = match &sink {
        Sink::Window(h) => Some(h.clone()),
        Sink::Headless(_) => None,
    };
    let send_sec = secondary;
    let sent_sec = sent;
    module.register_fn(
        "send_to",
        move |id: String, line: String| -> Result<(), String> {
            if let Some(handle) = &send_sink {
                handle
                    .dispatch_secondary_ndjson(&id, &line)
                    .map(|_| ())
                    .map_err(|e| e.to_string())?;
            } else {
                let embed = send_sec
                    .borrow()
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| format!("unknown window `{id}`"))?;
                rosas_embed::parse_command_json(line.trim())
                    .and_then(|cmd| embed.borrow_mut().dispatch(cmd))
                    .map_err(|e| e.to_string())?;
            }
            sent_sec.set(sent_sec.get() + 1);
            Ok(())
        },
    )?;
    Ok(())
}
