//! A scripted, GPU-free run of a Colibri program against `HeadlessEmbed`.
//!
//! Everything happens on the calling thread: the `Vm`, the `HeadlessEmbed` and the driver. The
//! program's main runs as a coroutine (`Vm::start_entry`); the driver ticks it, and between
//! ticks acts like a user (`press`).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use colibri_runtime::Vm;
use rune::Env;
use rune_embed::{HeadlessEmbed, HostCommand, NodeId, NodeKind};

use crate::native::{Backend, Incoming, Sent, Sink};

pub struct Headless {
    vm: Vm,
    embed: Rc<RefCell<HeadlessEmbed>>,
    sent: Rc<std::cell::Cell<usize>>,
    log: Rc<RefCell<Vec<Sent>>>,
    done: bool,
}

const TIMEOUT: Duration = Duration::from_secs(20);

impl Headless {
    /// Loads the program at `path` and starts its `main` (it runs to its first wait).
    pub fn start(path: &Path) -> Result<Headless, String> {
        let embed = Rc::new(RefCell::new(HeadlessEmbed::new(
            (640.0, 480.0),
            Env::new(true, 1.0),
        )));
        let (tx, rx) = mpsc::channel::<Incoming>();
        let event_tx = tx.clone();
        embed.borrow().set_on_event(move |event| {
            let _ = event_tx.send(Incoming::Rune(event));
        });
        let backend = Backend::new(Sink::Headless(Rc::clone(&embed)), rx, tx);
        let sent = Rc::clone(&backend.sent);
        let log = Rc::clone(&backend.log);
        let mut vm = crate::load_vm_deferred(path, backend).map_err(|e| e.to_string())?;
        vm.start_entry().map_err(|e| e.to_string())?;
        Ok(Headless {
            vm,
            embed,
            sent,
            log,
            done: false,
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

    /// Forgets the commands recorded so far (so a test can look at what one step sent).
    pub fn clear_commands(&self) {
        self.log.borrow_mut().clear();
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
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    /// Steps until the program has sent `n` messages in total.
    pub fn wait_sent(&mut self, n: usize) -> Result<(), String> {
        self.until(&format!("send #{n}"), |h| h.sent() >= n)
    }

    /// Steps until the retained tree satisfies `cond` (see `texts`).
    pub fn wait_for(
        &mut self,
        what: &str,
        cond: impl Fn(&Headless) -> bool,
    ) -> Result<(), String> {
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

    /// Closes the "window" and lets the program end.
    pub fn close(&mut self) -> Result<(), String> {
        self.embed
            .borrow_mut()
            .dispatch(HostCommand::Unmount)
            .map_err(|e| e.to_string())?;
        self.until("the program to end", |h| h.done)
    }
}
