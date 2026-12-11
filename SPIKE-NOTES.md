# M0 spike notes

Rosa's M0: a Colibri program opens a Rune window, draws a tree, and gets a press back. Pins:
Rune `a764d63ce3eb18aaf236a9b99dbd079afce57ac9` (anomalyco/rune, `dev`), Colibri
`978323f0ea1a0b51b72f87787020a5b0ff83b003` (jalatodeguerra/Colibri), Rust 1.99.1.

## Result

It works, on one design and without changes to either project.

- **Windowed** (Linux, X11 under Xvfb, Rune's CPU painter because the box has no GPU): the counter
  opens, and real X button presses (XTEST) took the text from "Pressed 0 times" to "Pressed 3
  times". Not run on Windows or Wayland, and not in CI (CI has no display).
- **Headless** (`cargo test`, no display, no GPU): `Headless` in `crates/rosas-run/src/headless.rs`
  drives the same Colibri program against Rune's `HeadlessEmbed`; the test presses the button by
  key and asserts "Pressed 1 times".

## Design that worked

- **Threads.** Rune owns the process main thread (`App::try_run`, winit, no `with_any_thread`).
  The Colibri `Vm` is `!Send`, so it is *created* on a second thread (256 MiB stack, as the Colibri
  CLI does) and never leaves it. `rune_embed::EmbedHandle` is `Send + Clone`, so the Vm thread
  drives Rune with it directly; no channel is needed in that direction. Events go the other way
  through `EmbedHandle::set_on_event` into an `mpsc` channel. `Colibri #243` (Vm on the main
  thread) is therefore not needed for Windows and Linux.
- **The binding is two functions** (`crates/rosas-run/src/native.rs`, module `rosas_native`):
  `send(line: str) -> Result[()]` takes one NDJSON `HostCommand` (`{"cmd":"replace_tree",...}`,
  parsed by `rune_embed::dispatch_ndjson_line`), and `next_event() -> str` returns the JSON of the
  next `EmbedEvent`. `next_event` waits with `Ctx::run_async`, so other coroutines keep running
  (the main fiber runs the event loop while it waits). When the window closes it returns
  `{"type":"unmounted"}`, and keeps returning it. No separate "window closed" function.
- **No Colibri-side Rust types.** The tree and the events cross as JSON text. Colibri builds
  structs (`rosas/wire.colibri`) that mirror rune-embed's `TreeSpec`/`NodeProps` and uses
  `json.encode` (`@skip_none` leaves unset props out); events decode with `json.decode` and
  `@rename("type")`.
- **Handlers never cross into Rust.** Each render fills a `Map[str, fn()]` keyed by element key
  (explicit `.key("add")`, or `~<node id>` for a pressable element without one); a `press` event
  with that key looks the closure up. As in plan section 4.
- **Headless driver.** `Vm::load_from_deferred` + `start_entry` + `tick`/`entry_step`: the program
  is a coroutine, the test ticks it and acts like a user between ticks. Everything is on the test's
  thread (`HeadlessEmbed` is created next to the `Vm`).

## Measurements

Box: 4 cores (`nproc` = 4), `cargo build -j 4`, crates already downloaded (`cargo fetch` first,
about 25 s).

| What | Time |
|---|---|
| cold `cargo build -j 4` (dev profile) | 3 min 9 s (user 8 min 10 s) |
| cold `cargo build --release -j 4` | 7 min 2 s (user 23 min 29 s) |
| rebuild after editing `rosas-run` (dev) | about 4 s |
| `target/` after dev + release + clippy | 11 GB |

The 2,000-node tree (`bench/tree`: 110 rows of one row, six cells with text, two buttons and a
label; 1,981 nodes, 297,795 bytes of JSON). Release build, mean of 20 runs after 3 warm-up runs,
three separate runs shown as a range:

| Step | Release | Dev profile |
|---|---|---|
| build the `El` tree in Colibri | 4.3 to 4.8 ms | 24 ms |
| `El` to wire structs to JSON text (`json.encode`) | 7.8 to 9.0 ms | 49 ms |
| Rune `replace_tree` (parse, validate, store; headless, no layout or paint) | 5.1 to 6.3 ms | 22 ms |
| Colibri side per frame (build + encode) | 12 to 14 ms | 73 ms |
| everything before Rune lays out and paints | 18 to 20 ms | 95 ms |

So a full rebuild of 2,000 nodes costs more than a 60 Hz frame (16.7 ms) before Rune paints
anything. Fine for event-driven redraws of small views (cost is linear: about 10 ms per 1,000
nodes); keyed diffing in Colibri, sending only patches (M1, plan section 3), is needed for big
views, and so is not rebuilding unchanged subtrees. Most of the cost is Colibri's interpreter
(the Rust side, Rune's parse and store, is 5 ms).

One alternative was measured and dropped: writing the JSON by hand with a `StrBuilder` (no wire
structs, one pass over the `El` tree) took about 17 ms for the encode step, 2x slower than
`json.encode` of structs. Keep `json.encode`.

Run it: `cargo run --release -p rosas-run -- --headless bench/tree`.

## Colibri gaps and friction

Each of these has a workaround in the code; none blocked the spike.

1. **No downcast from an interface value to its concrete type.** `View` is an interface; the
   handler in `cx.handler(fn(c: Counter) {...})` needs the `Counter` back. The compiler says
   "the interface `View` has no method `as`" (`as[T]`/`is[T]` exist only on `Error`). The spike
   passes the view explicitly: `cx.handler(self, fn(c: Counter) {...})`
   (`rosas/lib.colibri`, `Cx.handler`). The plan's one-argument form needs downcasting, or
   `Cx` generic over the view type (`Cx[Counter]`, which then makes `View.render` generic in a way
   the interface syntax may not express: untested).
2. **No re-export.** "Nothing is re-exported" (tour, Modules and visibility): a package's
   public API must be defined in `lib.colibri` itself, or users `import rosas.thing` and name
   things `thing.El`. Splitting `rosas` into files for the kit (`rosas-kit`) will want
   `pub import` / `pub use`, or at least `pub type El = el.El` (untested).
3. **Private fields block read access across packages.** `El.children` is private, so a bench
   outside the package could not count nodes (`rosas.node_count` added); `Handler.run` had to be
   `pub` to build a `Handler` from the bench. There is no way to say "readable, not writable".
4. **Embedder cannot wait for a coroutine's external wake in tick mode.** With
   `start_entry`/`tick`, a coroutine blocked in `Ctx::run_async` is made runnable by a pool thread,
   but a host that drives `tick` itself has no "sleep until a wake or the next timer" call
   (`Vm::next_wake` gives the timer part only; the wake-up channel is internal to
   `run_event_loop`). `Headless::until` therefore polls, ticking and sleeping 1 ms. Cheap, but it
   makes headless tests timing-dependent. A public `Vm::wait_wake(timeout)` or a `tick_until`
   would fix it.
5. **Two entry paths.** `Vm::run_main` and `start_entry`+`tick` both work, but they are two worlds: the windowed
   path uses `run_main` (the main fiber runs the loop while `run_async` waits), headless uses the
   deferred entry. A test cannot run the exact same entry as production. Not a bug; it is why
   `rosas-run` has two backends.
6. **A `.cbi` for the host module.** `rosas_native` exists only at runtime (`register_fn`), so
   `colibri check` and the editor cannot resolve `import rosas_native`. `Vm::interface_text()`
   can generate it; the spike does not ship one. Same for `colibri test` of the package outside
   `rosas-run`.
7. **Small things.** `{`/`}` in an interpolated string must be doubled, which hurts JSON built by
   hand (the experiment above). Package names allow no `-` (`tree-bench` is refused; the error does
   not say why). Literal ints do coerce to `float` parameters (`.pad(16)`), which is good.
   `json.decode` ignores unknown keys, which made the `EmbedEvent` decode easy.
8. **Not tried:** `Vm` with `Cap::Fs` etc. (the spike installs `colibri_std` with no capabilities,
   which is enough for `json`, `time`), the `native` (Cranelift) tier, `colibri test` blocks.

## Rune: what was not public, and what was wrong

Everything needed is public API: `rune_embed::{build_app, EmbedHandle, EmbedOptions, HeadlessEmbed,
HostCommand, EmbedEvent, NodeId, NodeKind, dispatch_ndjson_line, parse_command_json,
encode_event_json}`, `rune::{App::args, App::try_run, Env, Runtime::try_click}`. No fork or patch of
Rune was needed beyond its own `[patch.crates-io]` list (copied exactly, no
"patch not used" warning).

1. **Bug at this rev: node lookup by `embed:<id>` finds nothing.** `embed_view` wraps every node
   that has no text input below it in `memo_with_hash(id.memo_key(), ..)`, and the memo renames the
   element's key to `embed:m:<id>` (debug builds say so: ``memo("embed:m:2", ..) ... replaced its
   root's key "embed:2" with "embed:m:2"``). But `HeadlessEmbed::click_node`, `try_click_node`,
   `node_rect`, and the `Focus`/`ScrollTo`/`ScrollIntoView` commands (`NodeId::element_key()`)
   all look for `embed:<id>`. A copy of rune-embed's own `counter_press_and_incremental_text_patch`
   test fails here with `cannot click "embed:3": no live element with that key`. Workaround in
   `headless.rs`: click through `HeadlessEmbed::runtime_mut().try_click("embed:m:<id>")`. The
   item that is not public is `NodeId::memo_key()` (`pub(crate)`); the key is rebuilt with
   `format!`. Worth an upstream issue (or a fix that keys the memo as the element key).
   Real clicks in a window are not affected: events carry the id from the handler, not the key.
2. **Window title is `&'static str`** in `EmbedOptions` and fixed at `build_app`; no runtime
   setter was found on `AppHandle`. So `App.window("Counter", ..)` ignores the title for now
   (`rosas-run` uses "Rosa's"; the CLI could `Box::leak` one). Initial size is also launch-time only.
3. **`App::run`/`try_run` reads the process command line** as Rune flags in debug builds (and
   release builds with the `tooling` feature): `--snap`, `--script`, `--size`, ... would be taken
   from `rosas-run`'s own arguments. `window.rs` passes `.args(Vec::new())` so ours are ours. A
   later `--snap` passthrough would be useful for screenshot tests.
4. **Debug-build warning on every run** (`memo ... replaced its root's key`, see 1) goes to
   stderr; `RUNE_PERF_WARN=0` silences it (CI sets it).
5. **Linux runtime libraries.** The windowed run needs `libxkbcommon-x11.so.0` (X11) or
   `libwayland-client.so.0` + `libxkbcommon.so.0` (Wayland) at run time, via `dlopen`: a missing one
   gives a clear error, not a build failure. The headless path needs none. No Vulkan driver is
   fine: Rune falls back to its CPU painter and says so.
6. Layout default: a `col`'s children stretch across, so the example button spans the window
   (seen in the Xvfb screenshot; `.align("start")` on the column should fix it, untried).

## Not done in M0

Diffing/patches, `notify()` from child views and multiple windows, text input, focus, keyboard,
themes, `colibri test` support, window title, a `.cbi` for `rosas_native`, anything on macOS.
The CI workflow (Ubuntu and Windows) is written but unrun: it could not be tried from here.


# M1 notes (core)

## What was built

- **Diff** (`rosas/lib.colibri`, `Surface`). `Surface.update(root)` returns the NDJSON line to
  send: `replace_tree` on the first render (or if the root's kind changed, or after Rune refused a
  patch: `Surface.reset`), otherwise one `{"cmd":"patch","ops":[...]}` with only the differences,
  or nothing. Children are matched by `.key()`, else by index among their siblings, and only if
  the kind is the same. A matched node keeps its Rune `NodeId`; a new one gets the next id from a
  counter that never reuses ids. Ops used: `create` (+ `set_children` for a new subtree),
  `set_text` (when only the text of a `text` node changed), `set_props` (whole prop set of a node
  that changed), `set_key`, `remove` (recursive), `insert_child` (new children, when the kept
  ones are still in order) and `set_children` (when kept children moved). Same count, kinds and
  keys at each position takes a fast path with no lookup table.
- **Handlers are routed by node id**, not by key: `press`/`hover` events carry `id`, and each
  render refills `Surface.press`/`Surface.hover` from the nodes it visits. Keys are only for
  identity among siblings and for tests, so two views may use the same key.
- **Props are a list.** Builders push `wire.Prop` enum cases onto `El.st` (in the order called);
  `wire.to_props` folds them into the `Props` struct only when a node is created or changed.
  Comparing two lists of ~4 cases is about 5x cheaper than `==` on the 51-field `Props` struct
  (2.1 us each), which was half of the diff. Cost: the same props set in a different order show as
  a change (harmless, one `set_props`).
- **Child views.** `gui.view(v)` makes a `view` element; before diffing, `resolve` replaces it by
  `v.render(child_cx)` (recursively), and the result takes the element's key. Each child gets a
  `Cx` with `parent`, `notify` walks up the chain. M1 re-renders the whole tree on any notify and
  relies on the diff.
- **Wake.** `rosas_native.wake()` pushes `Incoming::Wake` into the event channel (the channel now
  carries `Incoming::{Rune(event), Wake}`); `next_event` returns `{"type":"wake"}` for it, and the
  app loop just goes round and renders if `cx.dirty`. `Cx.notify` on the root calls it when the
  flag goes from clean to dirty; a handler's notify causes one spurious wake (a no-op iteration).
  Chosen over a `next_event` timeout because it needs no polling and no timer.
- **Headless driver.** `Headless::advance(seconds)` advances the scheduler's *virtual* clock
  (`Vm::tick(dt)`), so `wait(0.1)` in a test program is due after `advance(0.1)` with no real
  sleeping. `commands()` returns what the program sent (`replace_tree` / `patch` with op kinds).
  The one remaining real-time part is the hand-off from the wake to the blocked main fiber
  (a pool thread), which `Headless::until` polls (see gap 4 of M0).

## Numbers

Same box (4 cores, noisy), release, `bench/tree` (1,981 nodes), mean of 50 runs after 3 warm-up
runs, five separate runs shown as a range, typical value in brackets:

| Step | Time |
|---|---|
| re-render, 1 node changed: build `El` tree | 2.4 to 3.9 ms (2.7) |
| same: diff against the previous tree + encode the patch (70 bytes) | 3.3 to 5.5 ms (3.5) |
| **same: Colibri side per frame (build + diff + encode)** | **6.1 to 9.4 ms (6.1)** |
| same: Rune applies the patch (headless, no layout/paint) | 0.02 ms |
| full render (`replace_tree`): build / assign ids + encode / Rune | 2.7 ms / 19 to 21 ms / 3.5 to 4.8 ms |

The one-node re-render is down from about 13 ms (M0 sent the whole tree: 18 to 20 ms) to about
6 ms, a little under the 8 ms target but not "well under": 2 ms of it is the user's `render`
building 2,000 `El`s and 3.5 ms is the walk and compare of 2,000 nodes in the interpreter. The
first full render got slower than M0 (about 21 ms against 12 to 14 ms) because the props are
folded into structs at encode time now; it happens once. Ideas not done: skip a subtree whose
view did not change (needs a `dirty` per view; M1 re-renders from the root), memoize `render` of
child views, a native (Cranelift) tier.

## Colibri gaps found in M1

1. **`==`/`!=` on a wide struct is slow** (about 40 ns per field in the interpreter), so a flat
   style struct of 51 optional fields cost 2.1 us per compare. Worked around with the enum list
   above. A cheaper derived `Eq` (or a `Eq` that stops at the first difference and starts with the
   fields most likely to differ) would help every diffing library.
2. **No `Option` of a struct field can be flattened in JSON** (no `@flatten`), so props could not
   be grouped (layout/text/paint) and still encode to Rune's flat `NodeProps`.
3. **Still no downcast of an interface value** (M0 gap 1): `cx.handler(self, fn(c: Counter) ..)`
   keeps the explicit `self`.
4. **`ok` is a reserved word** even as a local variable name (`let ok = ...` is refused); small,
   but it hit `ok`/`err` style names. Bare `}` in a plain string must be doubled too (`"]}}"`).
5. **A host function that wakes a blocked `run_async` from another coroutine works**, but the
   embedder still has no `Vm::wait_wake` (M0 gap 4), so the headless driver polls.

## Rune: what limits the kit

- **No image node** in `NodeKind` (`box`, `row`, `col`, `spacer`, `text`, `text_input`): images
  are not possible through the embedding protocol at this rev.
- **No hover/pressed style**: `NodeProps` has `on_hover` (an event) but no conditional fill. The
  kit offers `on_hover(fn(bool))` + `cx.hover_handler` so a view can re-render another fill (one
  `set_props` per change). The hover event path is not covered by a headless test (the headless
  driver has no pointer-move helper that reports hover), only that Rune accepts `on_hover`.
- `clip`, `corners`, `want_rect`, `focusable` and the text-input props exist in `NodeProps` but are
  not in the kit yet (text input is M2).
- `stack` is a plain `box` with `.absolute(x, y)` children; its default child flow is not checked
  against a screenshot.
- The M0 memo-key click bug still applies (headless clicks use `embed:m:<id>`).


# M2 notes (input)

## Decision: keys and drag come from a vendored rune-embed (option b)

Option (a), a hook `rune-embed` already offers, does not exist for either:

- `EmbedEvent` has no key or drag variant; `NodeProps` has no `on_drag`, `on_key` or action flag.
- The El tree is built inside `embed_view`, and the only way into the event queue
  (`EmbedState::emit`) is `pub(crate)`. A wrapper view (`embed_view` is public) would need its own
  state and its own `EmbedHandle`, whose fields are private; `build_app` is the only constructor.
- Rune's own `App` has `on_key`/`on_key_capture`/`keymap`, but they are `fn` pointers over
  `&mut EmbedState`, which has nothing to put an event into; and `HeadlessEmbed` would not run
  them at all (it builds its `Runtime` internally), so no test could cover them.

So `crates/rosas-embed` is `rune-embed` at the pinned rev (same as `Cargo.toml`), MIT, licence
kept, differences listed in [crates/rosas-embed/VENDORED.md](crates/rosas-embed/VENDORED.md)
(about 400 lines of diff, each marked `ROSAS`). The Rune and Colibri pins did not change.
What the copy adds: `SetKeymap` + `Action` events (Rune's own `Keymap`, so chords, multi-stroke
sequences and focus-bubbling dispatch are Rune's), `on_drag` + `Drag` events, `on_scroll` +
`Scroll` events, clipboard commands, `newline_on_return` for multi-line fields, and the fix for
the memo-key bug of M0 (so `Focus`, `ScrollTo`, `ScrollIntoView` and node clicks work).

## What was built, per item

1. **Text field.** `gui.input()` (single line) and `gui.textarea()` (multi-line; Rune's
   `TextInput` supports it: Enter breaks the line, Ctrl+Enter submits; Rune's own default is the
   reverse, so `newline_on_return` was added). `.value(s)`, `.placeholder`, `.secure`,
   `.read_only`, `.max_len`, `.on_input(fn(str))`, `.on_submit(fn(str))`; `cx.input_handler(self,
   fn(v, str))` makes the handler (re-renders). Without `.value` the field is uncontrolled (Rune
   keeps the text, no re-render). **seq/ack:** every `input`/`submit` event carries Rune's `seq`;
   the `Surface` remembers the latest per node (`ack`) and sends it with the value on the next
   render (`ack_seq` in `set_value` / `set_props`). Rune drops a value whose `ack_seq` is older
   than the field's own counter, so a render that answers keystroke 1 never overwrites keystroke
   2. The program may also change the text (upper-casing, clearing on submit): the value goes
   back with the acknowledged `seq`, and Rune takes it. When only value and ack differ the diff
   sends the `set_value` op, not a whole `set_props`.
2. **Focus.** `cx.focus(key)`, `cx.blur()`; `.on_focus(fn(bool))` (`cx.focus_handler`);
   `.focusable(bool)`; buttons are now focusable. Tab / Shift+Tab are Rune's, in tree order
   (tested: name, notes, upper, free, go, and back). Commands queue and run *after the next
   render*, so `c.shown = true; cx.focus("b")` in one handler focuses an element that did not
   exist yet.
3. **Keys and actions.** `gui.keymap([gui.bind("ctrl-s", "save"), gui.bind("g g", "top")])`,
   `App.keymap(km)` (or `cx.set_keymap(km)` at run time), `El.on_action("save", handler)`. An
   action goes to the focused element and up its ancestors, to the first that handles it; with
   nothing focused it starts at the root, so window-wide actions go on the root element of the
   root view. `ctrl-s` and Rune's `ctrl+s` both parse. A binding that starts with a typing
   character (`n`) is automatically switched off while a text field has focus (verified in a real
   window and headless); chords (`ctrl-s`), Escape, Tab, F-keys still work inside fields.
   Not done: raw key events (`on_key(fn(Key))`), key contexts / `when` predicates in `gui.bind`,
   per-element `key_context`, unbinding.
4. **Clipboard.** Copy/cut/paste inside inputs are Rune's (tested: Ctrl+A, Ctrl+C, then Ctrl+V into
   another field, through Rune's in-memory clipboard in headless). `cx.copy(text)` and
   `cx.read_clipboard(fn(str?))`. The read is a callback, not `get() -> str`: the window answers
   through the event loop, which the app loop owns, so a blocking call from a handler cannot
   return the answer. Not tested against the OS clipboard (no desktop session here).
5. **Scrolling and long lists.** `cx.scroll_to(key, x, y)` (eased), `cx.scroll_to_now`,
   `cx.scroll_into_view(key)`, `.on_scroll(fn(gui.Scroll))` (offset, max, viewport size).
   `gui.VirtualList.new(key, row_h)`: fixed row height, a window of rows plus overscan between two
   empty blocks of the right height; re-renders only when the visible rows come within half the
   overscan of the drawn edge. `scroll_to_row`. Rune's own `virtual_rows` is an `El` builder with
   a row closure (Rust side), so it cannot be reached through a retained-tree protocol; the
   helper is Colibri-side windowing, as the task allowed. Rows must have one height; variable
   heights are not supported.
6. **Drag.** `.on_drag(fn(gui.Drag))` (`cx.drag_handler`): `phase` "down"/"move"/"up", `x`/`y`
   (in the element), `wx`/`wy` (in the window), `dx`/`dy`, `cancelled`. For drop targets,
   `.on_layout(fn(gui.Rect))` (`cx.layout_handler`) reports an element's window rectangle and
   `Rect.contains(wx, wy)` does the hit test; the `drag` test program drops a card on the column
   under the pointer. Rune's drag starts after a few points of travel (down, then moves); an Up
   with `cancelled` is an abort.
7. **Headless tests** (`tests/m2.rs`, 19 tests, no sleeps): `Headless::settle()` runs the program
   until it has taken every event Rune emitted and is waiting for the next, counted by a pair of
   counters in `native.rs` (events put in the channel vs. taken out by `next_event`, plus a
   "waiting" flag), with Rune frames in between; it ends on a condition, not a delay. New driver
   methods: `key("ctrl-s")`, `type_text`, `type_burst` (events pile up unseen: the stale-echo
   case), `focus`, `focused`, `click_at`, `pointer_down/move/up`, `wheel`, `scroll_offset`, `rect`,
   `input_value`, `input_seq`, `animate`, `clipboard_text`. This also removes the M0/M1 gap-4
   polling for these tests (the older tests still use `until`).
8. **Example** `examples/form`; `bench/list`.

Also checked by hand in a real X11 window (Xvfb, Rune's CPU painter, keys and pointer injected
with XTEST, since no window manager gave the window focus a `XSetInputFocus` was needed): typing
into the form, Tab, Ctrl+S with a field focused, `n` typed into a field (a letter, not an
action), and dragging the card of the `drag` program onto another column. Not run on Windows or
macOS.

## Numbers

Same box (4 cores, noisy), release unless noted, `bench/list` (`rosas-run --headless bench/list`),
three runs, typical value:

| What | Time |
|---|---|
| 10,000 rows as elements (50,002 nodes, 5.4 MB JSON): build / encode / Rune `replace_tree` | 85 ms / 860 ms / 150 ms |
| the same, dev profile | 480 ms / 4.4 s / 590 ms |
| `VirtualList`, first render (99 nodes, 11 KB): build + encode + Rune | 2.1 to 3.8 ms |
| window moves 40 rows (every row replaced, 22 KB patch) | 3.2 to 3.6 ms |
| window moves 3 rows (2.5 KB patch) | about 1.0 ms |

So the 10,000-item list that cannot be sent whole (about 1.1 s before Rune lays out anything) costs
one frame to start and about 1 ms per scroll step. Rune's layout and paint of the 50,000-node
version were not measured (headless `frame` of it was not timed); the virtual one lays out 99 nodes.
The scroll step has a longer path in a window: Rune scroll event, Colibri re-render, patch back,
so rows near the edge appear one or two frames late; the overscan (8 rows, adjustable field) is
what hides that. Not measured in a window (CPU painter here). Keystroke cost is one `render` of
the view (the whole tree is rebuilt, as in M1) plus a 100-byte `set_value`.

## Colibri gaps found in M2

1. **Still no downcast of interface values** (gap 1 of M0): every handler builder needs the
   explicit view (`cx.input_handler(self, fn(f: Form, t: str) ..)`), and now there are six of
   them (`handler`, `hover_handler`, `input_handler`, `focus_handler`, `drag_handler`,
   `scroll_handler`, `layout_handler`).
2. **Cross-package privacy again**: a struct literal for a class with private fields is refused
   outside the package (`gui.Cx {}` in the bench), so constructors (`Cx.new()`) and accessors
   (`VirtualList.first_drawn()`) are needed for what a user may read.
3. **No `fn` default/optional parameters or overloads**, so `scroll_to` / `scroll_to_now` are two
   methods.
4. A `fn(str?)` parameter does not accept a `fn(str)` (reasonable), but there is no short form
   for the common "ignore none" adapter.
5. `{`...`}` in strings is still doubled (`"{{"`), and a `match` on an enum needs every case:
   adding eight props meant editing `to_props` and the enum in two places.

## Rune gaps and surprises found in M2

1. **Keymap does not guard typing keys.** `Keymap::bind("n", ..)` eats `n` typed into a focused
   text field; the docs say to filter with `match_strokes_filtered`, which the runtime itself
   never calls. Worked around with a `TextInput` key context + `!TextInput` guard (VENDORED.md).
2. **Multi-line Enter submits** by default (chat-box style); `set_return_inserts_newline` exists
   on `TextEdit` but not as an `El` or embed prop. Added `newline_on_return`.
3. **A paste arrives a few frames after the key** (headless: a 60 Hz frame after Ctrl+V was not
   enough; 0.1 s was), so the headless `key()` helper runs 0.1 s of virtual time.
4. **Mouse wheel sign**: a negative `dy` scrolls down in `Runtime::wheel`.
5. **Buttons are not focusable by default** (no Tab stop) unless `focusable: true`; the kit's
   `button()` now sets it.
6. The memo-key bug (M0 Rune item 1) is fixed in the vendored copy; its upstream test had never
   passed at this rev. Worth an upstream issue.
7. `EmbedOptions` still has no way to set the title or focus the window at run time; and in an
   X11 session without a window manager the window never gets keyboard focus on its own.

## Not done in M2

Raw key events and key contexts in the Colibri API; variable-height virtual rows; IME/composition
specifics (Rune's); selection/caret control from Colibri (`SetValue` has a `selection` field the
kit does not expose); the hover *style*; text input `input_mode` / `text_align` / colours as
builders (`placeholder_color`, `caret_color`, `selection_color` exist in `NodeProps`).


# M3 notes (component kit and theme)

## Design

- **Theme** (`rosas/lib.colibri`, `Theme`): a class of public fields, so an app overrides a token by
  assigning it (`t.accent = ..`) or with `with_accent(c)`, which derives hover, pressed, tint, text-on-tint,
  text-on-accent (white or ink, whichever reads) and the focus ring from one colour. Light and dark
  are `Theme.light()` / `Theme.dark()`; the look is neutral greys with one indigo accent (Linear/Zed
  direction), the same on every OS. Colours are hex strings (Rune takes `#rrggbbaa`, so scrims and
  transparent ghost fills are plain colours). `Theme.low_contrast()` lists text pairs under WCAG AA
  4.5 (the light and dark themes pass; a yellow accent does not, until `with_accent` fixes the text on it).
  There is no shadow property in the embedding protocol, so "elevation" is `raised` surface + `border`.
  `App.theme(t)` fills the root element with `bg` and sets `cx.theme()`; `cx.set_theme(t)` re-renders
  (one patch of `set_props`, no tree change). Without `App.theme` the window keeps Rune's own
  background, so the M1/M2 examples (written for Rune's dark default) look as before.
- **Components are recipes.** The core got `gui.component(kind, build)`: an element whose props and
  children are made by `build(e)` when the app *resolves* the tree for a render, not when the
  component function returns. So `ui.button(cx, "Save").primary().key("save").w(120.0)` works in any
  order: `.primary()` is an option (`e.opt("variant", "primary")`, added by the kit through an
  `impl gui.El` block in another package, which Colibri allows), and `build` reads options, the key and
  `disabled` when it runs. What the caller set on the element comes after the recipe's props (so wins)
  and the caller's handlers replace the recipe's. This gives one API style for every component
  (builder-style like the core elements, plain `El` values that sit in `children([..])`), without
  default arguments or overloads, which Colibri lacks.
- **Controlled, with kit state in `Cx`.** The app owns the value (`checked`, `selected`, `size`) and
  passes `fn(new)`. What the user should not have to keep (hover, an open popup, the highlighted row,
  a tooltip's timer generation, the focus a dialog returns to) lives in `UiState`, shared by every
  `Cx` of the window, under the component's key: `cx.get_flag/set_flag`, `get_num/set_num`,
  `get_str/set_str` (`set_*` re-renders on change, `put_*` does not, for use inside `render`). A
  component without a key still works but has no hover feedback (the state needs a name).
- **Top layer.** `cx.overlay(el)` queues an element; after resolving the tree, `App.run` appends the
  queued ones as the last children of the root element (absolute, window points), so they paint over
  and hit-test before the page. Popups (select, menu), dialogs, tooltips and toasts use it. The popup
  position comes from the trigger's `on_layout` rect (stored in `UiState`); the window size from an
  `on_layout` on the root (`cx.window_w()`), so a popup flips above its trigger near the bottom and
  stays inside the window sideways. Verified: absolute offsets are relative to the root's border box
  (the select popup's left edge equals the trigger's, with a padded root).
- **Keys.** `ui.keymap(extra)` binds Esc (`ui.close`), Up/Down/Left/Right (`ui.up`, `ui.down`,
  `ui.left`, `ui.right`) and Enter (`ui.activate`) with the context `!TextInput`, so fields keep their
  arrow keys and Enter (new `gui.bind_when(keys, action, when)`; `Keymap` pairs became triples).
  Components handle the actions with `on_action` on the element that has the focus or an ancestor:
  popups put the focus on a row (`cx.focus`) and the arrows move it; a list or tab bar handles
  Up/Down or Left/Right; a dialog's card and its layer handle `ui.close`. Space on a focused
  control is Rune's; Enter is ours (`ui.activate` runs the control's press handler: components set
  the option `activate`).
- **Timing.** `cx.after(secs, f)` starts a coroutine (`wait`, then `f()`, then `notify`). The tooltip
  uses a generation counter so a timer of an earlier hover cannot show the tip; toasts remove
  themselves by id. Tests advance virtual time (`Headless::elapse`); no sleeps.

## Components, and what was skipped

Done: button, checkbox, switch, text field, text area (label, help and error line), select,
tabs, list (strings or your own rows), split pane (horizontal and vertical, `min_size`), dialog
(Esc, focus in, focus back), menu and a menu at a point (`popup_menu`), tooltip (0.5 s), toasts
(auto-dismiss, manual dismiss), badge, label chip (any colour), avatar (initials, colour from the
name), and small text helpers (`text`, `muted`, `heading`, `card`, `divider`).

Not done / partial:
- **Context menu by right click**: the embedding protocol only reports the primary press, so there is
  no right-click or long-press to open one. `popup_menu(cx, key, open, x, y, ..)` is the menu; the app
  must open it from something it can detect.
- **Focus trap in dialogs**: Tab can still leave the dialog (Rune has layer-scoped focus, but nothing
  reaches it through the embed). The dimmed layer and the card take the focus, so Esc always works
  after a click inside.
- **Icons**: no image node. The check mark, chevron and close use text glyphs (`✓ ▾ x`); they render
  here (Linux, Rune's bundled font) but were not checked on Windows or macOS.
- **Hover and pressed styles** are re-renders (one `set_props` per change, see the hover test); there
  is no pressed state, only hover and focus.
- **Rune's focus ring** is drawn when a component moves the focus programmatically (`Focus` with
  `ring`), including onto a popup row or the dialog card (visible in the screenshots as a blue
  outline); the embed has no prop to turn it off or restyle it.
- Combobox/autocomplete, date picker, slider, radio group, progress, table: not in the plan's list.

## Tests

`crates/rosas-run/tests/m3.rs`: 18 tests, no sleeps (`cargo test -p rosas-run --test m3`): button
press/disabled/hover fill; checkbox and switch by click, Space and Enter; text field typing and error
line; select (open, choose, Esc, outside click, keyboard, flip/position under the trigger, top layer);
menu and point menu; tabs (click, arrows, ends); list (click, Up/Down, ends); dialog (focus in, Esc
closes, focus returns, button closes); split drag (+60 points, then clamp at the minimum); toast
(gone after 3.0 s of virtual time, not at 2.9 s; manual dismissal and its late timer); tooltip
(not before 0.5 s, gone on leave, a cancelled visit does not show later, second visit restarts the
delay); runtime theme switch and accent override (patches only); both themes' contrast; the gallery in
both themes (every key laid out with a size, one patch per switch, every overlay opens in dark, no
second `replace_tree`, so Rune accepted every prop). New driver methods: `Headless::start_sized`,
`hover`, `unhover`, `elapse` (virtual time then settle), `has`, `fill`.

## Numbers

Release build, same noisy 4-core box, headless (no paint), `cargo test --release -p rosas-run --test m3
-- --ignored --nocapture`:

| What | Time |
|---|---|
| gallery: Colibri load + first render + settle (158 nodes) | about 65 ms |
| gallery: one hover move (leave one button, enter another: two renders) | about 10 ms, so about 5 ms a render |
| gallery: theme switch (re-render with every colour changed) | about 11 ms |
| `bench/tree` one-node re-render, Colibri side (2,000 nodes) | 9.2 ms in this run (M1: 6.1 to 9.4), within noise |

A render builds recipes at resolve time (each component runs a closure and a few dozen builder
calls), so a page of components costs more per node than raw elements; at gallery size it is
about 5 ms. A page of a few hundred components would be a noticeable fraction of a frame; the
fix would be to skip subtrees whose view did not change (not done, as in M1).

PNGs of the gallery in light and dark, with a select, a menu, a dialog, a tooltip and a toast
open, were rendered with Rune's CPU painter in an X11 window (Xvfb, pointer and keys injected with
XTEST) into `/home/claude/rosas-shots/` (outside the repository). Seen and fixed from them: text
colour missing in `ui.list` rows, a dialog body that ran past the card (text now wraps), a
disabled switch track that vanished on dark, the placeholder not centred in the field.

## Colibri gaps found in M3

1. **No default or named arguments, no overloads**: every option of a component would be a
   parameter. Worked around with recipes and `opt`.
2. **`impl` on a type from another package works** (`impl gui.El { pub fn primary(self) .. }` in the
   kit), but only through `pub` members: `El`'s fields are private, so the kit cannot touch `st` and
   `children` and needed public accessors (`key_str`, `get_opt`, `is_disabled`).
3. **No float `pow`** and no `x.chars().first()`: contrast needs `u^2.4`, done as
   `u^2 * u^(1/4) * u^(1/8)` with `sqrt`; hex digits through `"0123456789abcdef".find(c)`.
4. **`ok`/`err`/`some` are reserved names** (hit again in `err` for an error message variable).
5. **Still no downcast of interface values**: `bool_handler`, `int_handler`, `float_handler` joined
   the other seven view-taking handler builders.
6. **No `colibri` CLI in this container**, so `colibri check` was not available; programs were
   checked by loading them in `rosas-run`. The compiler's messages were good (name, line, column).
7. A closure may capture and call `cx` freely, and `go fn() { .. }()` in a handler works with the
   headless virtual clock.

## Rune gaps and surprises found in M3

1. **No shadow, no image, no right-click/long-press event, no hover or pressed style** (see above).
2. **A disabled element still gets press events**: a click on a node with `disabled` reached the
   program's handler in the headless run; the kit ignores presses on disabled elements (the `Surface`
   does not register their handler).
3. **Size precedence is fixed**: `w_full` beats `w_fit` beats `w` regardless of call order, so a
   component that sets `w_fit` could not be given a width afterwards; the kit never sets `w_fit`. A
   `col` still stretches a button across it: put buttons in a `row`, or give the column
   `.align("start")` (the gallery does).
4. **Rune applies size changes with a short animation**: a pane resized by a drag has not reached its
   final width on the next layout; tests `animate(0.5)` before reading the rect.
5. **Text size is not measurable from Colibri**, so the tooltip bubble's centring uses an estimated
   width; popups use the trigger's width, which is measured.
6. Whether `on_layout` re-reports a rect when a scroll container moves an anchor was not checked, so
   a popup open while its trigger scrolls may sit at the old position (the select closes on any
   outside click, which a wheel is not).

## Not done in M3

Focus trap in dialogs, scroll-aware popup anchors, a pressed state, keyboard type-ahead in lists
and selects, RTL, animations (open/close transitions), a way to turn off the focus ring, a `.cbi`
for `rosas_native`, anything on Windows or macOS.
