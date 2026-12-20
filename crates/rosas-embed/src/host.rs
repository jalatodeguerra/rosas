//! Hosting entry points for desktop windows ([`build_app`]), raw native windows ([`embed_spec`]),
//! multi-canvas web islands ([`mount_canvas`]), and synchronous headless stepping
//! ([`HeadlessEmbed`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::{
    App, AppHandle, AppSpec, Cx, El, Keymap, SharedWindowSpec, TextEdit, Tx, WindowOptions,
};

use crate::events::EventQueue;
use crate::store::{TreeStore, TxCmd};
use crate::types::{
    EmbedEvent, HostCommand, KeyBindingSpec, Limits, NodeId, Patch, PatchError, TreeOp, TreeSpec,
};
use crate::view::{embed_view, flush_tx_cmds, secondary_view};

/// ROSAS: maximum number of simultaneous secondary native windows.
const MAX_SECONDARY: usize = 16;

/// ROSAS: selects whether a view node targets the primary window or a secondary slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotTarget {
    Primary,
    Secondary(usize),
}

struct SecondaryState {
    id: String,
    store: TreeStore,
    events: Arc<EventQueue>,
}

fn secondary_embed_view<const SLOT: usize>(state: &EmbedState, _cx: &mut Cx<EmbedState>) -> El {
    secondary_view(state, SLOT)
}

fn secondary_on_close<const SLOT: usize>(state: &mut EmbedState, _tx: &mut Tx) {
    if let Some(sec) = state.secondary[SLOT].take() {
        sec.events.push(EmbedEvent::Unmounted);
        sec.events.clear_callback();
    }
    if let Ok(mut ids) = state.secondary_ids.lock()
        && let Some(slot) = ids.get_mut(SLOT)
    {
        *slot = None;
    }
    if let Ok(mut handles) = state.secondary_handles.lock()
        && let Some(slot) = handles.get_mut(SLOT)
    {
        *slot = None;
    }
}

const SECONDARY_VIEWS: [fn(&EmbedState, &mut Cx<EmbedState>) -> El; MAX_SECONDARY] = [
    secondary_embed_view::<0>,
    secondary_embed_view::<1>,
    secondary_embed_view::<2>,
    secondary_embed_view::<3>,
    secondary_embed_view::<4>,
    secondary_embed_view::<5>,
    secondary_embed_view::<6>,
    secondary_embed_view::<7>,
    secondary_embed_view::<8>,
    secondary_embed_view::<9>,
    secondary_embed_view::<10>,
    secondary_embed_view::<11>,
    secondary_embed_view::<12>,
    secondary_embed_view::<13>,
    secondary_embed_view::<14>,
    secondary_embed_view::<15>,
];

const SECONDARY_CLOSES: [fn(&mut EmbedState, &mut Tx); MAX_SECONDARY] = [
    secondary_on_close::<0>,
    secondary_on_close::<1>,
    secondary_on_close::<2>,
    secondary_on_close::<3>,
    secondary_on_close::<4>,
    secondary_on_close::<5>,
    secondary_on_close::<6>,
    secondary_on_close::<7>,
    secondary_on_close::<8>,
    secondary_on_close::<9>,
    secondary_on_close::<10>,
    secondary_on_close::<11>,
    secondary_on_close::<12>,
    secondary_on_close::<13>,
    secondary_on_close::<14>,
    secondary_on_close::<15>,
];

const DEFAULT_SIZE: (f32, f32) = (640.0, 480.0);

pub(crate) fn sanitize_size((w, h): (f32, f32)) -> (f32, f32) {
    let pick = |v: f32, d: f32| if v.is_finite() && v > 0.0 { v } else { d };
    (pick(w, DEFAULT_SIZE.0), pick(h, DEFAULT_SIZE.1))
}

/// Configuration for creating an embedded Rune host via [`build_app`], [`embed_spec`], or
/// [`mount_canvas`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct EmbedOptions {
    /// Window / document title (`&'static str`, matching [`AppSpec::title`]).
    pub title: &'static str,
    /// Initial logical viewport size `(width, height)` in points (fallback size on CSS-sized web
    /// canvases).
    pub size: (f32, f32),
    /// Composite transparently over the desktop / web page background.
    pub transparent: bool,
    /// On web, size the `<canvas>` height to its content height.
    pub fit_content_height: bool,
    /// Resource ceilings enforced on the retained tree and event queue.
    pub limits: Limits,
}

impl Default for EmbedOptions {
    fn default() -> Self {
        Self {
            title: "Rune",
            size: DEFAULT_SIZE,
            transparent: false,
            fit_content_height: false,
            limits: Limits::default(),
        }
    }
}

impl EmbedOptions {
    /// Creates default embedding options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the static window / document title.
    pub fn title(mut self, title: &'static str) -> Self {
        self.title = title;
        self
    }

    /// Sets the logical viewport size `(width, height)` in points.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    /// Enables or disables transparent background compositing.
    pub fn transparent(mut self, enabled: bool) -> Self {
        self.transparent = enabled;
        self
    }

    /// Sizes the web canvas height to its laid-out content.
    pub fn fit_content_height(mut self, enabled: bool) -> Self {
        self.fit_content_height = enabled;
        self
    }

    /// Sets resource limits for nodes, nesting depth, patch ops, strings, and queued events.
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
}

/// Rune app state owning the retained [`TreeStore`], controlled text fields, and shared event
/// sink.
///
/// Can be hosted inside [`build_app`], [`mount_canvas`], [`HeadlessEmbed`], or directly inside
/// `rune::embed::LayerHost` via [`embed_spec`].
pub struct EmbedState {
    store: TreeStore,
    events: Arc<EventQueue>,
    mounted: Arc<AtomicBool>,
    // ROSAS: per-slot retained trees & event queues for secondary native windows.
    secondary: Vec<Option<SecondaryState>>,
    secondary_ids: Arc<Mutex<Vec<Option<String>>>>,
    secondary_handles: Arc<Mutex<Vec<Option<rune::WindowHandle>>>>,
}

impl Default for EmbedState {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}

impl EmbedState {
    /// Creates a fresh embedded state enforcing `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            store: TreeStore::new(limits),
            events: Arc::new(EventQueue::new(limits.max_events_queued)),
            mounted: Arc::new(AtomicBool::new(true)),
            secondary: (0..MAX_SECONDARY).map(|_| None).collect(),
            secondary_ids: Arc::new(Mutex::new(vec![None; MAX_SECONDARY])),
            secondary_handles: Arc::new(Mutex::new(vec![None; MAX_SECONDARY])),
        }
    }

    pub(crate) fn with_shared(
        limits: Limits,
        events: Arc<EventQueue>,
        mounted: Arc<AtomicBool>,
        secondary_ids: Arc<Mutex<Vec<Option<String>>>>,
        secondary_handles: Arc<Mutex<Vec<Option<rune::WindowHandle>>>>,
    ) -> Self {
        Self {
            store: TreeStore::new(limits),
            events,
            mounted,
            secondary: (0..MAX_SECONDARY).map(|_| None).collect(),
            secondary_ids,
            secondary_handles,
        }
    }

    /// Borrows the underlying retained [`TreeStore`].
    #[inline]
    pub fn store(&self) -> &TreeStore {
        &self.store
    }

    /// Replaces the entire retained tree atomically, preserving live [`TextEdit`] state and `seq`
    /// counters for surviving [`crate::NodeKind::TextInput`] nodes.
    pub fn replace_tree(&mut self, tree: TreeSpec) -> Result<(), PatchError> {
        self.store.replace_tree(tree)
    }

    /// Applies an incremental [`Patch`] and flushes any queued imperative commands onto `tx`.
    pub fn apply_patch(&mut self, patch: &Patch, tx: &mut Tx) -> Result<bool, PatchError> {
        self.apply_ops(&patch.ops, tx)
    }

    /// Applies incremental [`TreeOp`]s and flushes any queued imperative commands onto `tx`.
    pub fn apply_ops(&mut self, ops: &[TreeOp], tx: &mut Tx) -> Result<bool, PatchError> {
        let res = self.store.apply_ops(ops);
        let cmds = self.store.drain_tx_cmds();
        if !cmds.is_empty() {
            flush_tx_cmds(cmds, tx);
        }
        res
    }

    /// ROSAS: [`EmbedState::apply_ops`] for a commit the host wants animated (see
    /// [`HostCommand::PatchAnimated`]).
    pub fn apply_ops_animated(&mut self, ops: &[TreeOp], tx: &mut Tx) -> Result<bool, PatchError> {
        tx.animated();
        self.apply_ops(ops, tx)
    }

    /// ROSAS: installs the window keymap built from `bindings` (replacing the previous one).
    pub fn set_keymap(&self, bindings: &[KeyBindingSpec], tx: &mut Tx) -> Result<(), PatchError> {
        tx.set_keymap(build_keymap(bindings)?);
        Ok(())
    }

    /// ROSAS: copies `text` to the clipboard.
    pub fn set_clipboard(&self, text: String, tx: &mut Tx) {
        tx.copy(text);
    }

    /// ROSAS: reads the clipboard text and reports it as [`EmbedEvent::Clipboard`].
    pub fn get_clipboard(&self, tx: &mut Tx) {
        tx.read_clipboard(|s: &mut EmbedState, content, _tx| {
            let text = content.has_plain().then(|| content.text().to_owned());
            s.emit(EmbedEvent::Clipboard { text });
        });
    }

    /// Replaces the set of nodes observed for [`EmbedEvent::LayoutRect`] events.
    pub fn want_rects(
        &mut self,
        ids: impl IntoIterator<Item = NodeId>,
    ) -> Result<bool, PatchError> {
        self.store.set_want_rects(ids)
    }

    /// Drains all buffered events in FIFO order.
    pub fn drain_events(&self) -> Vec<EmbedEvent> {
        self.events.drain()
    }

    /// Number of events dropped because the buffer reached [`Limits::max_events_queued`].
    pub fn dropped_events(&self) -> u64 {
        self.events.dropped()
    }

    /// Registers a callback invoked immediately whenever Rune emits an [`EmbedEvent`].
    ///
    /// While a callback is registered, new events are dispatched directly instead of accumulating
    /// in the internal FIFO buffer (except on same-thread re-entrant emits, which buffer cleanly
    /// instead of deadlocking).
    pub fn set_on_event(&self, cb: impl FnMut(EmbedEvent) + Send + 'static) {
        self.events.set_callback(cb);
    }

    /// Clears any installed event callback so subsequent events buffer for [`Self::drain_events`].
    pub fn clear_on_event(&self) {
        self.events.clear_callback();
    }

    /// Current monotonic `seq` counter for text input `id`.
    #[inline]
    pub fn input_seq(&self, id: NodeId) -> Option<u64> {
        self.store.input_seq(id)
    }

    /// Current live draft string for text input `id`.
    #[inline]
    pub fn input_value(&self, id: NodeId) -> Option<&str> {
        self.store.input_value(id)
    }

    #[inline]
    pub(crate) fn emit(&self, event: EmbedEvent) {
        self.events.push(event);
    }

    pub(crate) fn mark_unmounted(&self) {
        if self.mounted.swap(false, Ordering::AcqRel) {
            self.events.push(EmbedEvent::Unmounted);
            self.events.clear_callback();
        }
    }

    // ROSAS: slot-addressed helpers shared by primary and secondary windows.
    pub(crate) fn slot_store(&self, slot: SlotTarget) -> Option<&TreeStore> {
        match slot {
            SlotTarget::Primary => Some(&self.store),
            SlotTarget::Secondary(i) => self.secondary.get(i)?.as_ref().map(|s| &s.store),
        }
    }

    pub(crate) fn slot_events(&self, slot: SlotTarget) -> Option<&Arc<EventQueue>> {
        match slot {
            SlotTarget::Primary => Some(&self.events),
            SlotTarget::Secondary(i) => self.secondary.get(i)?.as_ref().map(|s| &s.events),
        }
    }

    pub(crate) fn slot_emit(&self, slot: SlotTarget, event: EmbedEvent) {
        if let Some(q) = self.slot_events(slot) {
            q.push(event);
        }
    }

    pub(crate) fn slot_node_key_owned(&self, slot: SlotTarget, id: NodeId) -> Option<String> {
        self.slot_store(slot)?.node_key(id).map(str::to_owned)
    }

    pub(crate) fn slot_input_edit_mut(
        &mut self,
        slot: SlotTarget,
        id: NodeId,
    ) -> Option<&mut TextEdit> {
        match slot {
            SlotTarget::Primary => self.store.input_edit_mut(id),
            SlotTarget::Secondary(i) => self
                .secondary
                .get_mut(i)?
                .as_mut()?
                .store
                .input_edit_mut(id),
        }
    }

    pub(crate) fn slot_input_change(&mut self, slot: SlotTarget, id: NodeId) {
        let Some((key, value, seq, anchor, focus, emit)) = (match slot {
            SlotTarget::Primary => self.store.record_input_change(id),
            SlotTarget::Secondary(i) => self
                .secondary
                .get_mut(i)
                .and_then(Option::as_mut)
                .and_then(|s| s.store.record_input_change(id)),
        }) else {
            return;
        };
        if emit {
            self.slot_emit(
                slot,
                EmbedEvent::Input {
                    id,
                    key,
                    value,
                    seq,
                    anchor,
                    focus,
                },
            );
        }
    }

    pub(crate) fn slot_input_submit(&self, slot: SlotTarget, id: NodeId) {
        let Some((key, value, seq)) = self
            .slot_store(slot)
            .and_then(|s| s.input_submit_snapshot(id))
        else {
            return;
        };
        self.slot_emit(
            slot,
            EmbedEvent::Submit {
                id,
                key,
                value,
                seq,
            },
        );
    }
}

/// ROSAS: accepts `ctrl-s` as well as Rune's `ctrl+s`: in each space-separated stroke without a
/// `+`, `-` joins modifiers to the key (`ctrl--` is ctrl and the minus key; a lone `-` is the
/// minus key).
pub(crate) fn normalize_keys(keys: &str) -> String {
    keys.split_whitespace()
        .map(|stroke| {
            if stroke.contains('+') || stroke == "-" || !stroke.contains('-') {
                return stroke.to_owned();
            }
            match stroke.strip_suffix("--") {
                Some(mods) => format!("{}+-", mods.replace('-', "+")),
                None => stroke.replace('-', "+"),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// ROSAS: a Rune [`Keymap`] from wire bindings; the first one Rune refuses is the error.
pub(crate) fn build_keymap(bindings: &[KeyBindingSpec]) -> Result<Keymap, PatchError> {
    let mut map = Keymap::new();
    for b in bindings {
        let bad = |e: rune::KeymapError| {
            PatchError::InvalidKeymap(format!("`{}` -> `{}`: {e}", b.keys, b.action))
        };
        let keys = normalize_keys(&b.keys);
        // A binding that starts with a character a text field would type (`n`, `/`, `shift+a`)
        // must not take it from a focused field: Rune does not guard that itself, so text
        // inputs carry the key context `TextInput` (see `apply_input_props`) and such bindings
        // are guarded with `!TextInput`.
        let typing = rune::KeySequence::parse(&keys)
            .map_err(bad)?
            .types_character();
        let when = match (&b.when, typing) {
            (Some(w), true) => Some(format!("({w}) && !TextInput")),
            (Some(w), false) => Some(w.clone()),
            (None, true) => Some("!TextInput".to_owned()),
            (None, false) => None,
        };
        map = match when {
            Some(when) => map
                .try_bind_when(&keys, &when, b.action.as_str())
                .map_err(bad)?,
            None => map.try_bind(&keys, b.action.as_str()).map_err(bad)?,
        };
    }
    Ok(map)
}

fn on_app_quit(state: &mut EmbedState, _tx: &mut Tx) {
    state.mark_unmounted();
}

/// Builds a [`rune::AppSpec<EmbedState>`] suitable for [`App::new`] or `rune::embed::LayerHost`.
pub fn embed_spec(options: &EmbedOptions) -> AppSpec<EmbedState> {
    AppSpec::new(
        options.title,
        sanitize_size(options.size),
        EmbedState::default,
        embed_view,
    )
}

/// Builds a configured [`rune::App<EmbedState>`] paired with a thread-safe [`EmbedHandle`].
///
/// On desktop, pass the handle to the external runtime thread (or stdio loop) and call
/// `app.run()` / `app.try_run()` on the main thread. On web, prefer [`mount_canvas`] to mount an
/// independent multi-canvas island sharing the page's event loop and WebGPU device.
pub fn build_app(options: EmbedOptions) -> (App<EmbedState>, EmbedHandle) {
    let spec = embed_spec(&options);
    let events = Arc::new(EventQueue::new(options.limits.max_events_queued));
    let mounted = Arc::new(AtomicBool::new(true));
    let limits = options.limits;
    let secondary_ids = Arc::new(Mutex::new(vec![None; MAX_SECONDARY]));
    let secondary_handles = Arc::new(Mutex::new(vec![None; MAX_SECONDARY]));
    let init_events = Arc::clone(&events);
    let init_mounted = Arc::clone(&mounted);
    let init_sec_ids = Arc::clone(&secondary_ids);
    let init_sec_handles = Arc::clone(&secondary_handles);

    let win_opts = WindowOptions::default().transparent(options.transparent);
    let mut app = App::new(spec)
        .init(move || {
            EmbedState::with_shared(
                limits,
                init_events,
                init_mounted,
                init_sec_ids,
                init_sec_handles,
            )
        })
        .window_options(win_opts)
        .on_quit(on_app_quit);
    if options.fit_content_height {
        app = app.fit_content_height();
    }
    let app_handle = app.handle();
    let handle = EmbedHandle {
        app: app_handle,
        events,
        mounted,
        limits,
        secondary_ids,
        secondary_handles,
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        island: None,
    };
    (app, handle)
}

/// Mounts an independent embedded Rune tree into `<canvas id="canvas_id">` on the current web
/// page via `rune::web::mount_island`.
///
/// Multiple canvases on the same page share one event loop and WebGPU device. Calling
/// [`EmbedHandle::unmount`] tears down only this canvas without disturbing sibling islands.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub fn mount_canvas(
    canvas_id: impl Into<String>,
    options: EmbedOptions,
) -> Result<EmbedHandle, String> {
    let (app, mut handle) = build_app(options);
    let (_app_handle, island) = rune::web::mount_island(canvas_id, app)?;
    handle.island = Some(island);
    Ok(handle)
}

/// Cloneable, thread-safe handle for driving a mounted Rune app or web canvas island from outside.
#[derive(Clone)]
pub struct EmbedHandle {
    app: AppHandle<EmbedState>,
    events: Arc<EventQueue>,
    mounted: Arc<AtomicBool>,
    limits: Limits,
    secondary_ids: Arc<Mutex<Vec<Option<String>>>>,
    secondary_handles: Arc<Mutex<Vec<Option<rune::WindowHandle>>>>,
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    island: Option<rune::IslandHandle>,
}

impl std::fmt::Debug for EmbedHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmbedHandle")
            .field("mounted", &self.is_mounted())
            .finish_non_exhaustive()
    }
}

impl EmbedHandle {
    /// Returns `true` until [`Self::unmount`] is called or the host window quits.
    #[inline]
    pub fn is_mounted(&self) -> bool {
        self.mounted.load(Ordering::Acquire)
    }

    /// Replaces the entire retained tree on the UI thread.
    ///
    /// Validation errors are reported asynchronously as [`EmbedEvent::Error`], leaving the
    /// previous valid tree intact.
    pub fn replace_tree(&self, tree: TreeSpec) {
        self.update(move |state, _| state.replace_tree(tree).map(|()| true));
    }

    /// Applies an incremental [`Patch`] on the UI thread.
    ///
    /// No-op patches (including stale `SetValue` echoes where `ack_seq < seq`) skip view rebuilds.
    /// Validation errors are emitted as [`EmbedEvent::Error`].
    pub fn apply_patch(&self, patch: Patch) {
        self.update(move |state, tx| state.apply_patch(&patch, tx));
    }

    /// ROSAS: like [`EmbedHandle::apply_patch`], animated (see [`HostCommand::PatchAnimated`]).
    pub fn apply_patch_animated(&self, patch: Patch) {
        self.update(move |state, tx| state.apply_ops_animated(&patch.ops, tx));
    }

    /// Replaces the set of nodes watched for [`EmbedEvent::LayoutRect`] events.
    pub fn want_rects(&self, ids: impl IntoIterator<Item = NodeId>) {
        if self.is_mounted() {
            let ids: Vec<NodeId> = ids.into_iter().collect();
            self.update(move |state, _| state.want_rects(ids));
        }
    }

    /// ROSAS: replaces the window keymap (see [`HostCommand::SetKeymap`]).
    pub fn set_keymap(&self, bindings: Vec<KeyBindingSpec>) {
        self.update(move |state, tx| state.set_keymap(&bindings, tx).map(|()| false));
    }

    /// ROSAS: copies `text` to the clipboard.
    pub fn set_clipboard(&self, text: String) {
        self.update(move |state, tx| {
            state.set_clipboard(text, tx);
            Ok(false)
        });
    }

    /// ROSAS: asks for the clipboard text (answer: [`EmbedEvent::Clipboard`]).
    pub fn get_clipboard(&self) {
        self.update(|state, tx| {
            state.get_clipboard(tx);
            Ok(false)
        });
    }

    /// Requests keyboard focus on node `id`.
    pub fn focus(&self, id: NodeId, ring: bool) {
        self.node_cmd(id, TxCmd::Focus { id, ring });
    }

    /// Clears keyboard focus.
    pub fn blur(&self) {
        self.update(|_, tx| {
            tx.blur();
            Ok(false)
        });
    }

    /// Scrolls container `id` to `(x, y)` in logical points.
    pub fn scroll_to(&self, id: NodeId, x: f32, y: f32, instant: bool) {
        let x = if x.is_finite() { x } else { 0.0 };
        let y = if y.is_finite() { y } else { 0.0 };
        self.node_cmd(id, TxCmd::ScrollTo { id, x, y, instant });
    }

    /// Scrolls enclosing scroll viewports to reveal `id`.
    pub fn scroll_into_view(&self, id: NodeId) {
        self.node_cmd(id, TxCmd::ScrollIntoView { id });
    }

    /// Runs `f` on the UI thread while mounted, reporting an error as [`EmbedEvent::Error`]
    /// and rebuilding the view only when `f` returns `Ok(true)`.
    fn update(
        &self,
        f: impl FnOnce(&mut EmbedState, &mut Tx) -> Result<bool, PatchError> + Send + 'static,
    ) {
        if self.is_mounted() {
            self.app.update_if(move |state, tx| {
                f(state, tx).unwrap_or_else(|err| {
                    state.emit(EmbedEvent::Error {
                        message: err.to_string(),
                    });
                    false
                })
            });
        }
    }

    /// Flushes `cmd` when node `id` exists, otherwise reports [`PatchError::UnknownNode`].
    fn node_cmd(&self, id: NodeId, cmd: TxCmd) {
        self.update(move |state, tx| {
            if !state.store.contains(id) {
                return Err(PatchError::UnknownNode(id));
            }
            flush_tx_cmds([cmd], tx);
            Ok(false)
        });
    }

    /// Dispatches one canonical [`HostCommand`]. Returns `false` when the command was
    /// [`HostCommand::Unmount`].
    pub fn dispatch(&self, cmd: HostCommand) -> bool {
        match cmd {
            HostCommand::ReplaceTree { tree } => self.replace_tree(tree),
            HostCommand::Patch { ops } => self.apply_patch(Patch { ops }),
            HostCommand::PatchAnimated { ops } => self.apply_patch_animated(Patch { ops }),
            HostCommand::WantRects { ids } => self.want_rects(ids),
            HostCommand::Focus { id, ring } => self.focus(id, ring),
            HostCommand::Blur => self.blur(),
            HostCommand::ScrollTo { id, x, y, instant } => self.scroll_to(id, x, y, instant),
            HostCommand::ScrollIntoView { id } => self.scroll_into_view(id),
            HostCommand::SetKeymap { bindings } => self.set_keymap(bindings),
            HostCommand::SetClipboard { text } => self.set_clipboard(text),
            HostCommand::GetClipboard => self.get_clipboard(),
            HostCommand::Unmount => {
                self.unmount();
                return false;
            }
        }
        true
    }

    /// Drains all buffered [`EmbedEvent`]s in FIFO order.
    pub fn drain_events(&self) -> Vec<EmbedEvent> {
        self.events.drain()
    }

    /// Count of events dropped because the internal queue reached [`Limits::max_events_queued`].
    pub fn dropped_events(&self) -> u64 {
        self.events.dropped()
    }

    /// Registers a `Send` callback invoked synchronously for each emitted [`EmbedEvent`].
    pub fn set_on_event(&self, cb: impl FnMut(EmbedEvent) + Send + 'static) {
        self.events.set_callback(cb);
    }

    /// Removes any installed callback so subsequent events buffer for [`Self::drain_events`].
    pub fn clear_on_event(&self) {
        self.events.clear_callback();
    }

    #[cfg(all(target_arch = "wasm32", target_os = "unknown", feature = "wasm"))]
    pub(crate) fn set_local_on_event(&self, cb: impl FnMut(EmbedEvent) + 'static) {
        self.events.set_local_callback(cb);
    }

    /// Tears down this host handle.
    ///
    /// On a web multi-canvas island ([`mount_canvas`]), unmounts only this canvas while keeping
    /// sibling islands alive. On desktop (or a primary app), quits the underlying `App`. Emits
    /// [`EmbedEvent::Unmounted`] once and is safe to call repeatedly.
    pub fn unmount(&self) {
        if self.mounted.swap(false, Ordering::AcqRel) {
            self.events.push(EmbedEvent::Unmounted);
            self.events.clear_callback();
            #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
            if let Some(island) = &self.island {
                island.unmount();
                return;
            }
            self.app.quit();
        }
    }

    /// Borrows the underlying [`rune::AppHandle<EmbedState>`] for window lifecycle or theme calls.
    #[inline]
    pub fn app_handle(&self) -> &AppHandle<EmbedState> {
        &self.app
    }

    /// ROSAS: opens a secondary native window backed by its own retained tree & event queue.
    pub fn open_secondary(
        &self,
        id: String,
        title: String,
        size: (f32, f32),
        on_event: impl FnMut(EmbedEvent) + Send + 'static,
    ) -> Result<(), String> {
        if !self.is_mounted() {
            return Err("primary window is closed".into());
        }
        let slot = {
            let mut ids = self.secondary_ids.lock().unwrap_or_else(|p| p.into_inner());
            if ids.iter().any(|x| x.as_deref() == Some(id.as_str())) {
                return Err(format!("window `{id}` is already open"));
            }
            let free = ids
                .iter()
                .position(Option::is_none)
                .ok_or_else(|| format!("maximum of {MAX_SECONDARY} secondary windows reached"))?;
            ids[free] = Some(id.clone());
            free
        };
        let sec_events = Arc::new(EventQueue::new(self.limits.max_events_queued));
        sec_events.set_callback(on_event);
        let spec = SharedWindowSpec::new(
            id.clone(),
            title,
            sanitize_size(size),
            SECONDARY_VIEWS[slot],
        )
        .on_close(SECONDARY_CLOSES[slot]);
        let win_id = id.clone();
        let limits = self.limits;
        self.app.update_if(move |state, _tx| {
            state.secondary[slot] = Some(SecondaryState {
                id: win_id,
                store: TreeStore::new(limits),
                events: sec_events,
            });
            false
        });
        let win_handle = self.app.open_shared_window(spec);
        if let Ok(mut handles) = self.secondary_handles.lock() {
            handles[slot] = Some(win_handle);
        }
        Ok(())
    }

    /// ROSAS: closes the secondary native window with `id`.
    pub fn close_secondary(&self, id: &str) -> Result<(), String> {
        let handle = {
            let ids = self.secondary_ids.lock().unwrap_or_else(|p| p.into_inner());
            let Some(slot) = ids.iter().position(|x| x.as_deref() == Some(id)) else {
                return Err(format!("unknown window `{id}`"));
            };
            self.secondary_handles
                .lock()
                .unwrap_or_else(|p| p.into_inner())[slot]
                .clone()
        };
        if let Some(h) = handle {
            h.close();
        }
        Ok(())
    }

    /// ROSAS: dispatches one NDJSON `HostCommand` to secondary window `id`.
    #[cfg(feature = "json")]
    pub fn dispatch_secondary_ndjson(&self, id: &str, line: &str) -> Result<bool, PatchError> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(true);
        }
        let cmd = crate::json::parse_command_json(trimmed)?;
        let slot = {
            let ids = self.secondary_ids.lock().unwrap_or_else(|p| p.into_inner());
            ids.iter().position(|x| x.as_deref() == Some(id))
        };
        let Some(slot) = slot else {
            return Ok(false);
        };
        if matches!(cmd, HostCommand::Unmount) {
            let _ = self.close_secondary(id);
            return Ok(false);
        }
        let expected_id = id.to_owned();
        self.app.update_if(move |state, tx| {
            let Some(sec) = state.secondary[slot].as_mut() else {
                return false;
            };
            if sec.id != expected_id {
                return false;
            }
            let res: Result<bool, PatchError> = match cmd {
                HostCommand::ReplaceTree { tree } => sec.store.replace_tree(tree).map(|()| true),
                HostCommand::Patch { ops } => {
                    let r = sec.store.apply_ops(&ops);
                    let cmds = sec.store.drain_tx_cmds();
                    if !cmds.is_empty() {
                        flush_tx_cmds(cmds, tx);
                    }
                    r
                }
                HostCommand::PatchAnimated { ops } => {
                    tx.animated();
                    let r = sec.store.apply_ops(&ops);
                    let cmds = sec.store.drain_tx_cmds();
                    if !cmds.is_empty() {
                        flush_tx_cmds(cmds, tx);
                    }
                    r
                }
                HostCommand::WantRects { ids } => sec.store.set_want_rects(ids),
                HostCommand::Focus { id, ring } => {
                    if sec.store.contains(id) {
                        flush_tx_cmds([TxCmd::Focus { id, ring }], tx);
                        Ok(false)
                    } else {
                        Err(PatchError::UnknownNode(id))
                    }
                }
                HostCommand::Blur => {
                    tx.blur();
                    Ok(false)
                }
                HostCommand::ScrollTo { id, x, y, instant } => {
                    if sec.store.contains(id) {
                        flush_tx_cmds([TxCmd::ScrollTo { id, x, y, instant }], tx);
                        Ok(false)
                    } else {
                        Err(PatchError::UnknownNode(id))
                    }
                }
                HostCommand::ScrollIntoView { id } => {
                    if sec.store.contains(id) {
                        flush_tx_cmds([TxCmd::ScrollIntoView { id }], tx);
                        Ok(false)
                    } else {
                        Err(PatchError::UnknownNode(id))
                    }
                }
                HostCommand::SetKeymap { bindings } => build_keymap(&bindings).map(|km| {
                    tx.set_keymap(km);
                    false
                }),
                HostCommand::SetClipboard { text } => {
                    tx.copy(text);
                    Ok(false)
                }
                HostCommand::GetClipboard => {
                    let events = Arc::clone(&sec.events);
                    tx.read_clipboard(move |_s: &mut EmbedState, content, _tx| {
                        let text = content.has_plain().then(|| content.text().to_owned());
                        events.push(EmbedEvent::Clipboard { text });
                    });
                    Ok(false)
                }
                HostCommand::Unmount => Ok(false),
            };
            res.unwrap_or_else(|err| {
                sec.events.push(EmbedEvent::Error {
                    message: err.to_string(),
                });
                false
            })
        });
        Ok(true)
    }

    /// On `wasm32`, returns the underlying [`rune::IslandHandle`] when mounted via
    /// [`mount_canvas`].
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    #[inline]
    pub fn island_handle(&self) -> Option<&rune::IslandHandle> {
        self.island.as_ref()
    }
}
