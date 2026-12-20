//! Builds a [`rune::El`] tree from [`crate::EmbedState`], reusing unchanged subtrees via
//! [`rune::memo::memo_with_hash`] and flushing queued [`TxCmd`]s onto [`rune::Tx`].

use std::sync::Arc;

use rune::{
    Color, Cx, Drag, El, Phase, ScrollPos, ScrollSpec, TextEdit, TextStyle, Tx, TxHandler, col,
    edit_access_opt, el, row, spacer, text, text_input,
};

use crate::events::EventQueue;
use crate::types::DragPhase;

use crate::host::{EmbedState, SlotTarget};
use crate::props::NodeProps;
use crate::store::{RetainedNode, TreeStore, TxCmd};
use crate::types::{
    ClipMode, ColorSpec, EmbedEvent, ItemsAlign, Justify, MotionSpec, NodeId, NodeKind, ScrollMode,
    TransitionKind, TransitionSpec,
};

const DEFAULT_FONT_SIZE: f32 = 14.0;
const DEFAULT_FONT_WEIGHT: f32 = 400.0;

/// Rune view function rendering the retained tree inside [`EmbedState`].
///
/// Pass directly to [`rune::AppSpec::new`], [`rune::Runtime::new`], or `rune::embed::LayerHost`
/// when embedding manually.
pub fn embed_view(state: &EmbedState, _cx: &mut Cx<EmbedState>) -> El {
    build_slot_view(state, SlotTarget::Primary)
}

/// ROSAS: renders one secondary window's retained tree from `state.secondary[slot]`.
pub(crate) fn secondary_view(state: &EmbedState, slot: usize) -> El {
    build_slot_view(state, SlotTarget::Secondary(slot))
}

fn build_slot_view(state: &EmbedState, slot: SlotTarget) -> El {
    let Some(store) = state.slot_store(slot) else {
        return el().key("embed:empty");
    };
    let Some(events) = state.slot_events(slot) else {
        return el().key("embed:empty");
    };
    let Some(root_id) = store.root() else {
        return el().key("embed:empty");
    };
    build_node(store, events, slot, root_id, 0)
}

/// Applies queued imperative commands (`Focus`, `Blur`, `ScrollTo`, `ScrollIntoView`) onto `tx`.
pub(crate) fn flush_tx_cmds(cmds: impl IntoIterator<Item = TxCmd>, tx: &mut Tx) {
    for cmd in cmds {
        match cmd {
            TxCmd::Focus { id, ring } => tx.focus(id.element_key(), ring),
            TxCmd::Blur => tx.blur(),
            TxCmd::ScrollTo { id, x, y, instant } => {
                if instant {
                    tx.scroll_to_instant(id.element_key(), x, y);
                } else {
                    tx.scroll_to(id.element_key(), x, y);
                }
            }
            TxCmd::ScrollIntoView { id } => tx.scroll_into_view(id.element_key()),
        }
    }
}

fn build_node(
    store: &TreeStore,
    events: &Arc<EventQueue>,
    slot: SlotTarget,
    id: NodeId,
    depth: usize,
) -> El {
    if depth > store.limits().max_depth {
        return el().key(id.element_key());
    }
    let Some(node) = store.node(id) else {
        return el().key(id.element_key());
    };
    if node.input_descendants == 0 {
        // ROSAS: the memo key is the element key (upstream used `embed:m:<id>`, which made Rune
        // rename the element and left `Focus`/`ScrollTo`/click-by-node finding nothing).
        rune::memo::memo_with_hash(id.element_key(), node.subtree_version, || {
            build_node_inner(store, events, slot, id, node, depth)
        })
    } else {
        build_node_inner(store, events, slot, id, node, depth)
    }
}

fn build_node_inner(
    store: &TreeStore,
    events: &Arc<EventQueue>,
    slot: SlotTarget,
    id: NodeId,
    node: &RetainedNode,
    depth: usize,
) -> El {
    let props = &node.props;
    let mut out = match node.kind {
        NodeKind::Box => el(),
        NodeKind::Row => row(),
        NodeKind::Col => col(),
        NodeKind::Spacer => spacer(),
        NodeKind::Text => {
            let content = props.text.as_deref().unwrap_or("");
            let style = build_text_style(props);
            let mut t = text(content).font(style);
            t = apply_text_props(t, props);
            t
        }
        NodeKind::TextInput => {
            let style = build_text_style(props);
            let fallback;
            let edit = match store.input(id) {
                Some(field) => &field.edit,
                None => {
                    fallback = TextEdit::default();
                    &fallback
                }
            };
            let mut field = text_input(edit, style);
            field = apply_input_props(field, slot, id, props);
            field
        }
    };

    out = out.key(id.element_key());
    out = apply_layout_props(out, props);
    out = apply_visual_props(out, props);
    out = apply_event_and_a11y_props(out, slot, id, node.kind, props, store.wants_rect(id));
    out = apply_rosas_props(out, slot, id, node.key.as_deref(), props, events);

    if node.kind.is_container() && !node.children.is_empty() {
        let next_depth = depth.saturating_add(1);
        out = out.children(
            node.children
                .iter()
                .map(|&cid| build_node(store, events, slot, cid, next_depth)),
        );
    }

    out
}

/// Calls `$out.$method()` for each set flag, or `$out.$method(v)` for each `Some(v)` field.
macro_rules! apply {
    ($out:ident, $props:ident; flags $($field:ident => $method:ident),+ $(,)?) => {
        $(if $props.$field { $out = $out.$method(); })+
    };
    ($out:ident, $props:ident; $($field:ident => $method:ident),+ $(,)?) => {
        $(if let Some(v) = $props.$field { $out = $out.$method(v); })+
    };
}

fn color(spec: &Option<ColorSpec>) -> Option<Color> {
    spec.as_ref().and_then(|c| c.to_color().ok())
}

fn build_text_style(props: &NodeProps) -> TextStyle {
    let size = props.font_size.filter(|&s| s > 0.0);
    let weight = props.font_weight.filter(|&w| w > 0.0);
    let mut style = TextStyle::new(
        size.unwrap_or(DEFAULT_FONT_SIZE),
        weight.unwrap_or(DEFAULT_FONT_WEIGHT),
    );
    if props.mono {
        style = style.mono();
    }
    if props.italic {
        style = style.italic();
    }
    if let Some(lh) = props.line_height.filter(|&lh| lh > 0.0) {
        style = style.lh(lh);
    }
    apply!(style, props; tracking => tracking);
    style
}

fn apply_text_color_and_align(mut out: El, props: &NodeProps) -> El {
    if let Some(c) = color(&props.color) {
        out = out.color(c);
    }
    if let Some(align) = props.text_align {
        out = out.align(align.to_rune());
    }
    out
}

fn apply_text_props(out: El, props: &NodeProps) -> El {
    let mut out = apply_text_color_and_align(out, props);
    apply!(out, props; flags wrap_text => wrap, truncate => truncate);
    apply!(out, props; max_lines => max_lines);
    if props.selectable {
        out = out.selectable(true);
    }
    out
}

fn apply_input_props(out: El, slot: SlotTarget, id: NodeId, props: &NodeProps) -> El {
    let mut out = apply_text_color_and_align(out, props);
    if let Some(placeholder) = &props.placeholder {
        let fallback = || color(&props.color).unwrap_or(Color::WHITE).alpha(0.4);
        let c = color(&props.placeholder_color).unwrap_or_else(fallback);
        out = out.placeholder(placeholder.as_str(), c);
    }
    if let Some(c) = color(&props.caret_color) {
        out = out.caret_color(c);
    }
    if let Some(c) = color(&props.selection_color) {
        out = out.selection_color(c);
    }
    apply!(out, props; flags single_line => single_line, secure => secure);
    if props.read_only {
        out = out.read_only(true);
    }
    apply!(out, props; max_len => max_len);
    if let Some(mode) = props.input_mode {
        out = out.input_mode(mode.to_rune());
    }

    // ROSAS: lets keymap bindings that type a character be switched off while a field has focus.
    out = out.key_context("TextInput");
    out = out
        .on_edit_opt(edit_access_opt(move |s: &mut EmbedState| {
            s.slot_input_edit_mut(slot, id)
        }))
        .on_input_change(move |s: &mut EmbedState, _tx| {
            s.slot_input_change(slot, id);
        });

    if props.on_submit {
        out = out.on_submit(move |s: &mut EmbedState, tx| {
            s.slot_input_submit(slot, id);
            tx.live_only();
        });
    }
    out
}

fn apply_layout_props(mut out: El, props: &NodeProps) -> El {
    if props.w_full {
        out = out.w_full();
    } else if props.w_fit {
        out = out.w_fit();
    } else if let Some(frac) = props.w_frac {
        out = out.w_frac(frac);
    } else if let Some(w) = props.w {
        out = out.w(w);
    }

    if props.h_full {
        out = out.h_full();
    } else if props.h_fit {
        out = out.h_fit();
    } else if let Some(frac) = props.h_frac {
        out = out.h_frac(frac);
    } else if let Some(h) = props.h {
        out = out.h(h);
    }

    apply!(out, props;
        min_w => min_w, max_w => max_w, min_h => min_h, max_h => max_h, grow => grow,
        shrink => shrink_by, aspect_ratio => aspect_ratio, pad => padding,
        px => px, py => py, pt => pt, pr => pr, pb => pb, pl => pl,
        mt => mt, mr => mr, mb => mb, ml => ml, gap => gap,
    );
    apply!(out, props; flags flex_wrap => flex_wrap);
    if let Some(align) = props.align_items {
        out = match align {
            ItemsAlign::Start => out.items_start(),
            ItemsAlign::Center => out.items_center(),
            ItemsAlign::End => out.items_end(),
            ItemsAlign::Stretch => out.items_stretch(),
            ItemsAlign::Baseline => out.items_baseline(),
        };
    }
    if let Some(justify) = props.justify {
        out = match justify {
            Justify::Start => out.justify_start(),
            Justify::Center => out.justify_center(),
            Justify::End => out.justify_end(),
            Justify::Between => out.justify_between(),
            Justify::Around => out.justify_around(),
            Justify::Evenly => out.justify_evenly(),
        };
    }
    if let Some([left, top]) = props.absolute {
        out = out.absolute(left, top);
    }
    if let Some(scroll) = props.scroll {
        out = match scroll {
            ScrollMode::Vertical => out.scroll(ScrollSpec {
                stick_bottom: false,
            }),
            ScrollMode::VerticalStickBottom => out.scroll(ScrollSpec { stick_bottom: true }),
            ScrollMode::Horizontal => out.scroll_x(),
            ScrollMode::Both => out.scroll_xy(),
        };
    }
    out
}

fn apply_visual_props(mut out: El, props: &NodeProps) -> El {
    if let Some(c) = color(&props.fill) {
        out = out.fill(c);
    }
    if let Some(corners) = props.corners {
        out = out.corners(corners);
    } else if let Some(r) = props.radius {
        out = out.radius(r);
    }
    if let Some(width) = props.border_width.filter(|&w| w > 0.0)
        && let Some(c) = color(&props.border_color)
    {
        out = out.border(width, c);
    }
    apply!(out, props; opacity => opacity);
    if let Some(clip) = props.clip {
        out = match clip {
            ClipMode::Rounded { radius } => out.clip_rounded(radius),
            ClipMode::Soft { fade } => out.clip_soft(fade),
            ClipMode::X => out.clip_x(),
            ClipMode::Y => out.clip_y(),
        };
    }
    if let Some(cursor) = props.cursor {
        out = out.cursor(cursor.to_rune());
    }
    out
}

fn apply_event_and_a11y_props(
    mut out: El,
    slot: SlotTarget,
    id: NodeId,
    kind: NodeKind,
    props: &NodeProps,
    want_rect: bool,
) -> El {
    if props.on_press {
        out = out.on_press(move |s: &mut EmbedState, tx: &mut rune::Tx| {
            let key = s.slot_node_key_owned(slot, id);
            s.slot_emit(slot, EmbedEvent::Press { id, key });
            tx.live_only();
        });
    }
    if props.on_double_press {
        out = out.on_double_press(TxHandler::new(move |s: &mut EmbedState, tx| {
            let key = s.slot_node_key_owned(slot, id);
            s.slot_emit(slot, EmbedEvent::DoublePress { id, key });
            tx.live_only();
        }));
    }
    if props.on_focus {
        let is_input = kind == NodeKind::TextInput;
        out = out.on_focus_change(move |s: &mut EmbedState, focused, tx| {
            let key = s.slot_node_key_owned(slot, id);
            s.slot_emit(slot, EmbedEvent::Focus { id, key, focused });
            if !is_input {
                tx.live_only();
            }
        });
    }
    if props.on_hover {
        out = out.on_hover_change(move |s: &mut EmbedState, hovered, tx| {
            let key = s.slot_node_key_owned(slot, id);
            s.slot_emit(slot, EmbedEvent::Hover { id, key, hovered });
            tx.live_only();
        });
    }
    if want_rect {
        out = out.on_layout_tx(move |s: &mut EmbedState, rect, tx| {
            let key = s.slot_node_key_owned(slot, id);
            s.slot_emit(
                slot,
                EmbedEvent::LayoutRect {
                    id,
                    key,
                    rect,
                    scale: tx.scale(),
                },
            );
            tx.live_only();
        });
    }
    if let Some(focusable) = props.focusable {
        out = out.focusable(focusable);
    }
    if props.disabled {
        out = out.disabled(true);
    }
    if let Some(label) = &props.label {
        out = out.label(label.as_str());
    }
    if let Some(role) = props.role {
        out = out.role(role.as_str());
    }
    if let Some(test_id) = &props.test_id {
        out = out.test_id(test_id.as_str());
    }
    out
}

/// ROSAS: key actions, drags and scroll offsets (see [`crate::EmbedEvent`]).
fn apply_rosas_props(
    mut out: El,
    slot: SlotTarget,
    id: NodeId,
    key: Option<&str>,
    props: &NodeProps,
    events: &Arc<EventQueue>,
) -> El {
    for action in &props.actions {
        let action = action.clone();
        out = out.on_action_id(action.clone(), move |s: &mut EmbedState, tx: &mut Tx| {
            let key = s.slot_node_key_owned(slot, id);
            s.slot_emit(
                slot,
                EmbedEvent::Action {
                    id,
                    key,
                    action: action.clone(),
                },
            );
            tx.live_only();
            true
        });
    }
    if props.on_drag {
        out = out.on_drag(move |s: &mut EmbedState, d: &mut Drag, tx: &mut Tx| {
            let key = s.slot_node_key_owned(slot, id);
            let [wx, wy] = d.window_point();
            let phase = match d.phase {
                Phase::Down => DragPhase::Down,
                Phase::Move => DragPhase::Move,
                Phase::Up => DragPhase::Up,
            };
            s.slot_emit(
                slot,
                EmbedEvent::Drag {
                    id,
                    key,
                    phase,
                    x: d.x,
                    y: d.y,
                    start_x: d.start_x,
                    start_y: d.start_y,
                    wx,
                    wy,
                    dx: d.dx,
                    dy: d.dy,
                    cancelled: d.cancelled(),
                },
            );
            tx.live_only();
        });
    }
    out = apply_motion_props(out, props);
    if props.on_context_menu {
        out = out.on_secondary_press(
            move |s: &mut EmbedState, p: rune::PointerPress, tx: &mut Tx| {
                let key = s.slot_node_key_owned(slot, id);
                s.slot_emit(
                    slot,
                    EmbedEvent::ContextMenu {
                        id,
                        key,
                        x: p.x,
                        y: p.y,
                    },
                );
                tx.live_only();
            },
        );
    }
    if props.on_scroll {
        let events = Arc::clone(events);
        let key = key.map(str::to_owned);
        out = out.on_scroll_offset(move |at: ScrollPos| {
            events.push(EmbedEvent::Scroll {
                id,
                key: key.clone(),
                x: at.offset[0],
                y: at.offset[1],
                max_x: at.max[0],
                max_y: at.max[1],
                viewport_w: at.viewport[0],
                viewport_h: at.viewport[1],
            });
        });
    }
    out
}

/// ROSAS: the spring of `m` (duration 0 is no motion).
fn spring_of(m: MotionSpec) -> rune::Spring {
    if m.duration <= 0.0 {
        rune::Spring::NONE
    } else {
        rune::Spring::new(m.duration, m.bounce)
    }
}

/// ROSAS: the presence transition of `t`.
fn transition_of(t: &TransitionSpec) -> rune::Transition {
    use rune::Transition;
    let edge = t.edge.unwrap_or(crate::types::EdgeKind::Bottom).to_rune();
    let mut out = match t.kind {
        TransitionKind::None => Transition::none(),
        TransitionKind::Fade => Transition::opacity(),
        TransitionKind::Scale => Transition::scale(t.scale.unwrap_or(0.92)),
        TransitionKind::Offset => Transition::offset(t.x.unwrap_or(0.0), t.y.unwrap_or(0.0)),
        TransitionKind::Move => Transition::move_edge(edge),
        TransitionKind::Push => Transition::push(edge),
        TransitionKind::Slide => Transition::slide(),
        TransitionKind::Blur => Transition::blur(t.scale.unwrap_or(4.0)),
    };
    if let Some(duration) = t.duration.filter(|_| t.kind != TransitionKind::None) {
        let enter = rune::Spring::new(duration, t.bounce.unwrap_or(0.0));
        out = out.springs(rune::SpringPair::with_exit_ratio(enter, 0.8));
    }
    out
}

/// ROSAS: `motion`, `transition` and `instant` (see [`NodeProps`]).
fn apply_motion_props(mut out: El, props: &NodeProps) -> El {
    if let Some(m) = props.motion {
        out = out.motion(spring_of(m));
    }
    if let Some(t) = &props.transition {
        out = out.transition(transition_of(t));
    }
    if props.instant {
        out = out.instant_changes();
    }
    out
}
