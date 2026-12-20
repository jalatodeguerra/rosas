//! A scripted, GPU-free run of a Colibri program against `HeadlessEmbed`.
//!
//! Everything happens on the calling thread: the `Vm`, the `HeadlessEmbed` and the driver. The
//! program's main runs as a coroutine (`Vm::start_entry`); the driver ticks it, and between
//! ticks acts like a user (`press`).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use colibri_runtime::Vm;
use rosas_embed::{ColorSpec, HeadlessEmbed, HostCommand, NodeId, NodeKind};
use rune::{Env, Key, KeyEvent, Mods};

use crate::HostOptions;
use crate::native::{Backend, Counters, Incoming, SecondaryMap, Sent, Sink};
use crate::tray::MockTray;

/// What Rune draws for a node ([`Headless::presented`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presented {
    pub rect: [f32; 4],
    pub opacity: f32,
    pub scale: f32,
}

pub struct Headless {
    vm: Vm,
    embed: Rc<RefCell<HeadlessEmbed>>,
    sent: Rc<std::cell::Cell<usize>>,
    log: Rc<RefCell<Vec<Sent>>>,
    animated: Rc<RefCell<Vec<bool>>>,
    counters: Arc<Counters>,
    mock_tray: Rc<RefCell<MockTray>>,
    secondary: SecondaryMap,
    tx: mpsc::Sender<Incoming>,
    done: bool,
    /// Time spent in Rune's frames (layout, motion) run by `settle`, and how many.
    frame_time: Duration,
    frames: u32,
}

const TIMEOUT: Duration = Duration::from_secs(20);

impl Headless {
    /// Loads the program at `path` and starts its `main` (it runs to its first wait).
    pub fn start(path: &Path) -> Result<Headless, String> {
        Headless::start_sized(path, (640.0, 480.0))
    }

    /// Like [`Headless::start`], with a window of `size` points (the gallery wants more room).
    pub fn start_sized(path: &Path, size: (f32, f32)) -> Result<Headless, String> {
        Headless::start_with(path, size, &HostOptions::default())
    }

    /// Like [`Headless::start_sized`], with the program's arguments, environment and clock.
    pub fn start_with(
        path: &Path,
        size: (f32, f32),
        options: &HostOptions,
    ) -> Result<Headless, String> {
        let embed = Rc::new(RefCell::new(HeadlessEmbed::new(size, Env::new(true, 1.0))));
        let (tx, rx) = mpsc::channel::<Incoming>();
        let event_tx = tx.clone();
        let counters = Arc::new(Counters::default());
        let event_counters = Arc::clone(&counters);
        embed.borrow().set_on_event(move |event| {
            event_counters.incoming.fetch_add(1, Ordering::SeqCst);
            let _ = event_tx.send(Incoming::Rune(event));
        });
        let backend = Backend::new(
            Sink::Headless(Rc::clone(&embed)),
            rx,
            tx,
            Arc::clone(&counters),
        );
        let sent = Rc::clone(&backend.sent);
        let log = Rc::clone(&backend.log);
        let animated = Rc::clone(&backend.animated);
        let mock_tray = backend.mock_tray.clone().expect("headless has mock tray");
        let secondary = Rc::clone(&backend.secondary);
        let tx = backend.tx.clone();
        let mut vm = crate::load_vm_deferred(path, backend, options).map_err(|e| e.to_string())?;
        vm.start_entry().map_err(|e| e.to_string())?;
        Ok(Headless {
            vm,
            embed,
            sent,
            log,
            animated,
            counters,
            mock_tray,
            secondary,
            tx,
            done: false,
            frame_time: Duration::ZERO,
            frames: 0,
        })
    }

    /// How many trees/patches the program has sent so far.
    pub fn sent(&self) -> usize {
        self.sent.get()
    }

    /// Every command the program has sent so far, in order, summarized (`patch` with its op
    /// kinds, or `replace_tree`).
    pub fn commands(&self) -> Vec<Sent> {
        self.log.borrow().clone()
    }

    /// For each command of [`Headless::commands`]: was it sent as a `patch_animated` (a patch
    /// the program wants animated although no input of Rune's caused it)?
    pub fn animated(&self) -> Vec<bool> {
        self.animated.borrow().clone()
    }

    /// Forgets the commands recorded so far (so a test can look at what one step sent).
    pub fn clear_commands(&self) {
        self.log.borrow_mut().clear();
        self.animated.borrow_mut().clear();
    }

    /// How many Rune frames `settle` has run, and the time they took (for timing tests: Rune's
    /// share of an interaction, as against the program's).
    pub fn rune_frames(&self) -> (u32, Duration) {
        (self.frames, self.frame_time)
    }

    /// One scheduler step. Returns `true` once the program has ended.
    pub fn step(&mut self) -> Result<bool, String> {
        self.step_by(0.001)
    }

    /// Advances the scheduler's clock by `seconds` (virtual time: a `wait(0.1)` in the program
    /// is due after `advance(0.1)`, with no real sleeping) and lets what became runnable run.
    pub fn advance(&mut self, seconds: f64) -> Result<bool, String> {
        self.step_by(seconds)
    }

    fn step_by(&mut self, dt: f64) -> Result<bool, String> {
        if self.done {
            return Ok(true);
        }
        self.vm.tick(dt).map_err(|e| e.to_string())?;
        self.done = self.vm.entry_step().map_err(|e| e.to_string())?;
        Ok(self.done)
    }

    /// Steps until `cond` holds (the program waits on a thread, so this sleeps a little).
    fn until(&mut self, what: &str, cond: impl Fn(&Headless) -> bool) -> Result<(), String> {
        let start = Instant::now();
        while !cond(self) {
            if self.step()? && !cond(self) {
                return Err(format!("the program ended before {what}"));
            }
            if start.elapsed() > TIMEOUT {
                return Err(format!("timed out waiting for {what}"));
            }
            // The program's waits run on pool threads: give them the processor (a short sleep,
            // not a spin: tests run in parallel on few cores).
            std::thread::sleep(Duration::from_micros(50));
        }
        Ok(())
    }

    /// Steps until the program has sent `n` messages in total.
    pub fn wait_sent(&mut self, n: usize) -> Result<(), String> {
        self.until(&format!("send #{n}"), |h| h.sent() >= n)
    }

    /// Steps until the retained tree satisfies `cond` (see `texts`).
    pub fn wait_for(&mut self, what: &str, cond: impl Fn(&Headless) -> bool) -> Result<(), String> {
        self.until(what, cond)
    }

    /// The caller keys of the children of the node with key `parent`, in order (`~` for a
    /// child without a key).
    pub fn child_keys(&self, parent: &str) -> Option<Vec<String>> {
        let id = self.node_by_key(parent)?;
        let embed = self.embed.borrow();
        let store = embed.store();
        Some(
            store
                .children_of(id)?
                .iter()
                .map(|c| store.node_key(*c).unwrap_or("~").to_string())
                .collect(),
        )
    }

    /// How many nodes the retained tree has.
    pub fn node_count(&self) -> usize {
        let embed = self.embed.borrow();
        let store = embed.store();
        let mut n = 0;
        let mut stack: Vec<NodeId> = store.root().into_iter().collect();
        while let Some(id) = stack.pop() {
            n += 1;
            stack.extend(store.children_of(id).unwrap_or_default());
        }
        n
    }

    /// The node whose caller key is `key`.
    pub fn node_by_key(&self, key: &str) -> Option<NodeId> {
        let embed = self.embed.borrow();
        let store = embed.store();
        let mut stack = vec![store.root()?];
        while let Some(id) = stack.pop() {
            if store.node_key(id) == Some(key) {
                return Some(id);
            }
            stack.extend(store.children_of(id).unwrap_or_default());
        }
        None
    }

    /// Clicks the node with this key, as a user would, and returns after the program has
    /// answered with another `send` (a press that changes nothing would time out).
    pub fn press(&mut self, key: &str) -> Result<(), String> {
        let id = self
            .node_by_key(key)
            .ok_or_else(|| format!("no node with key `{key}`"))?;
        let before = self.sent();
        {
            let mut embed = self.embed.borrow_mut();
            embed.frame(0.0); // layout, so the node has a rect to click
            // At this Rune rev `embed_view` memoizes every node without a text input below it,
            // and the memo renames the element `embed:m:<id>`. `HeadlessEmbed::click_node` looks
            // for `embed:<id>` and finds nothing, so click through the runtime by the real key.
            let memo = format!("embed:m:{}", id.0);
            let rt = embed.runtime_mut();
            rt.try_click(&memo)
                .or_else(|_| rt.try_click(&id.element_key()))
                .map_err(|e| format!("cannot click `{key}`: {e:?}"))?;
        }
        self.wait_sent(before + 1)
    }

    /// The text of every text node, in tree order.
    pub fn texts(&self) -> Vec<String> {
        let embed = self.embed.borrow();
        let store = embed.store();
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = store.root().into_iter().collect();
        while let Some(id) = stack.pop() {
            if store.node_kind(id) == Some(NodeKind::Text)
                && let Some(text) = store.props_of(id).and_then(|p| p.text.clone())
            {
                out.push(text);
            }
            if let Some(children) = store.children_of(id) {
                stack.extend(children.iter().rev());
            }
        }
        out
    }

    // ---- M2: input, focus, keys, drag, scroll ----

    /// Steps the program until it has handled every event Rune has emitted so far and is waiting
    /// for the next one, running Rune's layout in between (so events that layout causes, like
    /// scroll offsets and focus changes, are handled too). Deterministic: it ends when nothing is
    /// pending, not after a delay.
    pub fn settle(&mut self) -> Result<(), String> {
        loop {
            let before = (self.sent(), self.counters.incoming.load(Ordering::SeqCst));
            // A 60 Hz frame: Rune hands a paste to the focused field a frame after the key.
            let t = Instant::now();
            self.embed.borrow_mut().frame(1.0 / 60.0);
            let secs: Vec<_> = self.secondary.borrow().values().cloned().collect();
            for sec in secs {
                sec.borrow_mut().frame(1.0 / 60.0);
            }
            self.frame_time += t.elapsed();
            self.frames += 1;
            self.until("the program to handle its events", |h| {
                h.counters.caught_up()
            })?;
            let after = (self.sent(), self.counters.incoming.load(Ordering::SeqCst));
            if before == after {
                return Ok(());
            }
        }
    }

    /// The caller key of the focused node, if it has one.
    pub fn focused(&self) -> Option<String> {
        let embed = self.embed.borrow();
        let key = embed.runtime().presented_focus_key()?;
        let id: u32 = key.strip_prefix("embed:")?.parse().ok()?;
        embed.store().node_key(NodeId(id)).map(str::to_string)
    }

    /// Gives keyboard focus to the node with this key, as Rune's `Focus` command does.
    pub fn focus(&mut self, key: &str) -> Result<(), String> {
        let id = self.node_or_err(key)?;
        self.embed
            .borrow_mut()
            .focus(id, true)
            .map_err(|e| e.to_string())?;
        self.settle()
    }

    /// Sends one key (`"n"`, `"ctrl-s"`, `"shift-tab"`, `"enter"`, `"escape"`, `"down"`) to the
    /// window and lets the program handle what comes of it.
    pub fn key(&mut self, chord: &str) -> Result<(), String> {
        let ev = parse_key(chord)?;
        self.embed.borrow_mut().key(ev);
        // A paste reaches the field a few frames after its key; 0.1 s of virtual time covers it.
        self.animate(0.1)
    }

    /// Types `text` into whatever has focus, one character at a time, letting the program
    /// answer after each one (the way a slow typist sees it).
    pub fn type_text(&mut self, text: &str) -> Result<(), String> {
        for c in text.chars() {
            let ev = KeyEvent {
                key: Key::Text(c.to_string()),
                mods: Mods::default(),
            };
            self.embed.borrow_mut().key(ev);
            self.settle()?;
        }
        Ok(())
    }

    /// Types `text` without letting the program run in between: its events pile up and it
    /// answers all of them afterwards, so its echoes of the early characters reach Rune after
    /// the later ones were typed (the stale-echo case of the seq/ack protocol).
    pub fn type_burst(&mut self, text: &str) -> Result<(), String> {
        for c in text.chars() {
            let ev = KeyEvent {
                key: Key::Text(c.to_string()),
                mods: Mods::default(),
            };
            self.embed.borrow_mut().key(ev);
        }
        self.settle()
    }

    /// The text Rune holds in the input with this key (the live edit buffer).
    pub fn input_value(&self, key: &str) -> Option<String> {
        let id = self.node_by_key(key)?;
        self.embed
            .borrow()
            .store()
            .input_value(id)
            .map(str::to_string)
    }

    /// Rune's edit counter of the input with this key.
    pub fn input_seq(&self, key: &str) -> Option<u64> {
        let id = self.node_by_key(key)?;
        self.embed.borrow().store().input_seq(id)
    }

    /// `[x, y, w, h]` of the node with this key, as last laid out.
    pub fn rect(&mut self, key: &str) -> Option<[f32; 4]> {
        let id = self.node_by_key(key)?;
        let mut embed = self.embed.borrow_mut();
        embed.frame(0.0);
        embed.node_rect(id)
    }

    /// Turns the system's Reduce Motion setting on or off for this window: transitions that
    /// travel or scale become short fades.
    pub fn reduce_motion(&mut self, on: bool) {
        self.embed
            .borrow_mut()
            .runtime_mut()
            .set_system_reduced_motion(on);
    }

    /// What Rune draws for the node with this key as of the last frame: its rectangle
    /// `[x, y, w, h]` (mid-flight while a spring runs), its effective opacity (ancestors
    /// included) and effective scale. `None` when it is not mounted.
    pub fn presented(&mut self, key: &str) -> Option<Presented> {
        let id = self.node_by_key(key)?;
        self.presented_node(id)
    }

    /// Like [`Headless::presented`] for a node id; also for a node the program has removed
    /// while Rune still shows it leaving.
    pub fn presented_node(&mut self, id: NodeId) -> Option<Presented> {
        let embed = self.embed.borrow();
        let rt = embed.runtime();
        let (rect, opacity) = rt.presented(&id.element_key())?;
        let scale = rt
            .presented_pose(&id.element_key())
            .map_or(1.0, |p| p.scale());
        Some(Presented {
            rect,
            opacity,
            scale,
        })
    }

    /// Clicks the middle of the node with this key with the pointer (focus, caret placement),
    /// without waiting for the program to send anything.
    pub fn click_at(&mut self, key: &str) -> Result<(), String> {
        let [x, y, w, h] = self
            .rect(key)
            .ok_or_else(|| format!("no laid-out node `{key}`"))?;
        {
            let mut embed = self.embed.borrow_mut();
            embed.pointer_move(x + w / 2.0, y + h / 2.0);
            embed.pointer_down(x + w / 2.0, y + h / 2.0);
            embed.pointer_up(x + w / 2.0, y + h / 2.0);
        }
        self.settle()
    }

    /// Right-clicks (secondary button) the middle of the node with this key and settles.
    pub fn right_click_at(&mut self, key: &str) -> Result<(), String> {
        let [x, y, w, h] = self
            .rect(key)
            .ok_or_else(|| format!("no laid-out node `{key}`"))?;
        self.embed
            .borrow_mut()
            .secondary_click(x + w / 2.0, y + h / 2.0);
        self.settle()
    }

    /// Presses the pointer at window point `(x, y)`.
    pub fn pointer_down(&mut self, x: f32, y: f32) -> Result<(), String> {
        self.embed.borrow_mut().pointer_move(x, y);
        self.embed.borrow_mut().pointer_down(x, y);
        self.settle()
    }

    /// Moves the pointer to window point `(x, y)` (a drag, if the button is down).
    pub fn pointer_move(&mut self, x: f32, y: f32) -> Result<(), String> {
        self.embed.borrow_mut().pointer_move(x, y);
        self.settle()
    }

    /// Releases the pointer at window point `(x, y)`.
    pub fn pointer_up(&mut self, x: f32, y: f32) -> Result<(), String> {
        self.embed.borrow_mut().pointer_up(x, y);
        self.settle()
    }

    /// Turns the mouse wheel by `dy` points over `(x, y)`.
    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) -> Result<(), String> {
        self.embed.borrow_mut().runtime_mut().wheel(x, y, dy);
        self.embed.borrow_mut().frame(0.5);
        self.settle()
    }

    /// The scroll offset `(x, y)` of the scrolling node with this key.
    pub fn scroll_offset(&mut self, key: &str) -> Option<(f64, f64)> {
        let id = self.node_by_key(key)?;
        let mut embed = self.embed.borrow_mut();
        embed.frame(0.0);
        embed.runtime().scroll_offset_f64(&id.element_key())
    }

    /// Lets Rune's animations (eased scrolls) run for `seconds` of virtual time.
    pub fn animate(&mut self, seconds: f64) -> Result<(), String> {
        {
            let mut embed = self.embed.borrow_mut();
            let secs: Vec<_> = self.secondary.borrow().values().cloned().collect();
            let mut t = 0.0;
            while t < seconds {
                embed.frame(1.0 / 60.0);
                for sec in &secs {
                    sec.borrow_mut().frame(1.0 / 60.0);
                }
                t += 1.0 / 60.0;
            }
        }
        self.settle()
    }

    // ---- M3: hover, virtual time ----

    /// Moves the pointer over the middle of the node with this key (its `on_hover` fires).
    pub fn hover(&mut self, key: &str) -> Result<(), String> {
        let [x, y, w, h] = self
            .rect(key)
            .ok_or_else(|| format!("no laid-out node `{key}`"))?;
        self.embed
            .borrow_mut()
            .pointer_move(x + w / 2.0, y + h / 2.0);
        self.settle()
    }

    /// Moves the pointer to the window's corner, off every control.
    pub fn unhover(&mut self) -> Result<(), String> {
        self.embed.borrow_mut().pointer_move(0.5, 0.5);
        self.settle()
    }

    /// Lets `seconds` of the program's virtual time pass (its `wait(..)`s come due) and runs it
    /// until it has handled whatever that caused. No real sleeping.
    pub fn elapse(&mut self, seconds: f64) -> Result<(), String> {
        self.advance(seconds)?;
        self.settle()
    }

    /// The fill colour (`#rrggbb[aa]`) of the node with this key.
    pub fn fill(&self, key: &str) -> Option<String> {
        let id = self.node_by_key(key)?;
        let embed = self.embed.borrow();
        match embed.store().props_of(id)?.fill.clone()? {
            ColorSpec::Hex(s) => Some(s),
            other => Some(format!("{other:?}")),
        }
    }

    /// Whether the retained tree has a node with this key.
    /// The Rune node id of the node with this key.
    pub fn node(&self, key: &str) -> Option<NodeId> {
        self.node_by_key(key)
    }

    pub fn has(&self, key: &str) -> bool {
        self.node_by_key(key).is_some()
    }

    /// The text on the (in-memory) clipboard.
    pub fn clipboard_text(&self) -> Option<String> {
        self.embed
            .borrow()
            .clipboard()
            .text()
            .map(|t| t.to_string())
    }

    // ---- M6b: system tray ----

    /// Snapshot of the active tray icon and menu, or `None` if no tray is registered.
    pub fn tray(&self) -> Option<MockTray> {
        let t = self.mock_tray.borrow();
        if t.active { Some(t.clone()) } else { None }
    }

    /// Simulates a primary click on the system tray icon and settles.
    pub fn tray_activate(&mut self) -> Result<(), String> {
        if !self.mock_tray.borrow().active {
            return Err("no active tray icon".into());
        }
        self.counters.incoming.fetch_add(1, Ordering::SeqCst);
        let _ = self
            .tx
            .send(Incoming::Tray(rune::TrayEvent::Activate { token: None }));
        self.settle()
    }

    /// Simulates the OS opening the tray context menu and settles.
    pub fn tray_menu_opened(&mut self) -> Result<(), String> {
        if !self.mock_tray.borrow().active {
            return Err("no active tray icon".into());
        }
        self.counters.incoming.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(Incoming::Tray(rune::TrayEvent::MenuOpened));
        self.settle()
    }

    /// Simulates clicking an enabled tray menu item by `id` and settles.
    pub fn tray_menu_click(&mut self, id: &str) -> Result<(), String> {
        let ok = {
            let t = self.mock_tray.borrow();
            t.active && t.find_enabled_item(id)
        };
        if !ok {
            return Err(format!("no enabled tray menu item `{id}`"));
        }
        self.counters.incoming.fetch_add(1, Ordering::SeqCst);
        let _ = self
            .tx
            .send(Incoming::Tray(rune::TrayEvent::Menu(id.to_string())));
        self.settle()
    }

    // ---- M7a: multiple windows ----

    /// Sorted ids of currently open secondary windows.
    pub fn windows(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.secondary.borrow().keys().cloned().collect();
        ids.sort();
        ids
    }

    fn secondary_node_by_key(embed: &HeadlessEmbed, key: &str) -> Option<NodeId> {
        let store = embed.store();
        let mut stack = vec![store.root()?];
        while let Some(id) = stack.pop() {
            if store.node_key(id) == Some(key) {
                return Some(id);
            }
            stack.extend(store.children_of(id).unwrap_or_default());
        }
        None
    }

    /// All text nodes in secondary window `id`, in tree order.
    pub fn window_texts(&self, id: &str) -> Result<Vec<String>, String> {
        let embed = self
            .secondary
            .borrow()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown window `{id}`"))?;
        let embed = embed.borrow();
        let store = embed.store();
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = store.root().into_iter().collect();
        while let Some(nid) = stack.pop() {
            if store.node_kind(nid) == Some(NodeKind::Text)
                && let Some(text) = store.props_of(nid).and_then(|p| p.text.clone())
            {
                out.push(text);
            }
            if let Some(children) = store.children_of(nid) {
                stack.extend(children.iter().rev());
            }
        }
        Ok(out)
    }

    /// Whether secondary window `id` exists and contains a node with `key`.
    pub fn window_has(&self, id: &str, key: &str) -> bool {
        let Some(embed) = self.secondary.borrow().get(id).cloned() else {
            return false;
        };
        let embed = embed.borrow();
        Self::secondary_node_by_key(&embed, key).is_some()
    }

    /// Clicks the node with `key` inside secondary window `id` and settles.
    pub fn window_click_at(&mut self, id: &str, key: &str) -> Result<(), String> {
        let embed = self
            .secondary
            .borrow()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown window `{id}`"))?;
        let [x, y, w, h] = {
            let mut e = embed.borrow_mut();
            e.frame(0.0);
            let nid = Self::secondary_node_by_key(&e, key)
                .ok_or_else(|| format!("no node `{key}` in window `{id}`"))?;
            e.node_rect(nid)
                .ok_or_else(|| format!("node `{key}` in window `{id}` is not laid out"))?
        };
        {
            let mut e = embed.borrow_mut();
            e.pointer_move(x + w / 2.0, y + h / 2.0);
            e.pointer_down(x + w / 2.0, y + h / 2.0);
            e.pointer_up(x + w / 2.0, y + h / 2.0);
        }
        self.settle()
    }

    /// Sends a key chord to secondary window `id` and settles.
    pub fn window_key(&mut self, id: &str, chord: &str) -> Result<(), String> {
        let embed = self
            .secondary
            .borrow()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown window `{id}`"))?;
        let ev = parse_key(chord)?;
        embed.borrow_mut().key(ev);
        self.animate(0.1)
    }

    /// Simulates the user closing secondary window `id` via the OS close button and settles.
    pub fn window_close(&mut self, id: &str) -> Result<(), String> {
        if self.secondary.borrow_mut().remove(id).is_none() {
            return Err(format!("unknown window `{id}`"));
        }
        self.counters.incoming.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(Incoming::Secondary {
            window: id.to_string(),
            event: rosas_embed::EmbedEvent::Unmounted,
        });
        self.settle()
    }

    fn node_or_err(&self, key: &str) -> Result<NodeId, String> {
        self.node_by_key(key)
            .ok_or_else(|| format!("no node with key `{key}`"))
    }

    /// Closes the "window" and lets the program end.
    pub fn close(&mut self) -> Result<(), String> {
        self.embed
            .borrow_mut()
            .dispatch(HostCommand::Unmount)
            .map_err(|e| e.to_string())?;
        self.until("the program to end", |h| h.done)
    }
}

/// A key chord as text: modifiers (`ctrl`, `shift`, `alt`, `cmd`) and a key, joined with `-`.
fn parse_key(chord: &str) -> Result<KeyEvent, String> {
    let mut mods = Mods::default();
    let mut parts: Vec<&str> = chord.split('-').collect();
    // "ctrl--" is ctrl and the minus key.
    if chord.ends_with("--") {
        parts.pop();
        parts.pop();
        parts.push("-");
    }
    let name = parts.pop().ok_or("empty key")?;
    for m in parts {
        match m {
            "ctrl" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" => mods.alt = true,
            "cmd" => mods.cmd = true,
            other => return Err(format!("unknown modifier `{other}` in `{chord}`")),
        }
    }
    let command = mods.ctrl || mods.cmd || mods.alt;
    let key = match name {
        "enter" => Key::Enter,
        "escape" | "esc" => Key::Escape,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "space" => Key::Text(" ".into()),
        c if c.chars().count() == 1 => {
            let ch = c.chars().next().unwrap_or(' ');
            if command {
                Key::Command(ch.to_ascii_lowercase())
            } else {
                Key::Text(c.to_string())
            }
        }
        other => return Err(format!("unknown key `{other}` in `{chord}`")),
    };
    Ok(KeyEvent { key, mods })
}

/// Runs a program that opens no window to its end (for scratch programs and tests of plain
/// Colibri code). Time is virtual: a `wait` returns at once.
pub fn run_script(path: &Path, options: &HostOptions) -> Result<(), String> {
    let mut run = Headless::start_with(path, (640.0, 480.0), options)?;
    let start = Instant::now();
    while !run.step_by(0.05)? {
        if start.elapsed() > Duration::from_secs(60) {
            return Err("the script did not end".into());
        }
    }
    Ok(())
}
