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

## Status: M0 spike

This repository is a feasibility spike, not a library yet. It shows that a Colibri program can
drive a Rune window, and measures what that costs. The API will change. See
[SPIKE-NOTES.md](SPIKE-NOTES.md) for the measurements, the Colibri gaps found and the Rune items
that were not public.

What exists:

- `crates/rosas-run`: a Rust host. Rune owns the main thread; the Colibri `Vm` runs on a second
  thread and talks to Rune through a two-function host module, `rosas_native`
  (`send(json_line)`, `next_event() -> json`).
- `rosas/`: the Colibri package (elements, styles, `View`, `Cx`, the app loop). No diffing yet:
  every change sends the whole tree.
- `examples/counter/`: the counter above.
- `bench/tree/`: builds and encodes a 2,000-node tree, for timing.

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

# the 2,000-node timing (use --release: the numbers are meaningless in a debug build)
cargo run --release -p rosas-run -- --headless bench/tree
```

## License

MIT. See [LICENSE](LICENSE).
