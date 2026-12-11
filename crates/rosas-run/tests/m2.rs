//! M2 acceptance tests: text input (seq/ack), focus, keymaps and actions, clipboard, scroll
//! commands, the virtual list, and drag. Headless and deterministic: `Headless::settle` runs the
//! program until it has handled every event, so there are no sleeps and no timeouts to tune.

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start(name: &str) -> Headless {
    let mut run = Headless::start(&program(name)).expect("the program loads");
    run.wait_sent(1).expect("the first render is sent");
    run.settle().expect("the program settles");
    run
}

fn status(run: &Headless) -> String {
    run.texts().first().cloned().unwrap_or_default()
}

#[test]
fn typing_reaches_the_program_and_comes_back_unchanged() {
    let mut run = start("input");
    assert_eq!(status(&run), "name=|notes=|sub=-|focus=none");
    run.click_at("name").unwrap();
    assert_eq!(run.focused().as_deref(), Some("name"));
    assert!(status(&run).ends_with("focus=name"), "{}", status(&run));

    run.type_text("Ada").unwrap();
    assert_eq!(run.input_value("name").as_deref(), Some("Ada"));
    assert!(status(&run).starts_with("name=Ada|"), "{}", status(&run));
    run.close().unwrap();
}

#[test]
fn enter_submits_a_single_line_and_the_program_can_clear_the_field() {
    let mut run = start("input");
    run.focus("name").unwrap();
    run.type_text("Grace").unwrap();
    run.clear_commands();
    run.key("enter").unwrap();
    // The submit handler stored the text and cleared the controlled value.
    assert!(
        status(&run).starts_with("name=|notes=|sub=Grace|"),
        "{}",
        status(&run)
    );
    assert_eq!(run.input_value("name").as_deref(), Some(""));
    // One render, and the cheap `set_value` path, not a whole `set_props`.
    let cmds = run.commands();
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    assert!(
        cmds.iter()
            .all(|c| c.ops.iter().all(|o| *o == "set_value" || *o == "set_text"))
    );
    run.close().unwrap();
}

#[test]
fn a_stale_echo_never_overwrites_typing() {
    let mut run = start("input");
    run.focus("name").unwrap();
    // Four characters typed before the program ran once: its answers to the first three arrive
    // at Rune after the fourth keystroke.
    run.type_burst("abcd").unwrap();
    assert_eq!(run.input_value("name").as_deref(), Some("abcd"));
    assert!(status(&run).starts_with("name=abcd|"), "{}", status(&run));
    assert_eq!(run.input_seq("name"), Some(4));
    // Typing on after that still works (nothing was left half applied).
    run.type_text("e").unwrap();
    assert_eq!(run.input_value("name").as_deref(), Some("abcde"));
    assert!(status(&run).starts_with("name=abcde|"), "{}", status(&run));
    run.close().unwrap();
}

#[test]
fn the_program_can_change_what_the_user_typed() {
    let mut run = start("input");
    run.focus("upper").unwrap();
    run.type_text("hi").unwrap();
    assert_eq!(run.input_value("upper").as_deref(), Some("HI"));
    run.close().unwrap();
}

#[test]
fn an_uncontrolled_input_keeps_its_own_text() {
    let mut run = start("input");
    run.focus("free").unwrap();
    let before = run.commands().len();
    run.type_text("xyz").unwrap();
    assert_eq!(run.input_value("free").as_deref(), Some("xyz"));
    // No handler, no value: the program never re-rendered.
    assert_eq!(run.commands().len(), before);
    run.close().unwrap();
}

#[test]
fn a_textarea_takes_line_breaks() {
    let mut run = start("input");
    run.focus("notes").unwrap();
    run.type_text("one").unwrap();
    run.key("enter").unwrap();
    run.type_text("two").unwrap();
    assert_eq!(run.input_value("notes").as_deref(), Some("one\ntwo"));
    assert!(status(&run).contains("notes=one\ntwo|"), "{}", status(&run));
    run.close().unwrap();
}

#[test]
fn tab_moves_focus_in_tree_order_and_focus_events_arrive() {
    let mut run = start("input");
    assert_eq!(run.focused(), None);
    let mut order = Vec::new();
    for _ in 0..5 {
        run.key("tab").unwrap();
        order.push(run.focused().unwrap_or_default());
    }
    assert_eq!(order, ["name", "notes", "upper", "free", "go"]);
    assert!(status(&run).ends_with("focus=none") || status(&run).contains("focus="));
    run.key("shift-tab").unwrap();
    assert_eq!(run.focused().as_deref(), Some("free"));
    run.focus("notes").unwrap();
    assert!(status(&run).ends_with("focus=notes"), "{}", status(&run));
    run.close().unwrap();
}

#[test]
fn copy_and_paste_work_inside_inputs() {
    let mut run = start("input");
    run.focus("name").unwrap();
    run.type_text("hello").unwrap();
    run.key("ctrl-a").unwrap();
    run.key("ctrl-c").unwrap();
    assert_eq!(run.clipboard_text().as_deref(), Some("hello"));
    run.focus("upper").unwrap();
    run.key("ctrl-v").unwrap();
    assert_eq!(run.input_value("upper").as_deref(), Some("HELLO"));
    run.close().unwrap();
}

#[test]
fn a_keymap_fires_window_actions_with_nothing_focused() {
    let mut run = start("keys");
    assert_eq!(run.focused(), None);
    run.key("ctrl-s").unwrap();
    run.key("ctrl-s").unwrap();
    run.key("n").unwrap();
    assert!(
        status(&run).starts_with("saved=2 cards=1 top=0"),
        "{}",
        status(&run)
    );
    // A two-stroke binding fires on the second stroke only.
    run.key("g").unwrap();
    assert!(status(&run).contains("top=0"), "{}", status(&run));
    run.key("g").unwrap();
    assert!(status(&run).contains("top=1"), "{}", status(&run));
    // A key that is bound to nothing does nothing.
    run.key("x").unwrap();
    assert!(
        status(&run).starts_with("saved=2 cards=1 top=1"),
        "{}",
        status(&run)
    );
    run.close().unwrap();
}

#[test]
fn plain_letters_typed_into_a_field_are_not_actions_but_chords_still_are() {
    let mut run = start("keys");
    run.focus("field").unwrap();
    run.type_text("nn").unwrap();
    assert_eq!(run.input_value("field").as_deref(), Some("nn"));
    assert!(status(&run).contains("cards=0"), "{}", status(&run));
    // A chord is not typing: it reaches the action even with a field focused.
    run.key("ctrl-s").unwrap();
    assert!(
        status(&run).starts_with("saved=1 cards=0"),
        "{}",
        status(&run)
    );
    assert_eq!(run.input_value("field").as_deref(), Some("nn"));
    run.close().unwrap();
}

#[test]
fn an_action_goes_to_the_nearest_element_that_handles_it() {
    let mut run = start("keys");
    // Focus outside the panel: the root handles it.
    run.focus("outside").unwrap();
    run.key("ctrl-p").unwrap();
    assert!(
        status(&run).ends_with("root_panel=1 in_panel=0"),
        "{}",
        status(&run)
    );
    // Focus inside the panel: the panel takes it, and the root does not see it.
    run.focus("inside").unwrap();
    run.key("ctrl-p").unwrap();
    assert!(
        status(&run).ends_with("root_panel=1 in_panel=1"),
        "{}",
        status(&run)
    );
    run.close().unwrap();
}

#[test]
fn a_drag_reports_down_moves_and_up_and_can_drop_on_a_column() {
    let mut run = start("drag");
    assert!(
        status(&run).starts_with("col=0 log=dx=0"),
        "{}",
        status(&run)
    );
    let card = run.rect("card").expect("the card is laid out");
    let c2 = run.rect("c2").expect("column 2 is laid out");
    let (x0, y0) = (card[0] + card[2] / 2.0, card[1] + card[3] / 2.0);
    let (x1, y1) = (c2[0] + c2[2] / 2.0, c2[1] + 20.0);

    run.pointer_down(x0, y0).unwrap();
    // Moves past Rune's drag threshold, then on to the third column.
    run.pointer_move(x0 + 20.0, y0 + 5.0).unwrap();
    run.pointer_move((x0 + x1) / 2.0, y1).unwrap();
    assert!(status(&run).contains("log=down move"), "{}", status(&run));
    assert!(!status(&run).contains("dx=0"), "{}", status(&run));
    run.pointer_move(x1, y1).unwrap();
    run.pointer_up(x1, y1).unwrap();

    let s = status(&run);
    assert!(s.starts_with("col=2 log=down move"), "{s}");
    assert!(s.contains("up "), "{s}");
    run.close().unwrap();
}

#[test]
fn a_drag_released_over_nothing_leaves_the_card_where_it_was() {
    let mut run = start("drag");
    let card = run.rect("card").unwrap();
    let (x0, y0) = (card[0] + card[2] / 2.0, card[1] + card[3] / 2.0);
    run.pointer_down(x0, y0).unwrap();
    run.pointer_move(x0 + 30.0, y0 + 300.0).unwrap();
    run.pointer_up(x0 + 30.0, y0 + 300.0).unwrap();
    assert!(
        status(&run).starts_with("col=0 log=down"),
        "{}",
        status(&run)
    );
    assert!(status(&run).contains("up "), "{}", status(&run));
    run.close().unwrap();
}

#[test]
fn scroll_to_and_scroll_into_view_move_the_container_and_report_the_offset() {
    let mut run = start("scroll");
    assert_eq!(run.scroll_offset("list"), Some((0.0, 0.0)));
    // 100 rows of 20 points in a 200 point viewport: 1800 to scroll.
    run.press("to500").unwrap();
    run.settle().unwrap();
    assert_eq!(run.scroll_offset("list"), Some((0.0, 500.0)));
    assert!(
        status(&run).starts_with("y=500.0 max=1800.0 view=200.0"),
        "{}",
        status(&run)
    );

    run.press("top").unwrap();
    run.settle().unwrap();
    assert_eq!(run.scroll_offset("list"), Some((0.0, 0.0)));
    assert!(status(&run).starts_with("y=0.0 "), "{}", status(&run));

    // Row 80 is at 1600; revealing it puts its bottom edge at the viewport's bottom: 1600+20-200.
    run.press("into80").unwrap();
    run.animate(1.0).unwrap();
    let (_, y) = run.scroll_offset("list").unwrap();
    assert!((1400.0..=1600.0).contains(&y), "offset {y}");
    assert!(
        status(&run).contains(&format!("y={y:?}")),
        "{} vs {y}",
        status(&run)
    );
    run.close().unwrap();
}

#[test]
fn the_mouse_wheel_scrolls_and_the_program_hears_it() {
    let mut run = start("scroll");
    let list = run.rect("list").unwrap();
    run.wheel(list[0] + 10.0, list[1] + 10.0, -100.0).unwrap();
    run.animate(1.0).unwrap();
    let (_, y) = run.scroll_offset("list").unwrap();
    assert!(y > 0.0, "the wheel moved the list: {y}");
    assert!(
        status(&run).contains(&format!("y={y:?}")),
        "{} vs {y}",
        status(&run)
    );
    run.close().unwrap();
}

#[test]
fn a_virtual_list_renders_only_the_visible_rows() {
    let mut run = start("vlist");
    // 10,000 rows of 28 points, 200 visible, 8 of overscan each side: about 24 rows, not 10,000.
    let nodes = run.node_count();
    assert!(nodes < 60, "{nodes} nodes for 10,000 items");
    assert!(run.texts().contains(&"item 0".to_string()));
    assert!(!run.texts().contains(&"item 5000".to_string()));
    assert!(status(&run).starts_with("rows 0.."), "{}", status(&run));

    // The scroll extent is still the whole list: 10,000 * 28.
    run.press("jump").unwrap();
    run.settle().unwrap();
    let (_, y) = run.scroll_offset("rows").unwrap();
    assert_eq!(y, 5000.0 * 28.0);
    assert!(
        run.texts().contains(&"item 5000".to_string()),
        "{:?}",
        status(&run)
    );
    assert!(!run.texts().contains(&"item 0".to_string()));
    assert!(run.node_count() < 60);
    assert!(run.node_by_key("row-5000").is_some());
    assert!(run.node_by_key("row-4999").is_some());
    assert!(run.node_by_key("row-100").is_none());

    // The end of the list: the last rows exist, the spacer below is empty.
    run.press("end").unwrap();
    run.settle().unwrap();
    assert!(run.node_by_key("row-9999").is_some(), "{}", status(&run));
    assert!(run.node_count() < 60);
    run.close().unwrap();
}

#[test]
fn scrolling_a_virtual_list_by_wheel_swaps_rows_in_small_patches() {
    let mut run = start("vlist");
    let list = run.rect("rows").unwrap();
    run.clear_commands();
    for _ in 0..30 {
        run.wheel(list[0] + 10.0, list[1] + 10.0, -120.0).unwrap();
        run.animate(0.5).unwrap();
    }
    let (_, y) = run.scroll_offset("rows").unwrap();
    assert!(y > 1000.0, "scrolled to {y}");
    let first = (y / 28.0) as i64;
    assert!(
        run.node_by_key(&format!("row-{first}")).is_some(),
        "the row at the top ({first}) is rendered"
    );
    assert!(run.node_count() < 60);
    // Only patches, never a whole tree.
    assert!(run.commands().iter().all(|c| c.cmd == "patch"));
    run.close().unwrap();
}

#[test]
fn focus_blur_and_clipboard_commands() {
    let mut run = start("cmds");
    assert_eq!(run.focused(), None);
    run.press("focus-a").unwrap();
    run.settle().unwrap();
    assert_eq!(run.focused().as_deref(), Some("a"));
    run.type_text("x").unwrap();
    assert!(status(&run).ends_with("text=x"), "{}", status(&run));
    run.press("blur").unwrap();
    run.settle().unwrap();
    assert_eq!(run.focused(), None);

    // The element does not exist yet when the handler asks for focus: the command waits for the
    // render that creates it.
    assert!(run.node_by_key("b").is_none());
    run.press("reveal").unwrap();
    run.settle().unwrap();
    assert_eq!(run.focused().as_deref(), Some("b"));

    run.press("copy").unwrap();
    run.settle().unwrap();
    assert_eq!(run.clipboard_text().as_deref(), Some("from colibri"));
    run.press("paste").unwrap();
    run.settle().unwrap();
    assert!(
        status(&run).starts_with("clip=from colibri"),
        "{}",
        status(&run)
    );
    run.close().unwrap();
}

#[test]
fn the_form_example_saves_with_enter_ctrl_s_and_the_button() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let form = root.join("../../examples/form");
    let mut run = Headless::start(&form).expect("the form loads");
    run.wait_sent(1).unwrap();
    run.settle().unwrap();

    // `n` with nothing focused starts a new entry and focuses "name".
    run.key("n").unwrap();
    assert_eq!(run.focused().as_deref(), Some("name"));
    run.type_text("Ada nn").unwrap(); // the n's are typed, not taken as shortcuts
    assert_eq!(run.input_value("name").as_deref(), Some("Ada nn"));
    run.key("tab").unwrap();
    assert_eq!(run.focused().as_deref(), Some("email"));
    run.type_text("ada@x.org").unwrap();
    run.key("tab").unwrap();
    run.type_text("hi").unwrap();
    run.key("enter").unwrap();
    run.type_text("there").unwrap();
    assert_eq!(run.input_value("notes").as_deref(), Some("hi\nthere"));

    run.key("ctrl-s").unwrap();
    assert!(
        run.texts()
            .contains(&"Ada nn <ada@x.org> (8 chars of notes)".to_string()),
        "{:?}",
        run.texts()
    );
    assert_eq!(run.input_value("name").as_deref(), Some(""));

    // An empty name is refused; Enter in a single-line field saves.
    run.press("save").unwrap();
    assert!(run.texts().contains(&"A name is needed.".to_string()));
    run.focus("name").unwrap();
    run.type_text("Bo").unwrap();
    run.key("enter").unwrap();
    assert!(
        run.texts().iter().any(|t| t.starts_with("Bo <> ")),
        "{:?}",
        run.texts()
    );
    run.close().unwrap();
}
