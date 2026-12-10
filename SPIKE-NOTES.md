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
