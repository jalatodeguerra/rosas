//! The host module `rosas_native`: the whole Colibri-to-Rune surface of the M0 spike.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use colibri_runtime::{Ctx, Error, Vm};
use rune_embed::{EmbedEvent, EmbedHandle, HeadlessEmbed};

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
    /// Events from Rune. The receiver is behind a mutex because the wait runs on a pool thread.
    pub events: Arc<Mutex<Receiver<EmbedEvent>>>,
    /// How many `send` calls succeeded (the headless driver waits on this).
    pub sent: Rc<Cell<usize>>,
    closed: Rc<Cell<bool>>,
}

impl Backend {
    pub fn new(sink: Sink, events: Receiver<EmbedEvent>) -> Backend {
        Backend {
            sink,
            events: Arc::new(Mutex::new(events)),
            sent: Rc::new(Cell::new(0)),
            closed: Rc::new(Cell::new(false)),
        }
    }
}

const UNMOUNTED: &str = r#"{"type":"unmounted"}"#;

/// Registers `rosas_native` into `vm`. Must happen before a program is loaded.
pub fn register(vm: &mut Vm, backend: Backend) -> Result<(), Error> {
    let Backend {
        sink,
        events,
        sent,
        closed,
    } = backend;
    let mut module = vm.module("rosas_native");

    let sent_count = Rc::clone(&sent);
    module.register_fn("send", move |line: String| -> Result<(), String> {
        let result = match &sink {
            Sink::Window(handle) => rune_embed::dispatch_ndjson_line(handle, &line).map(|_| ()),
            Sink::Headless(embed) => rune_embed::parse_command_json(line.trim())
                .and_then(|cmd| embed.borrow_mut().dispatch(cmd))
                .map(|_| ()),
        };
        result.map_err(|e| e.to_string())?;
        sent_count.set(sent_count.get() + 1);
        Ok(())
    })?;

    module.register_fn("next_event", move |ctx: &mut Ctx| -> String {
        if closed.get() {
            return UNMOUNTED.to_string();
        }
        let events = Arc::clone(&events);
        // Blocks a pool thread, not the Vm: other coroutines run meanwhile.
        let event =
            ctx.run_async(move || events.lock().unwrap_or_else(|p| p.into_inner()).recv().ok());
        match event {
            Some(EmbedEvent::Unmounted) | None => {
                closed.set(true);
                UNMOUNTED.to_string()
            }
            Some(event) => rune_embed::encode_event_json(&event)
                .unwrap_or_else(|e| format!(r#"{{"type":"error","message":"{e}"}}"#)),
        }
    })?;
    Ok(())
}
