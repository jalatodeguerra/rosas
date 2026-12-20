//! M4 tests: the board app (`apps/board`). Headless and deterministic: the data folder is a fresh
//! temporary one, the wall clock is frozen, and time passes through `Headless::elapse` (virtual
//! time, so the autosave debounce is tested without sleeping).

use std::path::{Path, PathBuf};

use rosas_run::HostOptions;
use rosas_run::headless::Headless;
use serde_json::Value;

/// 2026-12-11 12:00:00 UTC.
const NOW: f64 = 1_797_000_000.0;
const BOARD_FILE: &str = "boards/rosas-roadmap.json";

fn app_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("apps")
        .join("board")
}

/// A fresh data folder for one test.
fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rosas-board-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn start_in(dir: &Path) -> Headless {
    let options = HostOptions {
        args: vec!["--data".into(), dir.to_string_lossy().into_owned()],
        env: Some(Vec::new()),
        unix_time: Some(NOW),
    };
    let mut run =
        Headless::start_with(&app_path(), (1400.0, 900.0), &options).expect("the board app loads");
    run.wait_sent(1).expect("the first render is sent");
    run.settle().expect("the program settles");
    run
}

fn start(name: &str) -> (Headless, PathBuf) {
    let dir = data_dir(name);
    (start_in(&dir), dir)
}

fn board(dir: &Path) -> Value {
    let text = std::fs::read_to_string(dir.join(BOARD_FILE)).expect("the board file exists");
    serde_json::from_str(&text).expect("the board file is JSON")
}

/// The titles of the cards of column `ci`, in order, as saved.
fn saved_column(dir: &Path, ci: usize) -> Vec<String> {
    board(dir)["columns"][ci]["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["title"].as_str().unwrap().to_string())
        .collect()
}

fn saved_card(dir: &Path, id: u64) -> Value {
    for col in board(dir)["columns"].as_array().unwrap() {
        for c in col["cards"].as_array().unwrap() {
            if c["id"].as_u64() == Some(id) {
                return c.clone();
            }
        }
    }
    panic!("no card {id} in the saved board");
}

fn has_text(run: &Headless, t: &str) -> bool {
    run.texts().iter().any(|x| x == t)
}

/// Waits out the autosave debounce (0.6 s of virtual time).
fn autosave(run: &mut Headless) {
    run.elapse(0.7).unwrap();
}

/// The centre of a node.
fn centre(run: &mut Headless, key: &str) -> (f32, f32) {
    let r = run
        .rect(key)
        .unwrap_or_else(|| panic!("`{key}` is not laid out"));
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

/// Drags the centre of `from` to the point (x, y) and drops it there.
fn drag_to(run: &mut Headless, from: &str, x: f32, y: f32) {
    let (x0, y0) = centre(run, from);
    run.pointer_down(x0, y0).unwrap();
    run.pointer_move(x0 + 12.0, y0 + 6.0).unwrap();
    run.pointer_move((x0 + x) / 2.0, (y0 + y) / 2.0).unwrap();
    run.pointer_move(x, y).unwrap();
    run.pointer_up(x, y).unwrap();
    run.settle().unwrap();
}

#[test]
fn the_first_run_writes_the_sample_board_and_shows_it() {
    let (mut run, dir) = start("first");
    assert!(dir.join(BOARD_FILE).exists(), "the sample board was saved");
    for t in ["To do", "In progress", "Review", "Done", "Rosa's roadmap"] {
        assert!(has_text(&run, t), "missing `{t}` in {:?}", run.texts());
    }
    assert!(has_text(&run, "Board app: drag and drop"));
    assert_eq!(board(&dir)["columns"].as_array().unwrap().len(), 4);
    assert_eq!(saved_column(&dir, 0).len(), 5);
    run.close().unwrap();
}

#[test]
fn n_opens_the_composer_and_enter_adds_a_card_that_is_saved() {
    let (mut run, dir) = start("new-card");
    assert!(!run.has("composer-input"));
    run.key("n").unwrap();
    assert_eq!(run.focused().as_deref(), Some("composer-input"));
    run.type_text("Write the docs").unwrap();
    run.key("enter").unwrap();
    // The card is there, with the next key, and the composer stays open for another one.
    assert!(has_text(&run, "Write the docs"));
    assert!(has_text(&run, "ROS-15"));
    assert!(run.has("composer-input"));
    assert_eq!(run.input_value("composer-input").as_deref(), Some(""));
    assert!(has_text(&run, "Saving..."));
    autosave(&mut run);
    assert!(has_text(&run, "Saved"));
    let titles = saved_column(&dir, 0);
    assert_eq!(titles.last().map(String::as_str), Some("Write the docs"));
    assert_eq!(titles.len(), 6);
    // Esc closes the composer.
    run.key("escape").unwrap();
    assert!(!run.has("composer-input"));
    run.close().unwrap();
}

#[test]
fn editing_in_the_panel_changes_the_card_and_is_saved() {
    let (mut run, dir) = start("panel");
    run.click_at("card-8").unwrap();
    assert!(run.has("panel"), "clicking a card opens the panel");
    assert!(has_text(&run, "ROS-8"));

    // Title.
    run.click_at("panel-title").unwrap();
    run.key("ctrl-a").unwrap();
    run.type_text("Autosave, debounced").unwrap();
    assert!(
        has_text(&run, "Autosave, debounced"),
        "the card on the board follows the field"
    );

    // Description (multi-line: Enter makes a line).
    run.click_at("panel-desc").unwrap();
    run.type_text("first").unwrap();
    run.key("enter").unwrap();
    run.type_text("second").unwrap();

    // Due date: a bad date shows the error and is not saved, a good one is.
    run.click_at("panel-due").unwrap();
    run.type_text("2026-13-40").unwrap();
    assert!(run.has("panel-due-error"));
    run.key("ctrl-a").unwrap();
    run.type_text("2027-01-15").unwrap();
    assert!(!run.has("panel-due-error"));
    assert!(has_text(&run, "Jan 15, 2027"));

    // Labels: toggle `bug` on.
    run.click_at("lab-bug").unwrap();
    autosave(&mut run);
    let c = saved_card(&dir, 8);
    assert_eq!(c["title"], "Autosave, debounced");
    assert_eq!(c["desc"], "first\nsecond");
    assert_eq!(c["due"], "2027-01-15");
    assert_eq!(c["labels"], serde_json::json!(["bug", "feature"]));

    // Checklist: add two items, tick one.
    run.click_at("check-new").unwrap();
    run.type_text("write a test").unwrap();
    run.key("enter").unwrap();
    run.type_text("ship it").unwrap();
    run.key("enter").unwrap();
    assert!(has_text(&run, "0/2"));
    run.click_at("check-box-0").unwrap();
    assert!(has_text(&run, "1/2"));

    // A comment (Post button).
    run.click_at("comment-new").unwrap();
    run.type_text("Looks good").unwrap();
    run.click_at("comment-post").unwrap();
    assert!(has_text(&run, "Looks good"));
    assert!(has_text(&run, "just now"));
    autosave(&mut run);
    let c = saved_card(&dir, 8);
    assert_eq!(c["checks"][0]["text"], "write a test");
    assert_eq!(c["checks"][0]["done"], true);
    assert_eq!(c["checks"][1]["done"], false);
    assert_eq!(c["comments"][0]["text"], "Looks good");
    assert_eq!(c["comments"][0]["author"], "You");

    // Status: the select moves the card to another column.
    run.click_at("panel-status").unwrap();
    run.click_at("panel-status.opt2").unwrap();
    autosave(&mut run);
    assert!(saved_column(&dir, 2).contains(&"Autosave, debounced".to_string()));
    assert!(!saved_column(&dir, 1).contains(&"Autosave, debounced".to_string()));

    // Esc closes the panel.
    run.key("escape").unwrap();
    assert!(!run.has("panel"));
    run.close().unwrap();
}

#[test]
fn deleting_a_card_asks_first() {
    let (mut run, dir) = start("delete");
    run.click_at("card-3").unwrap();
    run.click_at("panel-delete").unwrap();
    assert!(run.has("confirm"), "a dialog asks");
    // Cancel keeps it.
    run.click_at("confirm-cancel").unwrap();
    assert!(!run.has("confirm"));
    assert!(run.has("card-3"));
    run.click_at("panel-delete").unwrap();
    run.click_at("confirm-ok").unwrap();
    assert!(!run.has("card-3"));
    assert!(!run.has("panel"), "the panel closes with its card");
    autosave(&mut run);
    assert!(!saved_column(&dir, 0).contains(&"Write the Colibri downcast issue".to_string()));
    assert_eq!(saved_column(&dir, 0).len(), 4);
    run.close().unwrap();
}

#[test]
fn dragging_a_card_to_another_column_moves_it_and_saves() {
    let (mut run, dir) = start("drag");
    let col = run.rect("col-4").expect("the Done column is laid out");
    // Drop in the middle of the Done column, below its cards' tops: lands among them.
    let before = saved_column(&dir, 3);
    assert_eq!(before.len(), 4);
    drag_to(&mut run, "card-1", col[0] + col[2] / 2.0, col[1] + 60.0);
    // While the drag state is gone, the card is in column 3 at the top (the drop was above the
    // first card's middle).
    assert!(!run.has("drop-placeholder"));
    autosave(&mut run);
    let done = saved_column(&dir, 3);
    assert_eq!(done.len(), 5);
    assert_eq!(done[0], "Right-click and long-press events from Rune");
    assert_eq!(saved_column(&dir, 0).len(), 4);
    assert!(!saved_column(&dir, 0).contains(&done[0]));
    // The headers count them.
    assert_eq!(run.texts().iter().filter(|t| *t == "5").count(), 1);
    run.close().unwrap();
}

#[test]
fn a_drag_shows_a_placeholder_and_a_drop_outside_a_column_changes_nothing() {
    let (mut run, dir) = start("drag-cancel");
    let (x0, y0) = centre(&mut run, "card-2");
    run.pointer_down(x0, y0).unwrap();
    run.pointer_move(x0 + 10.0, y0 + 10.0).unwrap();
    let col = run.rect("col-2").unwrap();
    run.pointer_move(col[0] + col[2] / 2.0, col[1] + 150.0)
        .unwrap();
    assert!(
        run.has("drop-placeholder"),
        "a placeholder marks where the card will land"
    );
    assert!(run.has("ghost"), "a copy of the card follows the pointer");
    // Out of every column (over the top bar): no target, no placeholder.
    run.pointer_move(700.0, 20.0).unwrap();
    assert!(!run.has("drop-placeholder"));
    run.pointer_up(700.0, 20.0).unwrap();
    assert!(!run.has("ghost"));
    autosave(&mut run);
    assert_eq!(saved_column(&dir, 0).len(), 5);
    assert_eq!(saved_column(&dir, 1).len(), 3);
    run.close().unwrap();
}

#[test]
fn a_hover_and_a_drag_frame_patch_only_what_changed() {
    let (mut run, _dir) = start("reuse");
    let all = run.node_count();
    // Hovering a card changes that card's border: one `set_props`. The other 13 cards and the
    // columns are the same objects as in the last render and the diff does not look at them.
    run.clear_commands();
    run.hover("card-3").unwrap();
    let cmds = run.commands();
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    assert_eq!(cmds[0].ops, ["set_props"]);

    // Press a card and move: the card dims (`set_props`), the ghost is created in the top layer
    // and a placeholder in the target column.
    let (x0, y0) = centre(&mut run, "card-2");
    run.pointer_down(x0, y0).unwrap();
    run.clear_commands();
    run.pointer_move(x0 + 14.0, y0 + 10.0).unwrap();
    assert!(run.has("ghost"));
    let ops: Vec<&str> = run.commands().iter().flat_map(|c| c.ops.clone()).collect();
    assert!(
        ops.len() < 40,
        "a drag start is a small patch, not the board: {ops:?} (of {all} nodes)"
    );

    // Further moves inside the same place: the ghost follows (`set_props`), nothing else.
    run.clear_commands();
    run.pointer_move(x0 + 20.0, y0 + 14.0).unwrap();
    run.pointer_move(x0 + 26.0, y0 + 18.0).unwrap();
    let cmds = run.commands();
    assert!(!cmds.is_empty());
    for c in &cmds {
        assert_eq!(c.ops, ["set_props"], "{cmds:?}");
    }
    run.pointer_up(x0 + 26.0, y0 + 18.0).unwrap();
    run.close().unwrap();
}

#[test]
fn dragging_within_a_column_reorders_it() {
    let (mut run, dir) = start("reorder");
    // Column 1 (In progress): "Board app", "Detail panel", "Autosave". Drag the first below the
    // last one.
    let last = run.rect("card-8").unwrap();
    drag_to(
        &mut run,
        "card-6",
        last[0] + last[2] / 2.0,
        last[1] + last[3] - 6.0,
    );
    autosave(&mut run);
    assert_eq!(
        saved_column(&dir, 1),
        [
            "Detail panel",
            "Autosave with a debounce",
            "Board app: drag and drop"
        ]
    );
    // And back to the top: drop above the first card's middle.
    let first = run.rect("card-7").unwrap();
    drag_to(
        &mut run,
        "card-6",
        first[0] + first[2] / 2.0,
        first[1] + 4.0,
    );
    autosave(&mut run);
    assert_eq!(
        saved_column(&dir, 1),
        [
            "Board app: drag and drop",
            "Detail panel",
            "Autosave with a debounce"
        ]
    );
    run.close().unwrap();
}

#[test]
fn search_filters_cards_and_slash_focuses_it() {
    let (mut run, _dir) = start("search");
    assert!(has_text(&run, "Detail panel") && has_text(&run, "Headless test driver"));
    run.key("/").unwrap();
    assert_eq!(run.focused().as_deref(), Some("search"));
    run.type_text("panel").unwrap();
    assert!(has_text(&run, "Detail panel"));
    assert!(!has_text(&run, "Headless test driver"));
    assert!(!has_text(&run, "Board app: drag and drop"));
    // The headers show how many match.
    assert!(
        has_text(&run, "1 of 3") && has_text(&run, "0 of 5"),
        "{:?}",
        run.texts()
    );
    // Search also looks at labels and assignees.
    run.key("ctrl-a").unwrap();
    run.type_text("grace").unwrap();
    assert!(
        has_text(&run, "Detail panel")
            && has_text(&run, "Right-click and long-press events from Rune")
    );
    assert!(!has_text(&run, "Variable-height virtual rows"));
    run.key("ctrl-a").unwrap();
    run.type_text("perf").unwrap();
    assert!(
        has_text(&run, "Variable-height virtual rows")
            && has_text(&run, "Keyed diffing of the element tree")
    );
    assert!(!has_text(&run, "Detail panel"));
    // No match at all.
    run.key("ctrl-a").unwrap();
    run.type_text("zzz").unwrap();
    assert!(has_text(&run, "No matching cards"));
    // The clear button brings everything back.
    run.click_at("search-clear").unwrap();
    assert!(has_text(&run, "Detail panel") && has_text(&run, "Headless test driver"));
    run.close().unwrap();
}

/// The issue keys of the list view's rows, in order.
fn list_keys(run: &Headless) -> Vec<String> {
    run.texts()
        .into_iter()
        .filter(|t| t.starts_with("ROS-"))
        .collect()
}

#[test]
fn the_list_view_sorts_and_filters() {
    let (mut run, _dir) = start("list");
    run.click_at("view-tabs.tab1").unwrap();
    assert!(run.has("list"));
    assert!(has_text(&run, "14 of 14 cards"));
    let keys = list_keys(&run);
    assert_eq!(keys[0], "ROS-1");
    assert!(keys.len() >= 8, "the first screenful of rows: {keys:?}");

    // Title, ascending then descending.
    run.click_at("sort-title").unwrap();
    let asc = run.texts();
    let at = |t: &str| asc.iter().position(|x| x == t).unwrap_or(usize::MAX);
    assert!(at("Autosave with a debounce") < at("Board app: drag and drop"));
    assert!(at("Board app: drag and drop") < at("Component kit: button, select, dialog"));
    run.click_at("sort-title").unwrap();
    let desc = run.texts();
    let dt = |t: &str| desc.iter().position(|x| x == t).unwrap_or(usize::MAX);
    assert!(dt("Write the Colibri downcast issue") < dt("Variable-height virtual rows"));

    // Due date: oldest first; a card with no date goes last.
    run.click_at("sort-due").unwrap();
    let keys = list_keys(&run);
    assert_eq!(keys[0], "ROS-13", "{keys:?}"); // Nov 21
    assert_eq!(keys[1], "ROS-12"); // Nov 27

    // Status: To do cards before Done ones.
    run.click_at("sort-status").unwrap();
    let keys = list_keys(&run);
    assert_eq!(keys[0], "ROS-1");

    // The filter works here too.
    run.key("/").unwrap();
    run.type_text("kit").unwrap();
    assert!(has_text(&run, "5 of 14 cards"), "{:?}", run.texts());
    run.close().unwrap();
}

#[test]
fn arrows_move_the_selection_enter_opens_and_escape_closes() {
    let (mut run, _dir) = start("keys");
    run.key("down").unwrap(); // nothing selected yet: the first card
    run.key("enter").unwrap();
    assert!(run.has("panel"));
    assert!(has_text(&run, "ROS-1"));
    run.key("escape").unwrap();
    assert!(!run.has("panel"));
    // Down in the column, then right into the next one (same row), Enter.
    run.key("down").unwrap();
    run.key("right").unwrap();
    run.key("enter").unwrap();
    assert!(run.has("panel"));
    let keys: Vec<String> = run
        .texts()
        .into_iter()
        .filter(|t| t.starts_with("ROS-"))
        .collect();
    // The panel's badge comes after the board's cards in tree order.
    assert_eq!(keys.last().map(String::as_str), Some("ROS-7"), "{keys:?}");
    run.key("escape").unwrap();
    run.key("left").unwrap();
    run.key("up").unwrap();
    run.key("enter").unwrap();
    let keys: Vec<String> = run
        .texts()
        .into_iter()
        .filter(|t| t.starts_with("ROS-"))
        .collect();
    assert_eq!(keys.last().map(String::as_str), Some("ROS-1"), "{keys:?}");
    run.close().unwrap();
}

#[test]
fn ctrl_s_saves_at_once_and_autosave_waits() {
    let (mut run, dir) = start("save");
    run.click_at("card-4").unwrap();
    run.click_at("panel-title").unwrap();
    run.key("ctrl-a").unwrap();
    run.type_text("Measure text").unwrap();
    // Not yet on disk: the debounce has not run out.
    assert_eq!(
        saved_card(&dir, 4)["title"],
        "Text measurement from Colibri"
    );
    run.elapse(0.3).unwrap();
    assert_eq!(
        saved_card(&dir, 4)["title"],
        "Text measurement from Colibri"
    );
    // Ctrl+S inside the field: it is a chord, the field does not eat it.
    run.key("ctrl-s").unwrap();
    assert_eq!(saved_card(&dir, 4)["title"], "Measure text");
    assert!(has_text(&run, "Saved"));
    // Typing resets the debounce: two edits 0.4 s apart save once, after the second.
    run.type_text("!").unwrap();
    run.elapse(0.4).unwrap();
    run.type_text("!").unwrap();
    run.elapse(0.4).unwrap();
    assert_eq!(saved_card(&dir, 4)["title"], "Measure text");
    run.elapse(0.3).unwrap();
    assert_eq!(saved_card(&dir, 4)["title"], "Measure text!!");
    run.close().unwrap();
}

#[test]
fn what_you_did_is_there_after_a_restart() {
    let dir = data_dir("roundtrip");
    {
        let mut run = start_in(&dir);
        drag_to_column(&mut run, "card-1", "col-3");
        run.click_at("card-2").unwrap();
        run.click_at("panel-title").unwrap();
        run.key("ctrl-a").unwrap();
        run.type_text("Renamed").unwrap();
        // The theme toggle is remembered too.
        run.click_at("theme").unwrap();
        autosave(&mut run);
        run.close().unwrap();
    }
    let mut run = start_in(&dir);
    assert!(has_text(&run, "Renamed"));
    assert!(!has_text(&run, "Variable-height virtual rows"));
    let col3 = saved_column(&dir, 2);
    assert!(col3.contains(&"Right-click and long-press events from Rune".to_string()));
    // Dark theme: the window background is the dark one.
    assert_eq!(run.fill("app").as_deref(), Some("#0e0e10"));
    let settings: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["theme"], "dark");
    run.close().unwrap();
}

fn drag_to_column(run: &mut Headless, card: &str, col: &str) {
    let c = run.rect(col).unwrap();
    drag_to(run, card, c[0] + c[2] / 2.0, c[1] + 100.0);
}

#[test]
fn boards_columns_and_prompts() {
    let (mut run, dir) = start("boards");
    // A new board through the sidebar's plus and the prompt.
    run.click_at("board-new").unwrap();
    assert!(run.has("prompt"));
    run.type_text("Home chores").unwrap();
    run.key("enter").unwrap();
    assert!(!run.has("prompt"));
    assert!(has_text(&run, "Home chores"));
    assert!(dir.join("boards/home-chores.json").exists());
    // It starts with three columns and its own key prefix.
    assert!(has_text(&run, "HOM"));
    assert!(has_text(&run, "No cards yet"));
    // Add a column to it.
    // Rune eases a node to a new place over a few frames; let the layout arrive first.
    run.animate(0.5).unwrap();
    run.click_at("addcol").unwrap();
    assert!(run.has("prompt"), "{:?}", run.texts());
    run.type_text("Later").unwrap();
    run.key("enter").unwrap();
    assert!(has_text(&run, "Later"));
    autosave(&mut run);
    let text = std::fs::read_to_string(dir.join("boards/home-chores.json")).unwrap();
    let b: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(b["columns"].as_array().unwrap().len(), 4);
    // Back to the first board: its cards are there.
    run.click_at("board-0").unwrap();
    assert!(has_text(&run, "Board app: drag and drop"));
    assert!(!has_text(&run, "Later"));
    // Move the "To do" column to the right through its menu, then check the saved order.
    run.animate(0.5).unwrap();
    run.click_at("colmenu-1").unwrap();
    assert!(run.has("colmenu.pop"), "the column menu opens");
    run.animate(0.5).unwrap();
    run.click_at("colmenu.opt1").unwrap(); // Move left: disabled for the first column
    assert!(
        run.has("colmenu.pop"),
        "a disabled item does not close the menu"
    );
    run.click_at("colmenu.opt2").unwrap(); // Move right
    autosave(&mut run);
    assert_eq!(board(&dir)["columns"][0]["name"], "In progress");
    assert_eq!(board(&dir)["columns"][1]["name"], "To do");
    run.close().unwrap();
}

#[test]
fn with_the_panel_open_the_arrows_browse_cards_and_a_dialog_blocks_the_keys() {
    let (mut run, _dir) = start("browse");
    run.key("down").unwrap();
    run.key("enter").unwrap();
    assert!(has_text(&run, "ROS-1"));
    run.key("down").unwrap();
    // The panel followed the selection to ROS-2 (its badge is the last ROS- text).
    let keys = list_keys(&run);
    assert_eq!(keys.last().map(String::as_str), Some("ROS-2"), "{keys:?}");
    // A confirm dialog is up: n, arrows and Enter must not move things behind it.
    run.click_at("panel-delete").unwrap();
    assert!(run.has("confirm"));
    run.key("n").unwrap();
    assert!(
        !run.has("composer-input"),
        "n is ignored while a dialog is open"
    );
    run.key("down").unwrap();
    run.key("escape").unwrap();
    assert!(!run.has("confirm"), "Esc closes the dialog first");
    assert!(run.has("panel"), "and leaves the panel open");
    let keys = list_keys(&run);
    assert_eq!(keys.last().map(String::as_str), Some("ROS-2"), "{keys:?}");
    run.close().unwrap();
}

#[test]
fn arrows_walk_the_list_view() {
    let (mut run, _dir) = start("list-keys");
    run.click_at("view-tabs.tab1").unwrap();
    run.key("down").unwrap();
    run.key("down").unwrap();
    run.key("enter").unwrap();
    assert!(run.has("panel"));
    // Row 2 is ROS-2; the panel shows its title.
    assert_eq!(
        run.input_value("panel-title").as_deref(),
        Some("Variable-height virtual rows")
    );
    run.key("up").unwrap();
    assert_eq!(
        run.input_value("panel-title").as_deref(),
        Some("Right-click and long-press events from Rune")
    );
    run.close().unwrap();
}

#[test]
fn deleting_a_column_keeps_its_cards_and_deleting_a_board_asks() {
    let (mut run, dir) = start("columns");
    run.animate(0.5).unwrap();
    // Delete "Review": its two cards go to "In progress".
    run.click_at("colmenu-3").unwrap();
    run.animate(0.5).unwrap();
    run.click_at("colmenu.opt4").unwrap();
    assert!(run.has("confirm"));
    run.click_at("confirm-ok").unwrap();
    autosave(&mut run);
    let b = board(&dir);
    assert_eq!(b["columns"].as_array().unwrap().len(), 3);
    assert_eq!(saved_column(&dir, 1).len(), 5, "3 + 2 moved");
    assert_eq!(b["columns"][2]["name"], "Done");

    // A second board, then delete it through the Board menu.
    run.click_at("board-new").unwrap();
    run.type_text("Scratch").unwrap();
    run.key("enter").unwrap();
    assert!(dir.join("boards/scratch.json").exists());
    run.click_at("board-menu").unwrap();
    run.animate(0.5).unwrap();
    run.click_at("board-menu.opt3").unwrap(); // Delete board (after the separator)
    assert!(run.has("confirm"));
    run.click_at("confirm-ok").unwrap();
    assert!(!dir.join("boards/scratch.json").exists());
    assert!(has_text(&run, "Rosa's roadmap"));
    run.close().unwrap();
}

#[test]
fn a_damaged_file_is_reported_and_a_stale_counter_is_repaired() {
    let dir = data_dir("damaged");
    std::fs::create_dir_all(dir.join("boards")).unwrap();
    std::fs::write(dir.join("boards/broken.json"), "{ not json").unwrap();
    // A hand-edited board: ids up to 9 but the counter says 2, and no columns survived in the
    // second board.
    let hand = r#"{"id":"hand","name":"Hand made","prefix":"HM","next_card":2,"next_col":2,
        "columns":[{"id":1,"name":"Only","cards":[{"id":9,"title":"Nine"}]}]}"#;
    std::fs::write(dir.join("boards/hand.json"), hand).unwrap();
    std::fs::write(
        dir.join("boards/empty.json"),
        r#"{"id":"empty","name":"Empty one","columns":[]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("settings.json"), r#"{"board":"hand"}"#).unwrap();
    let mut run = start_in(&dir);
    // The unreadable file is named in a toast; the other boards load; the last board is the one
    // the settings remember.
    assert!(
        run.texts().iter().any(|t| t.contains("broken.json")),
        "{:?}",
        run.texts()
    );
    assert!(has_text(&run, "Hand made"));
    assert!(has_text(&run, "Nine"));
    assert!(has_text(&run, "Empty one"));
    run.key("n").unwrap();
    run.type_text("Ten").unwrap();
    run.key("enter").unwrap();
    // The new card is HM-10, not HM-2 or HM-9 again.
    assert!(has_text(&run, "HM-10"), "{:?}", run.texts());
    run.elapse(0.7).unwrap();
    // The broken file is left alone, not overwritten.
    assert_eq!(
        std::fs::read_to_string(dir.join("boards/broken.json")).unwrap(),
        "{ not json"
    );
    // The empty board got a column.
    run.click_at("board-0").unwrap();
    assert!(has_text(&run, "To do"));
    run.close().unwrap();
}

#[test]
fn a_burst_of_events_is_rendered_once() {
    // The app loop handles every event that is already queued before it renders (rosas_native's
    // `try_next_event`), so six keystrokes that arrive together cost one render, not six.
    let (mut run, _dir) = start("burst");
    run.key("/").unwrap();
    let before = run.commands().len();
    run.type_burst("zzzzzz").unwrap();
    let renders = run.commands().len() - before;
    assert!(renders <= 2, "six queued keystrokes took {renders} renders");
    assert_eq!(run.input_value("search").as_deref(), Some("zzzzzz"));
    assert!(has_text(&run, "No matching cards"));
    run.close().unwrap();
}

/// A board of `per_column` cards in each of four columns, written the way the app saves it.
fn write_big_board(dir: &Path, per_column: usize) {
    let labels: Vec<Value> = ["bug", "feature", "design", "docs", "perf", "kit"]
        .iter()
        .map(|n| serde_json::json!({"id": n, "name": n, "color": "#5e6ad2"}))
        .collect();
    let mut id = 1u64;
    let mut cols = Vec::new();
    for (ci, name) in ["To do", "In progress", "Review", "Done"]
        .iter()
        .enumerate()
    {
        let mut cards = Vec::new();
        for k in 0..per_column {
            let first = ["bug", "feature"][k % 2];
            let second = ["design", "docs", "perf"][k % 3];
            let who = ["Ada Lovelace", "Grace Hopper", ""][k % 3];
            let due = if k % 4 == 0 { "2026-12-20" } else { "" };
            let checks = if k % 5 == 0 {
                serde_json::json!([{"text": "a", "done": true}, {"text": "b", "done": false}])
            } else {
                serde_json::json!([])
            };
            cards.push(serde_json::json!({
                "id": id,
                "title": format!("Card number {id} with a title that is long enough to wrap on a narrow column"),
                "labels": [first, second],
                "assignee": who,
                "due": due,
                "checks": checks,
            }));
            id += 1;
        }
        cols.push(serde_json::json!({"id": ci + 1, "name": name, "cards": cards}));
    }
    let board = serde_json::json!({
        "id": "rosas-roadmap", "name": "Big board", "prefix": "BIG", "next_card": id, "next_col": 5,
        "labels": labels, "people": ["Ada Lovelace", "Grace Hopper"], "columns": cols,
    });
    std::fs::create_dir_all(dir.join("boards")).unwrap();
    std::fs::write(dir.join(BOARD_FILE), board.to_string()).unwrap();
}

#[test]
fn a_board_of_200_cards_loads_scrolls_and_drags() {
    let dir = data_dir("big");
    write_big_board(&dir, 50);
    let mut run = start_in(&dir);
    assert!(has_text(
        &run,
        "Card number 1 with a title that is long enough to wrap on a narrow column"
    ));
    assert_eq!(run.texts().iter().filter(|t| *t == "50").count(), 4);
    // A long column scrolls: the last card is not on screen until it is scrolled to.
    let before = run.scroll_offset("colbody-1").unwrap().1;
    run.wheel(390.0, 500.0, -400.0).unwrap();
    let after = run.scroll_offset("colbody-1").unwrap().1;
    assert!(after > before, "the column scrolled: {before} -> {after}");
    // Drag a card from the scrolled column to the top of the next one.
    // The first card that is fully on screen now (the ones above were scrolled away).
    let id = (1..=50u32)
        .find(|i| {
            run.rect(&format!("card-{i}"))
                .is_some_and(|r| r[1] > 140.0 && r[1] + r[3] < 860.0)
        })
        .expect("a card is on screen");
    assert!(
        id > 1,
        "the column really scrolled (first visible card: {id})"
    );
    let c = run.rect("col-2").unwrap();
    drag_to(
        &mut run,
        &format!("card-{id}"),
        c[0] + c[2] / 2.0,
        c[1] + 60.0,
    );
    autosave(&mut run);
    assert_eq!(saved_column(&dir, 0).len(), 49);
    assert_eq!(saved_column(&dir, 1).len(), 51);
    assert!(saved_column(&dir, 1)[0].starts_with(&format!("Card number {id} ")));
    run.close().unwrap();
}

/// `cargo test --release -p rosas-run --test board -- --ignored --nocapture`
#[test]
#[ignore = "timing: run with --release and --nocapture"]
fn board_timing() {
    use std::time::Instant;
    let dir = data_dir("timing");
    write_big_board(&dir, 50);
    // `ROSAS_PROFILE=1` prints Colibri's time per render (build / resolve / diff).
    let env = std::env::var("ROSAS_PROFILE")
        .map(|v| vec![("ROSAS_PROFILE".to_string(), v)])
        .unwrap_or_default();
    let options = HostOptions {
        args: vec!["--data".into(), dir.to_string_lossy().into_owned()],
        env: Some(env),
        unix_time: None,
    };
    let t0 = Instant::now();
    let mut run = Headless::start_with(&app_path(), (1400.0, 900.0), &options).unwrap();
    run.wait_sent(1).unwrap();
    run.settle().unwrap();
    println!("200 cards: load + first render + settle {:?}", t0.elapsed());
    println!("200 cards: {} nodes", run.node_count());
    let n = 20;

    // Hover: leave one card, enter another (two renders).
    let t = Instant::now();
    for i in 0..n {
        run.hover(if i % 2 == 0 { "card-3" } else { "card-4" })
            .unwrap();
    }
    println!("hover move: {:?} each", t.elapsed() / n);

    // Typing in the search box (a filtered re-render of 200 cards, then fewer).
    run.key("/").unwrap();
    let t = Instant::now();
    run.type_text("card number 1").unwrap();
    println!("search keystroke: {:?} each", t.elapsed() / 13);
    run.click_at("search-clear").unwrap();

    // One frame of a drag: a pointer move while a card is held.
    let c = centre(&mut run, "card-2");
    run.pointer_down(c.0, c.1).unwrap();
    run.pointer_move(c.0 + 12.0, c.1 + 8.0).unwrap();
    let t = Instant::now();
    let (n0, f0) = run.rune_frames();
    let steps = 40;
    for i in 0..steps {
        let y = c.1 + 10.0 + (i as f32) * 6.0;
        run.pointer_move(c.0 + 20.0 + (i as f32) * 5.0, y).unwrap();
    }
    println!(
        "drag frame (move, render, patch): {:?} each",
        t.elapsed() / steps
    );
    let (n1, f1) = run.rune_frames();
    println!(
        "  of which Rune's frames: {} ({:?} each)",
        n1 - n0,
        (f1 - f0) / (n1 - n0)
    );
    run.pointer_up(c.0 + 300.0, c.1 + 200.0).unwrap();

    // The panel opening.
    let t = Instant::now();
    run.click_at("card-9").unwrap();
    println!("open the panel: {:?}", t.elapsed());
    run.key("escape").unwrap();

    // The list view: first render and one scroll step.
    let t = Instant::now();
    run.click_at("view-tabs.tab1").unwrap();
    println!(
        "switch to the list view (200 rows, virtual): {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    for _ in 0..10 {
        run.wheel(700.0, 500.0, -300.0).unwrap();
    }
    println!("list scroll step: {:?} each", t.elapsed() / 10);
    run.close().unwrap();
}

fn window_type_text(run: &mut Headless, win: &str, text: &str) {
    for ch in text.chars() {
        let chord = if ch == ' ' {
            "space".to_string()
        } else {
            ch.to_string()
        };
        run.window_key(win, &chord).unwrap();
    }
}

#[test]
fn command_palette_filters_and_runs_commands() {
    let (mut run, _dir) = start("palette");
    assert!(!run.has("palette.pop"));

    run.key("ctrl-k").unwrap();
    assert!(run.has("palette.pop"), "ctrl-k opens command palette");
    assert_eq!(run.focused().as_deref(), Some("palette.search"));

    // Filter to List view and run with Enter.
    run.type_text("list").unwrap();
    assert!(run.has("palette.opt0"));
    run.key("enter").unwrap();
    assert!(!run.has("palette.pop"), "running command closes palette");
    assert!(run.has("rows"), "board switched to list view");

    // Re-open with ctrl-k and close with Escape.
    run.key("ctrl-k").unwrap();
    assert!(run.has("palette.pop"));
    run.key("escape").unwrap();
    assert!(!run.has("palette.pop"), "escape closes palette");
    run.close().unwrap();
}

#[test]
fn right_click_context_menu_moves_and_deletes_card() {
    let (mut run, dir) = start("card-ctx");
    assert!(!run.has("cardmenu.pop"));

    let card1_title = saved_card(&dir, 1)["title"].as_str().unwrap().to_string();
    run.right_click_at("card-1").unwrap();
    assert!(
        run.has("cardmenu.pop"),
        "right-clicking a card opens card context menu"
    );

    // Open "Move to" submenu (opt2: Open=0, Pop out=1, Move to=2) and pick Done (last other col).
    run.hover("cardmenu.opt2").unwrap();
    assert!(
        run.has("cardmenu.sub2.pop"),
        "hovering Move to opens column submenu"
    );
    run.click_at("cardmenu.sub2.opt2").unwrap();
    assert!(!run.has("cardmenu.pop"));
    autosave(&mut run);
    assert!(saved_column(&dir, 3).contains(&card1_title));
    assert!(!saved_column(&dir, 0).contains(&card1_title));

    // Right-click card-3 and delete via context menu (opt4: after separator).
    let card3_title = saved_card(&dir, 3)["title"].as_str().unwrap().to_string();
    run.right_click_at("card-3").unwrap();
    assert!(run.has("cardmenu.pop"));
    run.click_at("cardmenu.opt4").unwrap();
    assert!(run.has("confirm"), "delete opens confirm dialog");
    run.click_at("confirm-ok").unwrap();
    assert!(!run.has("card-3"));
    autosave(&mut run);
    assert!(!saved_column(&dir, 0).contains(&card3_title));
    run.close().unwrap();
}

#[test]
fn popout_card_window_edits_live_sync_with_main_board() {
    let (mut run, dir) = start("popout");
    run.click_at("card-8").unwrap();
    assert!(run.has("panel"));
    run.click_at("panel-popout").unwrap();

    assert_eq!(run.windows(), vec!["card-8"]);
    assert!(!run.has("panel"), "docked panel closes on pop out");
    assert!(run.window_has("card-8", "panel-title"));

    // Edit title in the pop-out window.
    run.window_click_at("card-8", "panel-title").unwrap();
    run.window_key("card-8", "ctrl-a").unwrap();
    window_type_text(&mut run, "card-8", "Popout synced title");
    assert!(
        has_text(&run, "Popout synced title"),
        "main board live-updates from pop-out window: {:?}",
        run.texts()
    );

    // Add and toggle a checklist item in the pop-out window.
    run.window_click_at("card-8", "check-new").unwrap();
    window_type_text(&mut run, "card-8", "check popout");
    run.window_key("card-8", "enter").unwrap();
    run.animate(0.5).unwrap();
    assert!(run.window_has("card-8", "check-progress"));
    assert!(
        run.window_texts("card-8")
            .unwrap()
            .iter()
            .any(|t| t == "0/1")
    );
    run.window_click_at("card-8", "check-box-0").unwrap();
    assert!(
        run.window_texts("card-8")
            .unwrap()
            .iter()
            .any(|t| t == "1/1")
    );

    // Autosave persists changes made in the pop-out window.
    autosave(&mut run);
    let c = saved_card(&dir, 8);
    assert_eq!(c["title"], "Popout synced title");
    assert_eq!(c["checks"][0]["text"], "check popout");
    assert_eq!(c["checks"][0]["done"], true);

    // Closing the pop-out window cleans up.
    run.window_close("card-8").unwrap();
    assert!(run.windows().is_empty());
    run.close().unwrap();
}
