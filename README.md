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

## Status: M2 (input)

Not a released library yet; the API will change. [SPIKE-NOTES.md](SPIKE-NOTES.md) has the
measurements and the Colibri/Rune gaps found (M0, M1 and M2 sections).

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

Layout of the repository:

- `crates/rosas-embed`: `rune-embed` at the pinned Rune rev plus the events above.
- `crates/rosas-run`: a Rust host. Rune owns the main thread; the Colibri `Vm` runs on a second
  thread and talks to Rune through the host module `rosas_native`
  (`send(json_line)`, `next_event() -> json`, `wake()`).
- `rosas/`: the Colibri package (elements, styles, `View`, `Cx`, `Surface` = the diff, the app loop).
- `examples/counter/`: the counter above. `examples/form/`: inputs, a submit button, shortcuts.
- `bench/tree/`: a 2,000-node view, full render and one-node re-render, for timing.
  `bench/list/`: a 10,000-item list, whole against `gui.VirtualList`.
- `crates/rosas-run/tests/`: headless tests (`m2.rs`, `m1.rs`, `counter.rs`) and the small Colibri programs
  they drive.

## Run it

You need Rust (the repository pins 1.99.1 in `rust-toolchain.toml`, and rustup installs it).
On Linux a window also needs `libxkbcommon0 libwayland-client0` (and Vulkan or an X11 server).

```sh
# a window (needs a display)
cargo run -p rosas-run -- examples/counter

# no window, no GPU: press the button twice and print the text after each step
cargo run -p rosas-run -- --headless examples/counter --texts --press add --press add

# the test the CI runs on Linux and Windows
cargo test --workspace

# the 2,000-node timing, full render and one-node re-render (use --release)
cargo run --release -p rosas-run -- --headless bench/tree

# the 10,000-item list, all rows against the virtual list
cargo run --release -p rosas-run -- --headless bench/list
```

## License

MIT. See [LICENSE](LICENSE).
