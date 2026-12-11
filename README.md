# Rosa's

A GUI library for the [Colibri](https://github.com/jalatodeguerra/Colibri) programming language,
built on the [Rune](https://github.com/anomalyco/rune) UI framework.

You write views in Colibri: classes with a `render` method that return a tree of elements. Rune
does layout, text, painting and input; Colibri decides what the tree is and what a press means.

```colibri
import rosas as gui

class Counter {
    count: int = 0
}

impl gui.View for Counter {
    fn render(self, cx: gui.Cx) -> gui.El {
        return gui.col().gap(12).pad(16).children([
            gui.text("Pressed {self.count} times"),
            gui.button("Add one").key("add").on_press(cx.handler(self, fn(c: Counter) {
                c.count += 1
            })),
        ])
    }
}

fn main() {
    gui.App.new().window("Counter", Counter {}).run()
}
```

## Status: M5 (speed and animation)

Not a released library yet; the API will change. [SPIKE-NOTES.md](SPIKE-NOTES.md) has the
measurements and the Colibri/Rune gaps found (M0 to M4 sections).

What works:

- **Keyed diffing.** The app keeps the tree it sent, diffs each render against it (by `.key()`,
  else by position among siblings) and sends one `patch` line with only the changes. The first
  render is a `replace_tree`; node ids stay stable.
- **Child views.** `gui.view(child)` (or `cx.child(child)`) embeds another `View` with its own
  `render`; `notify()` on any `Cx` re-renders.
- **Redraws from coroutines.** `notify()` wakes the app loop (`rosas_native.wake()`), so a
  coroutine started with `go` can change state and the window redraws without a UI event.
- **Elements and styles:** `row`, `col`, `stack`, `scroll`, `spacer`, `text`, `button`; size
  (`w`, `h`, fractions, min/max, `grow`), padding/margin, `gap`, `align`/`justify`, `fill`,
  `radius`, `border`, `opacity`, `cursor`, text size/weight/color/italic/mono/align/truncate,
  `on_press`, `on_hover`. No image (Rune's embedding protocol has no image node) and no hover
  *style* (only the hover event).

M2 adds input (see `examples/form`):

- **Text fields.** `gui.input()` and `gui.textarea()` (multi-line), controlled with
  `.value(s)` + `.on_input(cx.input_handler(self, fn(v: V, t: str) {..}))`, `.on_submit(..)`,
  `.placeholder`. Rune's seq/ack protocol keeps a late echo from overwriting typing.
- **Focus.** `cx.focus(key)`, `cx.blur()`, `.on_focus(fn(bool))`, `.focusable(bool)`; Tab and
  Shift+Tab move in tree order.
- **Keys.** `gui.keymap([gui.bind("ctrl-s", "save"), gui.bind("n", "new")])` on the app
  (`.keymap(km)`), `.on_action("save", handler)` on any element (window-wide ones on the root
  element). A plain-letter binding is off while a text field has focus.
- **Clipboard.** Copy and paste in fields are Rune's; `cx.copy(text)`, `cx.read_clipboard(fn(str?))`.
- **Scrolling.** `cx.scroll_to(key, x, y)`, `cx.scroll_into_view(key)`, `.on_scroll(..)`;
  `gui.VirtualList` renders only the visible rows of a long, fixed-row-height list.
- **Drag.** `.on_drag(fn(gui.Drag))` and `.on_layout(fn(gui.Rect))` for hit-testing drop targets.
- Key and drag events are not in `rune-embed`, so it is vendored as `crates/rosas-embed`
  ([VENDORED.md](crates/rosas-embed/VENDORED.md)).

M3 adds a theme and a component kit (see `examples/gallery`, `rosas-kit/`):

- **Theme.** `gui.Theme.light()` / `gui.Theme.dark()`: colours by role (`bg`, `surface`, `text`,
  `text_muted`, `border`, `accent`, `danger`, `focus_ring`, ...), a spacing scale (`s1`..`s6`), radii,
  a type scale. `App.theme(t)` sets it, `cx.theme()` reads it, `cx.set_theme(t)` switches at run
  time, and any field can be assigned (`t.accent = ..`, or `t.with_accent("#d6336c")` which derives
  hover, tint and ring; `t.low_contrast()` lists text pairs under WCAG AA).
- **Components** in the separate package `rosas-kit` (`import rosas_kit as ui`): `button`
  (primary/secondary/ghost/danger, sm/md/lg), `checkbox`, `switch`, `text_field`, `text_area`,
  `select`, `tabs`, `list` / `list_rows`, `split` / `split_v`, `dialog`, `menu` / `popup_menu`,
  `tooltip`, `Toasts`, `badge`, `chip`, `avatar`, plus `text`/`muted`/`heading`/`card`/`divider`.
  They are plain `El`s (so `.key()`, `.w()`, `.disabled()`, `.on_press()` all work) with a few extra
  options (`.primary()`, `.sm()`, `.error("..")`, `.hint("..")`). They are controlled: the app owns the
  value and passes a handler. Hover, an open popup and a tooltip timer are kept by the kit in the
  window's `Cx` under the component's key, so give interactive components a `.key()`.

  ```colibri
  ui.checkbox(cx, "Archive finished cards", self.archive, cx.bool_handler(self, fn(s: Settings, v: bool) {
      s.archive = v
  })).key("archive")
  ui.button(cx, "Save").primary().key("save").on_press(cx.handler(self, fn(s: Settings) { s.save() }))
  ```
- Popups, dialogs, tooltips and toasts go in a top layer (`cx.overlay`), and Esc, the arrow keys and
  Enter reach them through `App.keymap(ui.keymap([..your bindings..]))`.
- `gui.component(kind, build)` is the way to write a component of your own: `build(e)` runs when the
  tree is resolved for a render, after the caller's `.key()` and options are known.

M4 is the dogfood app, a Trello/Jira-like board in `apps/board` (screenshots in the plan's
`screenshots/board_*.png`; the gaps it exposed are in SPIKE-NOTES.md, "M4 notes"):

```sh
cargo run -p rosas-run -- --size 1400x900 apps/board              # the board
cargo run -p rosas-run -- --size 1400x900 apps/board --data ./my-boards   # another data folder
```

- **Board view**: columns (To do / In progress / Review / Done to start with; add, rename, move and
  delete them from the column menu) side by side, scrolling sideways, each a column of cards that
  scrolls. A card shows its title, issue key (`ROS-12`), label chips, checklist progress, due date
  (red when overdue, amber within two days), comment count and assignee avatar.
- **Drag and drop**: press a card and move; a copy follows the pointer, the card stays behind
  dimmed, a placeholder shows where it will land, and the pointer near the edge of a column or the
  board scrolls it. Drop to move it between columns or reorder it. (Off while a search hides cards.)
- **Detail panel** (click a card, or Enter): title, status (= column), assignee, due date
  (`YYYY-MM-DD`, checked), labels, multi-line description, checklist, comments, delete with a
  confirm dialog. Edits apply as you type. With the panel open the arrow keys browse cards.
- **List view** (the *List* tab): every card as a table row, sortable by key, title, status and due
  date, through `gui.VirtualList`. The search box filters both views.
- **Keys**: `n` new card (in the selected card's column; Enter adds, Esc closes), `/` search,
  arrows move the selection, Enter opens, Esc closes the panel / composer / dialog, `ctrl-s` saves.
- **Boards and data**: several boards (sidebar, `+`), one JSON file each; the sample board is made
  on the first run. Saving is debounced (0.6 s after the last change, a coroutine) and atomic
  (temporary file, then rename); `ctrl-s` saves at once. The light/dark choice and the last board
  are remembered in `settings.json`.

  The data folder is, first match: `--data DIR` after the program path, `ROSAS_BOARD_DATA`,
  `$XDG_DATA_HOME/rosas-board` (`~/.local/share/rosas-board`), `%APPDATA%\rosas-board`,
  `./rosas-board-data`. Boards go in `<data>/boards/<id>.json`, settings in `<data>/settings.json`.
- `rosas-run` now passes what follows the program path to it as `os.args()`, and grants `fs` and
  `os` (no network); `--script PATH` runs a program that opens no window.

M5 adds subtree reuse and animation (SPIKE-NOTES.md, "M5 notes"):

- **`gui.memo(key, deps, fn() -> El)`** builds a subtree only when `deps` (a string you compute) or the window state
  it read changes; otherwise the diff skips it and its handlers stay registered. `gui.memo_view(key, deps, view)`
  does the same for a child view. The board's cards and columns use it: a drag frame on 200 cards went from 29 ms to
  about 6 ms. `ROSAS_PROFILE=1` prints build / resolve / diff per render.
- **Animation**: `.animate(.Snappy)` (a spring for the element's own size, position, colour), `.instant()`,
  `.transition(gui.scale_in(0.96))` (and `fade`, `offset_in`, `slide_from`, `push_from`, `blur_in`,
  `no_transition`) for how it enters and leaves, `cx.animated()` for a render caused by a timer. Renders that follow
  a press, hover, key action or drag are animated by default; typing is not. Reduce Motion is Rune's. The kit's
  popups, dialogs, tooltips, toasts and switch use it, and so does the board (panel slide, cards).

Layout of the repository:

- `crates/rosas-embed`: `rune-embed` at the pinned Rune rev plus the events above.
- `crates/rosas-run`: a Rust host. Rune owns the main thread; the Colibri `Vm` runs on a second
  thread and talks to Rune through the host module `rosas_native`
  (`send(json_line)`, `next_event() -> json`, `wake()`).
- `rosas/`: the Colibri package (elements, styles, `View`, `Cx`, `Theme`, `Surface` = the diff, the app loop).
- `rosas-kit/`: the component kit (a Colibri package that imports `rosas`).
- `apps/board/`: the board app (M4): `model` (data, dates, JSON), `store` (files), `state` (what can be
  done), `view_board`, `view_panel`, `view_list`, `view_chrome`, `widgets`, `app` (the root view and keys).
- `examples/counter/`: the counter above. `examples/form/`: inputs, a submit button, shortcuts.
  `examples/gallery/`: every kit component with a light/dark switch.
- `bench/tree/`: a 2,000-node view, full render and one-node re-render, for timing.
  `bench/list/`: a 10,000-item list, whole against `gui.VirtualList`.
- `crates/rosas-run/tests/`: headless tests (`board.rs`, `m5.rs`, `m3.rs`, `m2.rs`, `m1.rs`, `counter.rs`) and the small Colibri
  programs they drive.

## Run it

You need Rust (the repository pins 1.99.1 in `rust-toolchain.toml`, and rustup installs it).
On Linux a window also needs `libxkbcommon0 libwayland-client0` (and Vulkan or an X11 server).

```sh
# a window (needs a display)
cargo run -p rosas-run -- examples/counter

# no window, no GPU: press the button twice and print the text after each step
cargo run -p rosas-run -- --headless examples/counter --texts --press add --press add

# the component gallery (`--size` is the initial window size in points)
cargo run -p rosas-run -- --size 1100x1040 examples/gallery

# the board app (see above); its headless tests: tests/board.rs, 19 of them + a timing test
cargo test -p rosas-run --test board

# the test the CI runs on Linux and Windows
cargo test --workspace

# the 2,000-node timing, full render and one-node re-render (use --release)
cargo run --release -p rosas-run -- --headless bench/tree

# the 10,000-item list, all rows against the virtual list
cargo run --release -p rosas-run -- --headless bench/list
```

## License

MIT. See [LICENSE](LICENSE).
