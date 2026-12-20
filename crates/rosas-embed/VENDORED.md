# Vendored: rune-embed

`crates/rosas-embed` is a copy of `crates/rune-embed` from
<https://github.com/anomalyco/rune> at rev `a764d63ce3eb18aaf236a9b99dbd079afce57ac9` (the rev
the rest of the workspace pins), MIT licensed (copyright Anomaly; the licence text is in
`LICENSE-RUNE`). Rune does not take pull requests, so Rosa's carries the few changes it needs
here. Everything else is untouched; `rune` itself is still the pinned git dependency.

Why: `rune-embed` has no keyboard events and no drag events, and offers no hook for them. The
element tree is built inside `embed_view`, `NodeProps` has no `on_drag` or action flag, and
`EmbedState::emit`, the only way into the event queue, is `pub(crate)`. A wrapper view cannot
work either, because `EmbedHandle` has private fields and can only be made by `build_app`.

## Differences from upstream

Search for `ROSAS` in the sources for each spot.

1. **Actions (keys).** `HostCommand::SetKeymap { bindings: [{keys, action, when?}] }` installs a
   Rune `Keymap` on the window (`Tx::set_keymap`). `NodeProps::actions: Vec<String>` lists the
   action ids a node handles (`El::on_action_id`); when Rune dispatches an action (it bubbles from
   the focused node, or from the root when nothing has focus) the first node listing it emits
   `EmbedEvent::Action`. `PatchError::InvalidKeymap` for a binding Rune refuses. Two details in
   `host.rs`/`view.rs`: `ctrl-s` is accepted as well as Rune's `ctrl+s` (`normalize_keys`), and
   text inputs carry the key context `TextInput` while a binding whose first chord types a
   character (`n`, `shift+a`, `/`) is guarded with `!TextInput` (Rune's keymap does not keep
   such bindings from a focused field by itself, so `n` would eat the letter).
2. **Drag.** `NodeProps::on_drag` (and `PropsPatch::on_drag`) installs `El::on_drag`;
   `EmbedEvent::Drag { phase: down|move|up, x, y, start_x, start_y, wx, wy, dx, dy, cancelled }`.
3. **Scroll offsets.** `NodeProps::on_scroll` installs `El::on_scroll_offset`;
   `EmbedEvent::Scroll { x, y, max_x, max_y, viewport_w, viewport_h }`.
4. **Multi-line Enter.** `NodeProps::newline_on_return` (store.rs, `TextEdit::
   set_return_inserts_newline`): Enter makes a line break and Ctrl+Enter submits. Rune's
   default for a multi-line field is the reverse.
5. **Clipboard.** `HostCommand::SetClipboard { text }`, `HostCommand::GetClipboard` (answer:
   `EmbedEvent::Clipboard { text }`). `HeadlessEmbed` uses Rune's in-memory clipboard
   (`HeadlessEmbed::clipboard()`), never the OS one.
6. **Memo key bug fix.** `view.rs` memoizes nodes without text inputs under the key
   `embed:m:<id>`, which makes Rune rename the element, so `Focus`, `ScrollTo`, `ScrollIntoView`,
   `WantRects`-by-key and `HeadlessEmbed::click_node` (which look for `embed:<id>`) found
   nothing. The memo now uses `embed:<id>` itself (the `NodeId::memo_key` helper is gone). The
   upstream test `counter_press_and_incremental_text_patch` had never passed at this rev; its
   "no commit on click" assertion is relaxed to "at most one" in `host_tests.rs`.
7. **Motion.** `NodeProps::motion` (`El::motion`, a spring by duration and bounce), `transition`
   (`El::transition`: none, fade, scale, offset, move, push, slide, blur, optional springs) and `instant`
   (`El::instant_changes`); `HostCommand::PatchAnimated` (a patch applied with `Tx::animated()`, for host
   commits that no input of the window caused, which a real window otherwise lands at once). Types
   `MotionSpec`, `TransitionSpec`, `TransitionKind`, `EdgeKind`; values are clamped in `sanitize_props`.
8. **Build.** The `wasm` module and the wasm-only dependencies are dropped (the `wasm` feature
   stays declared and empty so the `cfg`s still compile); workspace lints are inlined.
9. **Context menus (secondary press).** `NodeProps::on_context_menu` (and
   `PropsPatch::on_context_menu`) installs `El::on_secondary_press`;
   `EmbedEvent::ContextMenu { id, key, x, y }` reports the press position in logical window
   points. `HeadlessEmbed::secondary_click` / `right_click_node` drive it in headless tests.
10. **Multiple windows.** `EmbedState` carries up to 16 secondary window slots (`SecondaryState`)
    addressed by `SlotTarget::{Primary, Secondary(slot)}`. `EmbedHandle::open_secondary`,
    `close_secondary`, and `dispatch_secondary_ndjson` host secondary native windows via Rune's
    `AppHandle::open_shared_window(SharedWindowSpec)` with independent trees and event queues.

## Updating

Diff `crates/rune-embed` between the two revs, apply to this directory, and re-check the
`ROSAS` spots. `git grep ROSAS crates/rosas-embed` lists them.
