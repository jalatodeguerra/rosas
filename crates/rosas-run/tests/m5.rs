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
    let mut run = Headless::start_sized(&program(name), (640.0, 480.0)).expect("the program loads");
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
