//! M1 acceptance tests: keyed diffing (patches, not trees), child views, and redraws that a
//! coroutine causes. All headless, driven step by step (`Headless`), with the scheduler's clock
//! advanced by hand, so nothing here depends on real time.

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
    let mut run = Headless::start(&program(name)).expect("the program loads");
    run.wait_sent(1).expect("the first render is sent");
    run
}

fn patch(ops: &[&'static str]) -> Sent {
    Sent {
        cmd: "patch".into(),
        ops: ops.to_vec(),
    }
}

fn last(run: &Headless) -> Sent {
    run.commands().pop().expect("something was sent")
}

#[test]
fn first_render_is_a_full_tree_and_later_ones_are_patches() {
    let mut run = start("list");
    assert_eq!(run.commands().len(), 1);
    assert_eq!(run.commands()[0].cmd, "replace_tree");
    let nodes = run.node_count();

    run.press("edit").unwrap();
    // Three item texts changed, and nothing else: no tree, no create, no remove.
    assert_eq!(run.commands().len(), 2);
    assert_eq!(last(&run), patch(&["set_text", "set_text", "set_text"]));
    assert_eq!(run.texts().last().unwrap(), "item c!");
    assert_eq!(run.node_count(), nodes);
    run.close().unwrap();
}

#[test]
fn keyed_reorder_keeps_node_identity() {
    let mut run = start("list");
    let ids = |run: &Headless| {
        ["a", "b", "c"].map(|k| run.node_by_key(k).unwrap_or_else(|| panic!("no node {k}")))
    };
    let before = ids(&run);
    assert_eq!(run.child_keys("list").unwrap(), ["a", "b", "c"]);

    run.press("rev").unwrap();
    assert_eq!(run.child_keys("list").unwrap(), ["c", "b", "a"]);
    assert_eq!(ids(&run), before, "the same nodes, moved");
    assert_eq!(last(&run), patch(&["set_children"]));

    run.press("rotate").unwrap(); // c b a -> b a c
    assert_eq!(run.child_keys("list").unwrap(), ["b", "a", "c"]);
    assert_eq!(ids(&run), before);
    assert_eq!(last(&run), patch(&["set_children"]));
    run.close().unwrap();
}

#[test]
fn keyed_insert_and_remove_touch_only_those_nodes() {
    let mut run = start("list");
    let before = ["a", "b", "c"].map(|k| run.node_by_key(k).unwrap());

    run.press("push").unwrap();
    assert_eq!(run.child_keys("list").unwrap(), ["a", "b", "c", "d"]);
    assert_eq!(last(&run), patch(&["create", "insert_child"]));

    run.press("front").unwrap();
    assert_eq!(run.child_keys("list").unwrap(), ["z", "a", "b", "c", "d"]);
    assert_eq!(last(&run), patch(&["create", "insert_child"]));

    run.press("drop").unwrap(); // removes z
    assert_eq!(run.child_keys("list").unwrap(), ["a", "b", "c", "d"]);
    assert_eq!(last(&run), patch(&["remove"]));

    let after = ["a", "b", "c"].map(|k| run.node_by_key(k).unwrap());
    assert_eq!(before, after, "the old nodes were never recreated");
    // Never a full tree after the first render.
    assert!(run.commands().iter().skip(1).all(|c| c.cmd == "patch"));
    run.close().unwrap();
}

#[test]
fn child_views_render_and_notify() {
    let mut run = start("tabs");
    assert_eq!(run.texts(), ["Page", "a: 0", "+", "b: 0", "+", "rename"]);
    let text_a = run.node_by_key("a-text").unwrap();

    // A press inside a child view: its own handler, its own state, one small patch.
    run.press("a-inc").unwrap();
    assert_eq!(run.texts()[1], "a: 1");
    assert_eq!(last(&run), patch(&["set_text"]));
    run.press("b-inc").unwrap();
    run.press("b-inc").unwrap();
    assert_eq!(run.texts()[3], "b: 2");
    assert_eq!(run.texts()[1], "a: 1");
    assert_eq!(run.node_by_key("a-text"), Some(text_a), "ids are stable");

    // The parent's own state, changed by the parent's handler.
    run.press("rename").unwrap();
    assert_eq!(run.texts()[0], "Renamed");
    assert_eq!(last(&run), patch(&["set_text"]));
    assert!(run.commands().iter().skip(1).all(|c| c.cmd == "patch"));
    run.close().unwrap();
}

#[test]
fn a_coroutine_can_redraw_without_any_ui_event() {
    let mut run = start("ticker");
    assert_eq!(run.texts(), ["clock", "t = 0"]);
    assert_eq!(run.commands().len(), 1);

    for n in 1..=3 {
        // The coroutine waits 0.1 s of scheduler time, bumps the counter in a child view and
        // calls `notify`; no press, no window event. The app loop must wake and redraw.
        run.advance(0.1).unwrap();
        let want = format!("t = {n}");
        run.wait_for(&want, |h| h.texts().last().is_some_and(|t| *t == want))
            .unwrap();
        assert_eq!(last(&run), patch(&["set_text"]));
    }
    assert_eq!(run.commands().len(), 4);
    run.close().unwrap();
}

#[test]
fn no_wake_without_a_change() {
    // Time passing alone sends nothing: the program is still waiting for its coroutine.
    let mut run = start("ticker");
    run.advance(0.01).unwrap();
    run.advance(0.01).unwrap();
    assert_eq!(run.commands().len(), 1);
    run.close().unwrap();
}

#[test]
fn every_element_and_style_is_accepted_by_rune() {
    // A bad property name or value would make Rune refuse the tree, and the program stops.
    let mut run = start("kit");
    assert_eq!(run.commands()[0].cmd, "replace_tree");
    assert!(run.texts().contains(&"styled".to_string()));

    // Changing a style sends a `set_props` with the whole new prop set, nothing else.
    run.press("toggle").unwrap();
    assert_eq!(last(&run), patch(&["set_props"]));
    run.press("toggle").unwrap();
    assert_eq!(last(&run), patch(&["set_props"]));
    run.close().unwrap();
}
