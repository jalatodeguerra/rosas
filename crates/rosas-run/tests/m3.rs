//! M3 tests: the component kit (`rosas-kit`) and the theme. Deterministic and tick-driven: time
//! passes through `Headless::elapse` (virtual time), never through a sleep.

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(name)
}

fn test_program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start_at(path: PathBuf, size: (f32, f32)) -> Headless {
    let mut run = Headless::start_sized(&path, size).expect("the program loads");
    run.wait_sent(1).expect("the first render is sent");
    run.settle().expect("the program settles");
    run
}

fn start() -> Headless {
    start_at(test_program("m3"), (800.0, 1000.0))
}

fn status(run: &Headless) -> String {
    run.texts().first().cloned().unwrap_or_default()
}

fn field(run: &Headless, name: &str) -> String {
    let s = status(run);
    let at = s
        .find(&format!("{name}="))
        .unwrap_or_else(|| panic!("no `{name}` in `{s}`"));
    let rest = &s[at + name.len() + 1..];
    // `log` is last and may hold spaces; the others end at the next space.
    if name == "log" {
        rest.to_string()
    } else {
        rest.split(' ').next().unwrap_or("").to_string()
    }
}

fn has_text(run: &Headless, t: &str) -> bool {
    run.texts().iter().any(|x| x == t)
}

#[test]
fn a_button_presses_and_a_disabled_one_does_not() {
    let mut run = start();
    assert_eq!(field(&run, "log"), "-");
    run.click_at("btn-off").unwrap();
    assert_eq!(field(&run, "log"), "-", "a disabled button ignores clicks");
    run.click_at("btn").unwrap();
    assert_eq!(field(&run, "log"), "pressed");
    run.close().unwrap();
}

#[test]
fn a_button_changes_its_fill_on_hover_and_back() {
    let mut run = start();
    let rest = run.fill("btn").unwrap();
    run.clear_commands();
    run.hover("btn").unwrap();
    let hot = run.fill("btn").unwrap();
    assert_ne!(rest, hot, "hover feedback is a re-render with another fill");
    // One patch, and only a prop change for the button (no tree churn).
    let cmds = run.commands();
    assert!(
        cmds.iter()
            .all(|c| c.cmd == "patch" && c.ops.iter().all(|o| *o == "set_props")),
        "{cmds:?}"
    );
    run.unhover().unwrap();
    assert_eq!(run.fill("btn").unwrap(), rest);
    // A disabled button has no hover feedback.
    let off = run.fill("btn-off").unwrap();
    run.hover("btn-off").unwrap();
    assert_eq!(run.fill("btn-off").unwrap(), off);
    run.close().unwrap();
}

#[test]
fn checkbox_and_switch_toggle_by_click_and_by_keyboard() {
    let mut run = start();
    assert_eq!(field(&run, "checked"), "false");
    run.click_at("cb").unwrap();
    assert_eq!(field(&run, "checked"), "true");
    assert!(has_text(&run, "✓"), "the check mark is drawn");
    run.click_at("cb").unwrap();
    assert_eq!(field(&run, "checked"), "false");
    assert!(!has_text(&run, "✓"));

    // Space on the focused control (Rune's), and Enter (the kit keymap's `ui.activate`).
    run.focus("sw").unwrap();
    run.key("space").unwrap();
    assert_eq!(field(&run, "on"), "true");
    run.key("enter").unwrap();
    assert_eq!(field(&run, "on"), "false");
    run.close().unwrap();
}

#[test]
fn text_field_types_and_shows_its_error() {
    let mut run = start();
    assert!(run.has("name.input"));
    run.click_at("name.input").unwrap();
    assert_eq!(run.focused().as_deref(), Some("name.input"));
    run.type_text("x").unwrap();
    assert_eq!(run.input_value("name.input").as_deref(), Some("x"));
    assert!(run.has("name.error"));
    assert!(has_text(&run, "bad"));
    run.type_text("y").unwrap();
    assert!(!run.has("name.error"), "the message goes with the cause");
    run.close().unwrap();
}

#[test]
fn select_opens_chooses_and_closes() {
    let mut run = start();
    assert_eq!(field(&run, "sel"), "0");
    assert!(!run.has("sel.pop"));

    // Click opens; the focus moves to the selected option.
    run.click_at("sel").unwrap();
    assert!(run.has("sel.pop"));
    assert_eq!(run.focused().as_deref(), Some("sel.opt0"));

    // Click an option: chosen, closed, focus back on the trigger.
    run.click_at("sel.opt2").unwrap();
    assert_eq!(field(&run, "sel"), "2");
    assert!(!run.has("sel.pop"));
    assert_eq!(run.focused().as_deref(), Some("sel"));
    assert!(has_text(&run, "Gamma"));

    // Keyboard: Enter opens, Down/Up move the focus, Enter chooses.
    run.key("enter").unwrap();
    assert!(run.has("sel.pop"));
    assert_eq!(run.focused().as_deref(), Some("sel.opt2"));
    run.key("up").unwrap();
    assert_eq!(run.focused().as_deref(), Some("sel.opt1"));
    run.key("down").unwrap();
    run.key("down").unwrap(); // past the end: stays on the last
    assert_eq!(run.focused().as_deref(), Some("sel.opt2"));
    run.key("up").unwrap();
    run.key("enter").unwrap();
    assert_eq!(field(&run, "sel"), "1");
    assert!(!run.has("sel.pop"));

    // Esc closes without choosing; so does a click outside.
    run.click_at("sel").unwrap();
    run.key("down").unwrap();
    run.key("escape").unwrap();
    assert!(!run.has("sel.pop"));
    assert_eq!(field(&run, "sel"), "1");
    assert_eq!(run.focused().as_deref(), Some("sel"));
    run.click_at("sel").unwrap();
    assert!(run.has("sel.pop"));
    run.click_at("sel.scrim").unwrap();
    assert!(!run.has("sel.pop"));
    assert_eq!(field(&run, "sel"), "1");
    run.close().unwrap();
}

#[test]
fn the_select_popup_sits_under_its_trigger_in_the_top_layer() {
    let mut run = start();
    let trigger = run.rect("sel").unwrap();
    run.click_at("sel").unwrap();
    // The popup drops in from 4 points above its place (a short spring): let it arrive.
    run.animate(0.5).unwrap();
    let pop = run.rect("sel.pop").unwrap();
    assert!((pop[0] - trigger[0]).abs() < 1.0, "same left edge");
    assert!(
        (pop[1] - (trigger[1] + trigger[3] + 4.0)).abs() < 1.0,
        "4 points under the trigger: {pop:?} vs {trigger:?}"
    );
    // It is the last child of the root element, so it paints over and hits before the rest.
    let kids = run.child_keys("root").unwrap();
    assert_eq!(
        &kids[kids.len() - 2..],
        ["sel.scrim", "sel.pop"],
        "{kids:?}"
    );
    run.close().unwrap();
}

#[test]
fn a_menu_runs_the_chosen_item_and_closes() {
    let mut run = start();
    run.click_at("menu").unwrap();
    assert!(run.has("menu.pop"));
    // Nothing is highlighted before the first Down; the first live row has the focus.
    assert_eq!(run.focused().as_deref(), Some("menu.opt0"));
    run.key("down").unwrap();
    assert_eq!(run.focused().as_deref(), Some("menu.opt1"));
    run.key("enter").unwrap();
    assert_eq!(field(&run, "log"), "two");
    assert!(!run.has("menu.pop"));
    run.click_at("menu").unwrap();
    run.click_at("menu.opt0").unwrap();
    assert_eq!(field(&run, "log"), "one");
    run.close().unwrap();
}

#[test]
fn a_popup_menu_opens_at_a_point_and_esc_closes_it() {
    let mut run = start();
    run.click_at("ctx-open").unwrap();
    assert!(run.has("ctx.pop"));
    run.animate(0.5).unwrap();
    let r = run.rect("ctx.pop").unwrap();
    assert!(
        (r[0] - 300.0).abs() < 1.0 && (r[1] - 100.0).abs() < 1.0,
        "{r:?}"
    );
    run.key("escape").unwrap();
    assert!(!run.has("ctx.pop"));
    run.close().unwrap();
}

#[test]
fn tabs_switch_by_click_and_by_arrow_keys() {
    let mut run = start();
    assert_eq!(field(&run, "tab"), "0");
    run.click_at("tabs.tab1").unwrap();
    assert_eq!(field(&run, "tab"), "1");
    assert_eq!(run.focused().as_deref(), Some("tabs.tab1"));
    run.key("right").unwrap();
    assert_eq!(field(&run, "tab"), "2");
    assert_eq!(run.focused().as_deref(), Some("tabs.tab2"));
    run.key("right").unwrap(); // the end
    assert_eq!(field(&run, "tab"), "2");
    run.key("left").unwrap();
    run.key("left").unwrap();
    assert_eq!(field(&run, "tab"), "0");
    run.close().unwrap();
}

#[test]
fn list_selection_follows_clicks_and_up_down() {
    let mut run = start();
    assert_eq!(field(&run, "pick"), "0");
    run.click_at("list.row2").unwrap();
    assert_eq!(field(&run, "pick"), "2");
    assert_eq!(run.focused().as_deref(), Some("list"));
    run.key("down").unwrap();
    assert_eq!(field(&run, "pick"), "3");
    run.key("down").unwrap(); // the end
    assert_eq!(field(&run, "pick"), "3");
    run.key("up").unwrap();
    run.key("up").unwrap();
    run.key("up").unwrap();
    run.key("up").unwrap(); // the start
    assert_eq!(field(&run, "pick"), "0");
    run.close().unwrap();
}

#[test]
fn a_dialog_takes_the_focus_closes_on_esc_and_gives_it_back() {
    let mut run = start();
    assert!(!run.has("dlg"));
    run.click_at("open").unwrap();
    assert_eq!(field(&run, "dlg"), "true");
    assert!(run.has("dlg"));
    assert!(run.has("dlg.layer"));
    assert_eq!(run.focused().as_deref(), Some("dlg"), "focus moved in");

    // Esc closes (the app's `on_close` ran) and the focus returns to what opened it.
    run.key("escape").unwrap();
    assert_eq!(field(&run, "dlg"), "false");
    assert_eq!(field(&run, "log"), "closed");
    assert!(!run.has("dlg"));
    assert_eq!(run.focused().as_deref(), Some("open"));

    // Open again and close with the dialog's own button.
    run.click_at("open").unwrap();
    run.click_at("ok").unwrap();
    assert_eq!(field(&run, "log"), "ok");
    assert!(!run.has("dlg"));
    assert_eq!(run.focused().as_deref(), Some("open"));
    run.close().unwrap();
}

#[test]
fn dragging_the_divider_resizes_the_split_pane() {
    let mut run = start();
    assert_eq!(field(&run, "split"), "120");
    let d = run.rect("split.divider").unwrap();
    let (x, y) = (d[0] + d[2] / 2.0, d[1] + d[3] / 2.0);
    run.pointer_down(x, y).unwrap();
    run.pointer_move(x + 20.0, y).unwrap();
    run.pointer_move(x + 60.0, y).unwrap();
    run.pointer_up(x + 60.0, y).unwrap();
    let after: i32 = field(&run, "split").parse().unwrap();
    assert!(
        (170..=182).contains(&after),
        "dragged about 60 points: {after}"
    );
    // The first pane really is that wide now.
    run.animate(0.5).unwrap();
    let first = run.rect("split.first").unwrap();
    assert!((first[2] - after as f32).abs() < 1.5, "{first:?}");

    // Far to the left: stops at the minimum (80).
    let d = run.rect("split.divider").unwrap();
    let (x, y) = (d[0] + d[2] / 2.0, d[1] + d[3] / 2.0);
    run.pointer_down(x, y).unwrap();
    run.pointer_move(x - 20.0, y).unwrap();
    run.pointer_move(x - 300.0, y).unwrap();
    run.pointer_up(x - 300.0, y).unwrap();
    assert_eq!(field(&run, "split"), "80");
    run.close().unwrap();
}

#[test]
fn a_toast_disappears_after_its_time_in_virtual_time() {
    let mut run = start();
    run.click_at("toast").unwrap();
    assert_eq!(field(&run, "toasts"), "1");
    assert!(has_text(&run, "Saved"));
    run.clear_commands();
    // The program waits 3 s of scheduler time; no real time passes in this test.
    run.elapse(2.9).unwrap();
    assert_eq!(field(&run, "toasts"), "1");
    assert!(has_text(&run, "Saved"));
    assert!(run.commands().is_empty(), "time alone sends nothing");
    run.elapse(0.2).unwrap();
    assert_eq!(field(&run, "toasts"), "0");
    assert!(!has_text(&run, "Saved"));
    assert!(!run.has("toasts"));
    run.close().unwrap();
}

#[test]
fn a_toast_can_be_dismissed_by_hand() {
    let mut run = start();
    run.click_at("toast").unwrap();
    run.click_at("toast-1-x").unwrap();
    assert_eq!(field(&run, "toasts"), "0");
    // Its timer still comes due later and finds nothing to remove.
    run.elapse(5.0).unwrap();
    assert_eq!(field(&run, "toasts"), "0");
    run.close().unwrap();
}

#[test]
fn a_tooltip_appears_after_its_delay_and_goes_when_the_pointer_leaves() {
    let mut run = start();
    run.hover("tipbtn").unwrap();
    assert!(!run.has("tt:tipbtn.tip"));
    run.elapse(0.4).unwrap();
    assert!(!run.has("tt:tipbtn.tip"), "not yet");
    run.elapse(0.2).unwrap();
    assert!(run.has("tt:tipbtn.tip"));
    assert!(has_text(&run, "A tip"));
    run.unhover().unwrap();
    assert!(!run.has("tt:tipbtn.tip"));

    // Leaving before the delay: the old timer must not show it later.
    run.hover("tipbtn").unwrap();
    run.elapse(0.3).unwrap();
    run.unhover().unwrap();
    run.elapse(1.0).unwrap();
    assert!(!run.has("tt:tipbtn.tip"));
    // And a second visit starts its own full delay.
    run.hover("tipbtn").unwrap();
    run.elapse(0.3).unwrap();
    assert!(!run.has("tt:tipbtn.tip"));
    run.elapse(0.3).unwrap();
    assert!(run.has("tt:tipbtn.tip"));
    run.close().unwrap();
}

#[test]
fn the_theme_switches_at_run_time_and_an_app_can_override_tokens() {
    let mut run = start();
    // Light: the root is filled with the light `bg`, the primary button with the accent.
    assert_eq!(run.fill("root").unwrap(), "#f7f7f8");
    assert_eq!(run.fill("btn").unwrap(), "#5e6ad2");
    assert_eq!(run.fill("cb").unwrap_or_default(), "");

    run.clear_commands();
    run.click_at("theme-dark").unwrap();
    // The whole tree is re-coloured with patches only (no new tree), and the window background
    // follows.
    let cmds = run.commands();
    assert!(cmds.iter().all(|c| c.cmd == "patch"), "{cmds:?}");
    assert_eq!(run.fill("root").unwrap(), "#0e0e10");
    assert_eq!(run.fill("btn").unwrap(), "#5e6ad2");
    assert_eq!(
        run.fill("tipbtn").unwrap(),
        "#161618",
        "a secondary button on the dark surface"
    );
    run.click_at("theme-dark").unwrap();
    assert_eq!(run.fill("root").unwrap(), "#f7f7f8");
    assert_eq!(run.fill("tipbtn").unwrap(), "#ffffff");

    // An accent override reaches every component that uses the accent.
    run.click_at("theme-pink").unwrap();
    assert_eq!(run.fill("btn").unwrap(), "#d6336c");
    run.click_at("theme-dark").unwrap();
    assert_eq!(
        run.fill("btn").unwrap(),
        "#d6336c",
        "the override survives a theme switch"
    );
    run.click_at("theme-pink").unwrap();
    assert_eq!(run.fill("btn").unwrap(), "#5e6ad2");
    run.close().unwrap();
}

#[test]
fn both_themes_keep_text_readable() {
    // `Theme.low_contrast()` lists the pairs under WCAG AA; the programs print nothing for them.
    let mut run = start_at(test_program("contrast"), (400.0, 300.0));
    let lines = run.texts();
    assert_eq!(
        lines,
        ["light: ok", "dark: ok", "pink: low", "pink fixed: ok"]
    );
    run.close().unwrap();
}

#[test]
fn a_click_on_a_menu_row_that_cannot_be_chosen_does_not_close_the_menu() {
    // Found by the board app: such a click used to fall through to the scrim behind the popup.
    let mut run = start_at(program("examples/gallery"), (1100.0, 900.0));
    run.click_at("menu-actions").unwrap();
    assert!(run.has("menu-actions.pop"));
    run.animate(0.5).unwrap();
    // Row 2 is the disabled "Move (soon)", row 3 the separator.
    run.click_at("menu-actions.opt2").unwrap();
    assert!(
        run.has("menu-actions.pop"),
        "a disabled row keeps the menu open"
    );
    run.click_at("menu-actions.opt3").unwrap();
    assert!(
        run.has("menu-actions.pop"),
        "a separator keeps the menu open"
    );
    // A click outside still closes it.
    run.click_at("show-toast").unwrap();
    assert!(!run.has("menu-actions.pop"));
    run.close().unwrap();
}

#[test]
fn the_gallery_renders_in_both_themes_and_rune_accepts_every_prop() {
    let mut run = start_at(program("examples/gallery"), (1100.0, 900.0));
    // (the keymap goes first as `other`)
    assert_eq!(run.commands()[1].cmd, "replace_tree");
    // The window size is reported by the first layout, which re-renders once (popups use it).
    let before = run.commands().len();
    assert!(before <= 4, "{:?}", run.commands());
    let nodes = run.node_count();
    assert!(nodes > 150, "the whole gallery is there: {nodes} nodes");
    for key in [
        "b-primary",
        "cb-1",
        "sw-1",
        "tf-name",
        "ta-bio",
        "sel-lang",
        "menu-actions",
        "tabs",
        "people",
        "split",
        "open-dialog",
        "show-toast",
    ] {
        assert!(run.has(key), "missing {key}");
        // Laid out: a size, so Rune built the node from the props it was sent.
        let r = run.rect(key).unwrap();
        assert!(r[2] > 0.0 && r[3] > 0.0, "{key} has no size: {r:?}");
    }
    let light = run.fill("b-primary").unwrap();

    // The switch in the header toggles the theme: one patch, no full replace, and the program is
    // still running (it ends when Rune refuses an update it cannot recover from).
    run.click_at("theme").unwrap();
    let cmds = run.commands();
    // (the pointer reaching the switch is one patch, the click another)
    assert!(cmds.len() > before && cmds.len() <= before + 2, "{cmds:?}");
    assert!(cmds[before..].iter().all(|c| c.cmd == "patch"));
    let last = cmds.last().unwrap();
    assert!(
        last.ops
            .iter()
            .all(|o| *o == "set_props" || *o == "set_text"),
        "{:?}",
        last.ops
    );
    assert!(has_text(&run, "dark"));
    assert_eq!(run.node_count(), nodes, "same tree, new colours");
    let dark = run.fill("b-primary").unwrap();
    assert_eq!(light, dark, "the accent is the same in both themes");
    assert_ne!(run.fill("left").unwrap_or_default(), "x");

    // Every overlay opens in the dark theme too.
    for (open, key) in [
        ("sel-lang", "sel-lang.pop"),
        ("menu-actions", "menu-actions.pop"),
    ] {
        run.click_at(open).unwrap();
        assert!(run.has(key), "{key}");
        run.key("escape").unwrap();
        assert!(!run.has(key));
    }
    run.click_at("open-dialog").unwrap();
    assert!(run.has("dlg"));
    run.key("escape").unwrap();
    run.click_at("show-toast").unwrap();
    assert!(run.has("toasts"));
    run.elapse(3.5).unwrap();
    assert!(!run.has("toasts"));

    // And back to light.
    run.click_at("theme").unwrap();
    assert!(has_text(&run, "light"));
    assert_eq!(
        run.commands()
            .iter()
            .filter(|c| c.cmd == "replace_tree")
            .count(),
        1
    );
    run.close().unwrap();
}

/// Numbers for SPIKE-NOTES (`cargo test --release -p rosas-run --test m3 -- --ignored --nocapture`).
#[test]
#[ignore]
fn gallery_timing() {
    use std::time::Instant;
    let t0 = Instant::now();
    let mut run = start_at(program("examples/gallery"), (1100.0, 1040.0));
    println!("gallery: load + first render + settle {:?}", t0.elapsed());
    println!("gallery: {} nodes", run.node_count());
    let n = 10;
    let t = Instant::now();
    for _ in 0..n {
        run.hover("b-primary").unwrap();
        run.hover("b-ghost").unwrap();
    }
    println!("gallery: hover re-render {:?} each", t.elapsed() / (2 * n));
    let t = Instant::now();
    for _ in 0..n {
        run.click_at("theme").unwrap();
    }
    println!("gallery: theme switch {:?} each", t.elapsed() / n);
    run.close().unwrap();
}
