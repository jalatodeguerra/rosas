//! M6a tests: menus (menubar, context menu, submenus, check items, shortcuts) and 11 new components.

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn test_program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start() -> Headless {
    let mut run =
        Headless::start_sized(&test_program("m6a"), (900.0, 1200.0)).expect("m6a program loads");
    run.wait_sent(1).expect("first render sent");
    run.settle().expect("program settles");
    run
}

fn status(run: &Headless) -> String {
    run.texts()
        .into_iter()
        .find(|t| t.starts_with("radio="))
        .unwrap_or_default()
}

fn field(run: &Headless, name: &str) -> String {
    let s = status(run);
    let at = s
        .find(&format!("{name}="))
        .unwrap_or_else(|| panic!("no `{name}` in `{s}`"));
    let rest = &s[at + name.len() + 1..];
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
fn context_menu_opens_on_right_click_and_runs_item() {
    let mut run = start();
    assert!(!run.has("ctx-target.ctx.pop"));
    run.right_click_at("ctx-target").unwrap();
    assert!(
        run.has("ctx-target.ctx.pop"),
        "right-click opens context menu"
    );
    run.click_at("ctx-target.ctx.opt0").unwrap();
    assert!(!run.has("ctx-target.ctx.pop"));
    assert_eq!(field(&run, "log"), "inspect");
    run.close().unwrap();
}

#[test]
fn menubar_switches_on_hover_opens_submenu_and_toggles_check() {
    let mut run = start();
    run.click_at("mb.sec0").unwrap();
    assert!(run.has("mb.m0.pop"));
    assert!(has_text(&run, "Ctrl+N"), "shortcut hint rendered");

    // Hover submenu item -> cascading submenu opens; pick SubItem -> closes all and runs.
    run.hover("mb.m0.opt1").unwrap();
    assert!(run.has("mb.m0.sub1.pop"));
    run.click_at("mb.m0.sub1.opt0").unwrap();
    assert!(!run.has("mb.m0.pop"));
    assert!(!run.has("mb.m0.sub1.pop"));
    assert_eq!(field(&run, "log"), "sub");

    // Open File, hover View -> switches section immediately, toggle check item.
    run.click_at("mb.sec0").unwrap();
    run.hover("mb.sec1").unwrap();
    assert!(run.has("mb.m1.pop"));
    assert!(!run.has("mb.m0.pop"));
    assert_eq!(field(&run, "dark"), "false");
    run.click_at("mb.m1.opt0").unwrap();
    assert_eq!(field(&run, "dark"), "true");
    run.close().unwrap();
}

#[test]
fn radio_slider_and_number_input_work() {
    let mut run = start();
    run.click_at("rg.opt2").unwrap();
    assert_eq!(field(&run, "radio"), "2");

    let track = run.rect("sl.track").expect("slider track rect");
    let thumb = run.rect("sl.thumb").expect("slider thumb rect");
    let track_mid = track[0] + track[2] / 2.0;
    let thumb_mid = thumb[0] + thumb[2] / 2.0;
    assert!(
        (thumb_mid - track_mid).abs() < 2.0,
        "initial slider thumb at 50% should sit at track center: thumb={thumb:?} track={track:?}"
    );

    run.focus("sl").unwrap();
    run.key("right").unwrap();
    assert_eq!(field(&run, "slider"), "60");
    run.key("left").unwrap();
    run.key("left").unwrap();
    assert_eq!(field(&run, "slider"), "40");

    assert_eq!(field(&run, "num"), "2");
    run.click_at("ni.inc").unwrap();
    assert_eq!(field(&run, "num"), "3");
    run.click_at("ni.dec").unwrap();
    assert_eq!(field(&run, "num"), "2");
    run.close().unwrap();
}

#[test]
fn combobox_filters_and_selects() {
    let mut run = start();
    assert_eq!(field(&run, "combo"), "0");
    run.click_at("cb").unwrap();
    assert!(run.has("cb.pop"));
    run.click_at("cb.search").unwrap();
    run.type_text("cher").unwrap();
    assert!(run.has("cb.opt0"));
    assert!(!run.has("cb.opt1"));
    run.click_at("cb.opt0").unwrap();
    assert_eq!(field(&run, "combo"), "2");
    assert!(!run.has("cb.pop"));
    run.close().unwrap();
}

#[test]
fn tree_expands_collapses_and_selects() {
    let mut run = start();
    assert!(!run.has("tr.node.child"));
    run.click_at("tr.tog.dir").unwrap();
    assert!(run.has("tr.node.child"));
    run.click_at("tr.node.child").unwrap();
    assert_eq!(field(&run, "tree"), "child");
    run.click_at("tr.tog.dir").unwrap();
    assert!(!run.has("tr.node.child"));
    run.close().unwrap();
}

#[test]
fn table_sorts_and_selects_rows() {
    let mut run = start();
    assert_eq!(field(&run, "sort"), "0:true");
    run.click_at("tb.col0").unwrap();
    assert_eq!(field(&run, "sort"), "0:false");
    run.click_at("tb.col1").unwrap();
    assert_eq!(field(&run, "sort"), "1:true");
    run.click_at("tb.row1").unwrap();
    assert_eq!(field(&run, "row"), "1");
    run.close().unwrap();
}

#[test]
fn breadcrumbs_accordion_progress_popover_and_command_palette() {
    let mut run = start();
    // Breadcrumbs: ancestor click fires; last entry is non-interactive current text.
    run.click_at("bc.item1").unwrap();
    assert_eq!(field(&run, "crumb"), "1");

    // Accordion toggles body.
    assert!(!run.has("acc-inside"));
    run.click_at("ac.head").unwrap();
    assert!(run.has("acc-inside"));
    assert_eq!(field(&run, "acc"), "true");

    // Progress exists.
    assert!(run.has("pr"));

    // Popover opens and closes on Escape.
    run.click_at("pop-btn").unwrap();
    assert!(run.has("pv.pop"));
    run.focus("pv.pop").unwrap();
    run.key("escape").unwrap();
    assert!(!run.has("pv.pop"));

    // Command palette opens with Ctrl+K, filters, and runs chosen item.
    run.key("ctrl-k").unwrap();
    assert!(run.has("pal.pop"));
    run.type_text("build").unwrap();
    assert!(run.has("pal.opt0"));
    assert!(!run.has("pal.opt1"));
    run.click_at("pal.opt0").unwrap();
    assert!(!run.has("pal.pop"));
    assert_eq!(field(&run, "log"), "build");
    run.close().unwrap();
}
