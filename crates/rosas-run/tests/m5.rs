//! M5 acceptance tests: subtree reuse (`gui.memo`, `gui.memo_view`) and animation. All headless
//! and deterministic: no real sleeping, Rune's motion is run with `Headless::animate`.

use std::path::PathBuf;

use rosas_run::headless::Headless;
use rosas_run::native::Sent;

fn program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start(name: &str) -> Headless {
    start_sized(name, (640.0, 480.0))
}

fn start_sized(name: &str, size: (f32, f32)) -> Headless {
    let mut run = Headless::start_sized(&program(name), size).expect("the program loads");
    run.wait_sent(1).expect("the first render is sent");
    run.settle().unwrap();
    run
}

fn last(run: &Headless) -> Sent {
    run.commands().pop().expect("something was sent")
}

fn text_of(run: &Headless, starts: &str) -> String {
    run.texts()
        .into_iter()
        .find(|t| t.starts_with(starts))
        .unwrap_or_else(|| panic!("no text starting `{starts}` in {:?}", run.texts()))
}

/// How many times each of the six rows rendered (their titles end in `#n`), as `1,1,2,..`.
fn renders(run: &Headless) -> String {
    (0..6)
        .map(|i| {
            let t = text_of(run, &format!("row {i} "));
            t.rsplit('#').next().unwrap().to_string()
        })
        .collect::<Vec<_>>()
        .join(",")
}

// ---- subtree reuse ----

#[test]
fn a_reused_row_is_not_rendered_built_or_diffed_again() {
    let mut run = start("memo");
    assert_eq!(renders(&run), "1,1,1,1,1,1");
    let nodes = run.node_count();

    run.press("bump").unwrap();
    // The shell's own text changed; the six child views did not render and the diff sent
    // nothing for them: one `set_text`, no `set_props`, no create.
    assert_eq!(renders(&run), "1,1,1,1,1,1");
    assert!(text_of(&run, "bumps=").starts_with("bumps=1"));
    let ops = last(&run).ops;
    assert_eq!(ops, ["set_text"], "only the status text changed");
    assert_eq!(run.node_count(), nodes);
    run.close().unwrap();
}

#[test]
fn handlers_of_a_reused_subtree_still_fire() {
    let mut run = start("memo");
    for n in 1..=3 {
        // Each `bump` renders the shell and reuses every row, then the row's own button is
        // pressed: its handler was registered at the first render and must still be there.
        run.press("bump").unwrap();
        run.press("hit-3").unwrap();
        assert!(
            text_of(&run, "bumps=").contains(&format!("hits={n}")),
            "{:?}",
            run.texts()
        );
    }
    assert_eq!(renders(&run), "1,1,1,1,1,1");
    run.close().unwrap();
}

#[test]
fn a_memo_is_built_again_when_its_deps_change_and_only_then() {
    let mut run = start("memo");
    run.press("edit").unwrap();
    assert_eq!(renders(&run), "1,2,1,1,1,1");
    assert!(run.texts().contains(&"row 1 edited #2".to_string()));
    // The row's title changed: one text update, none for the other five rows.
    assert_eq!(last(&run).ops, ["set_text"]);
    // The rebuilt row is live: its (new) handler works and the others are untouched.
    run.press("hit-1").unwrap();
    run.press("hit-4").unwrap();
    assert!(text_of(&run, "bumps=").contains("hits=2"));
    assert_eq!(renders(&run), "1,2,1,1,1,1");
    run.close().unwrap();
}

#[test]
fn a_memo_notices_the_window_state_it_read() {
    let mut run = start("memo");
    assert_eq!(text_of(&run, "flag="), "flag=false builds=1");
    run.press("bump").unwrap();
    // Same `deps`, same flag: reused, not built again.
    assert_eq!(text_of(&run, "flag="), "flag=false builds=1");
    run.press("flag").unwrap();
    // The flag it read changed, so it was built again although `deps` did not change.
    assert_eq!(text_of(&run, "flag="), "flag=true builds=2");
    run.close().unwrap();
}

#[test]
fn replacing_the_theme_rebuilds_every_memo() {
    let mut run = start("memo");
    run.press("theme").unwrap();
    assert_eq!(renders(&run), "2,2,2,2,2,2");
    run.close().unwrap();
}

#[test]
fn reordering_reused_rows_moves_nodes_without_creating_any() {
    let mut run = start("memo");
    let before: Vec<_> = ["row-0", "row-1", "row-2"]
        .map(|k| run.node_by_key(k).unwrap())
        .to_vec();
    run.press("reverse").unwrap();
    assert_eq!(renders(&run), "1,1,1,1,1,1");
    assert_eq!(run.child_keys("left").unwrap(), ["row-2", "row-1", "row-0"]);
    assert_eq!(last(&run).ops, ["set_children"]);
    let after: Vec<_> = ["row-0", "row-1", "row-2"]
        .map(|k| run.node_by_key(k).unwrap())
        .to_vec();
    assert_eq!(before, after, "the rows kept their nodes");
    run.press("hit-2").unwrap();
    assert!(text_of(&run, "bumps=").contains("hits=1"));
    run.close().unwrap();
}

#[test]
fn a_reused_row_that_moves_to_another_parent_is_created_there_and_keeps_working() {
    let mut run = start("memo");
    run.press("move").unwrap();
    // Row 0 was not rendered again, but its nodes had to be made in the other column.
    assert_eq!(renders(&run), "1,1,1,1,1,1");
    assert_eq!(run.child_keys("left").unwrap(), ["row-1", "row-2"]);
    assert_eq!(
        run.child_keys("right").unwrap(),
        ["row-3", "row-4", "row-5", "row-0"]
    );
    let ops = last(&run).ops;
    assert!(
        ops.contains(&"create") && ops.contains(&"remove"),
        "{ops:?}"
    );
    // Its button works in the new place, also after more renders that reuse it.
    run.press("hit-0").unwrap();
    run.press("bump").unwrap();
    run.press("hit-0").unwrap();
    assert!(text_of(&run, "bumps=").contains("hits=2"));
    assert_eq!(renders(&run), "1,1,1,1,1,1");
    assert_eq!(last(&run).ops, ["set_text"]);
    run.close().unwrap();
}

// ---- animation ----

/// The presented width of a node, sampled after each of `n` steps of 1/60 s.
fn widths(run: &mut Headless, key: &str, n: usize) -> Vec<f32> {
    (0..n)
        .map(|_| {
            let w = run.presented(key).unwrap().rect[2];
            run.animate(1.0 / 60.0).unwrap();
            w
        })
        .collect()
}

#[test]
fn a_size_change_glides_on_a_spring_unless_the_element_says_instant() {
    let mut run = start("anim");
    run.press("grow").unwrap();
    // The default spring: mid-flight right after the patch, then settled on 260.
    let default = widths(&mut run, "default", 40);
    assert!(
        default[0] < 260.0 && default.iter().any(|w| *w > 110.0 && *w < 250.0),
        "{default:?}"
    );
    assert!((default[39] - 260.0).abs() < 1.0, "{default:?}");
    // `animate(.Instant)`: the node had landed before the first sample.
    let instant = widths(&mut run, "instant", 1);
    assert_eq!(instant, [260.0]);
    run.close().unwrap();
}

#[test]
fn a_named_spring_reaches_rune_and_bounce_overshoots() {
    let mut run = start("anim");
    run.press("grow").unwrap();
    let bouncy = widths(&mut run, "bouncy", 50);
    let peak = bouncy.iter().cloned().fold(0.0_f32, f32::max);
    assert!(peak > 262.0, "a bouncy spring overshoots 260: {bouncy:?}");
    assert!((bouncy[49] - 260.0).abs() < 1.0, "{bouncy:?}");
    run.close().unwrap();
}

#[test]
fn a_transition_scales_an_entering_node_in_and_a_leaving_one_out() {
    let mut run = start("anim");
    run.press("show").unwrap();
    let id = run.node("scaled").unwrap();
    run.animate(1.0 / 60.0).unwrap();
    let first = run.presented_node(id).unwrap();
    assert!(
        first.scale < 0.95 && first.opacity < 0.6,
        "it starts small and faint: {first:?}"
    );
    run.animate(0.8).unwrap();
    let done = run.presented_node(id).unwrap();
    assert!(
        (done.scale - 1.0).abs() < 0.01 && done.opacity > 0.99,
        "{done:?}"
    );

    // Leaving: it shrinks and fades while Rune still holds it, then it is gone.
    run.press("show").unwrap();
    assert!(!run.has("scaled"), "the program's tree no longer has it");
    run.animate(1.0 / 60.0).unwrap();
    let leaving = run.presented_node(id).expect("Rune still shows it leaving");
    assert!(leaving.scale < 1.0 || leaving.opacity < 1.0, "{leaving:?}");
    run.animate(0.8).unwrap();
    assert!(run.presented_node(id).is_none(), "and then it is gone");
    run.close().unwrap();
}

#[test]
fn no_transition_shows_a_node_whole_in_the_frame_it_is_added() {
    let mut run = start("anim");
    run.press("plain").unwrap();
    run.animate(1.0 / 60.0).unwrap();
    let p = run.presented("none").unwrap();
    assert!((p.opacity - 1.0).abs() < 0.001 && p.scale == 1.0, "{p:?}");
    run.close().unwrap();
}

#[test]
fn which_renders_are_sent_as_animated_patches() {
    let mut run = start("anim");
    // What input caused (a press) is animated: Rune's window lands a patch that no input of its
    // own caused at once, so the program says which ones count.
    run.clear_commands();
    run.press("grow").unwrap();
    assert_eq!(run.animated(), [true], "{:?}", run.commands());

    // `cx.after` is a timer the program started for the UI: animated.
    run.clear_commands();
    run.press("after").unwrap();
    run.animate(1.0).unwrap();
    run.elapse(6.0).unwrap();
    assert!(run.has("timed"));
    assert_eq!(
        run.animated(),
        [true],
        "the timer's patch (the press changed nothing)"
    );

    // A coroutine that only calls `notify` is not: its patch is a plain one.
    run.clear_commands();
    run.press("coroutine").unwrap();
    run.animate(1.0).unwrap();
    run.elapse(6.0).unwrap();
    assert!(run.has("late"));
    assert_eq!(run.animated(), [false]);
    run.close().unwrap();
}

#[test]
fn typing_is_not_animated_but_a_press_is() {
    let mut run = start("input");
    run.focus("name").unwrap();
    run.clear_commands();
    run.type_text("Ada").unwrap();
    let animated = run.animated();
    assert!(
        !animated.is_empty() && animated.iter().all(|a| !a),
        "{animated:?}"
    );
    run.clear_commands();
    run.press("go").unwrap();
    assert!(run.animated().iter().all(|a| *a), "{:?}", run.animated());
    run.close().unwrap();
}

// ---- the kit's motion (programs/m3) ----

#[test]
fn the_switch_thumb_glides_to_the_other_end_and_overshoots_a_little() {
    let mut run = start_sized("m3", (800.0, 1000.0));
    let before = run.presented("sw.thumb").unwrap().rect[0];
    run.press("sw").unwrap();
    let mut xs = Vec::new();
    for _ in 0..40 {
        xs.push(run.presented("sw.thumb").unwrap().rect[0]);
        run.animate(1.0 / 60.0).unwrap();
    }
    let end = *xs.last().unwrap();
    assert!(end > before + 10.0, "it moved right: {before} -> {end}");
    assert!(
        xs.iter().any(|x| *x > before + 2.0 && *x < end - 2.0),
        "it was seen on the way: {xs:?}"
    );
    assert!(
        xs.iter().any(|x| *x > end + 0.03),
        "the snappy spring overshoots a touch: {xs:?}"
    );
    run.close().unwrap();
}

#[test]
fn a_dialog_grows_in_and_a_toast_slides_in_and_fades_out_when_its_time_is_up() {
    let mut run = start_sized("m3", (800.0, 1000.0));
    run.press("open").unwrap();
    run.animate(1.0 / 60.0).unwrap();
    let card = run.presented("dlg").unwrap();
    assert!(card.scale < 0.99 && card.opacity < 0.9, "{card:?}");
    run.animate(0.8).unwrap();
    let card = run.presented("dlg").unwrap();
    assert!(card.scale > 0.999 && card.opacity > 0.99, "{card:?}");
    run.key("escape").unwrap();
    run.animate(1.0).unwrap();
    assert!(!run.has("dlg"));

    run.press("toast").unwrap();
    run.animate(1.0 / 60.0).unwrap();
    let id = run.node("toast-1").unwrap();
    let first = run.presented_node(id).unwrap();
    run.animate(0.8).unwrap();
    let settled = run.presented_node(id).unwrap();
    assert!(first.opacity < settled.opacity, "{first:?} {settled:?}");
    assert!(
        first.rect[1] > settled.rect[1] + 1.0,
        "it rises into place: {first:?} {settled:?}"
    );
    // Three seconds on the program's clock: `Toasts.show` used `cx.after`, so the removal is an
    // animated patch and the toast is still on screen, fading, in the next frame.
    run.clear_commands();
    run.elapse(3.5).unwrap();
    assert!(!run.has("toast-1"));
    assert_eq!(run.animated().last(), Some(&true));
    run.animate(1.0 / 60.0).unwrap();
    let leaving = run.presented_node(id).expect("still fading out");
    assert!(leaving.opacity < 1.0, "{leaving:?}");
    run.close().unwrap();
}

#[test]
fn reduce_motion_turns_travel_into_a_fade() {
    let mut run = start("anim");
    run.reduce_motion(true);
    run.press("show").unwrap();
    let id = run.node("scaled").unwrap();
    run.animate(1.0 / 60.0).unwrap();
    let p = run.presented_node(id).unwrap();
    assert_eq!(p.scale, 1.0, "no scaling under Reduce Motion: {p:?}");
    assert!(p.opacity < 1.0, "it still fades in: {p:?}");
    run.animate(0.5).unwrap();
    assert!(run.presented_node(id).unwrap().opacity > 0.99);
    run.close().unwrap();
}
