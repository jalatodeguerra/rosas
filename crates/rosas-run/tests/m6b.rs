//! M6b tests: native OS system tray API driven through `MockTray` in headless mode.

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn test_program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start() -> Headless {
    let mut run = Headless::start(&test_program("m6b")).expect("m6b program loads");
    run.wait_sent(1).expect("first render sent");
    run.settle().expect("program settles");
    run
}

fn status(run: &Headless) -> String {
    run.texts().into_iter().next().unwrap_or_default()
}

fn field(run: &Headless, name: &str) -> String {
    let s = status(run);
    let at = s
        .find(&format!("{name}="))
        .unwrap_or_else(|| panic!("no `{name}` in `{s}`"));
    let rest = &s[at + name.len() + 1..];
    rest.split(' ').next().unwrap_or("").to_string()
}

#[test]
fn tray_initializes_with_menu_check_submenu_shortcut_and_separator() {
    let mut run = start();
    let tray = run.tray().expect("tray is registered");
    assert!(tray.active);
    assert_eq!(tray.id, "dev.rosas.m6b");
    assert_eq!(tray.title, "Rosa's M6b");
    assert_eq!(tray.tooltip, "Idle");
    assert_eq!(tray.icon_name, "rosas-icon");
    assert_eq!(tray.menu.len(), 5);
    assert_eq!(tray.menu[0].shortcut.as_deref(), Some("mod+o"));
    assert_eq!(tray.menu[1].kind, "check");
    assert!(!tray.menu[1].checked);
    assert_eq!(tray.menu[2].kind, "submenu");
    assert_eq!(tray.menu[2].items.len(), 1);
    assert!(!tray.menu[3].enabled);
    assert_eq!(tray.menu[4].kind, "sep");
    run.close().unwrap();
}

#[test]
fn tray_activate_and_menu_clicks_update_ui_and_state() {
    let mut run = start();
    run.tray_activate().unwrap();
    assert_eq!(field(&run, "activates"), "1");
    assert_eq!(field(&run, "last"), "activate");

    run.tray_menu_click("open").unwrap();
    assert_eq!(field(&run, "last"), "open");

    // Check item toggles and updates the live tray spec.
    run.tray_menu_click("mute").unwrap();
    assert_eq!(field(&run, "checked"), "true");
    let tray = run.tray().unwrap();
    assert!(tray.menu[1].checked);
    assert_eq!(tray.tooltip, "Muted");

    // Submenu item click works.
    run.tray_menu_click("away").unwrap();
    assert_eq!(field(&run, "last"), "away");

    // Disabled item refuses click.
    assert!(run.tray_menu_click("disabled").is_err());
    assert_eq!(field(&run, "last"), "away");
    run.close().unwrap();
}

#[test]
fn tray_menu_opened_updates_menu_dynamically() {
    let mut run = start();
    run.tray_menu_opened().unwrap();
    assert_eq!(field(&run, "opens"), "1");
    let tray = run.tray().unwrap();
    assert_eq!(tray.tooltip, "Opened 1");
    assert_eq!(tray.menu[0].label.as_deref(), Some("Open #1"));
    run.close().unwrap();
}

#[test]
fn tray_remove_and_restore_work() {
    let mut run = start();
    assert!(run.tray().is_some());
    run.click_at("rm").unwrap();
    assert!(run.tray().is_none());
    assert!(run.tray_activate().is_err());
    assert!(run.tray_menu_click("open").is_err());

    run.click_at("add").unwrap();
    let tray = run.tray().expect("tray restored");
    assert_eq!(tray.title, "Rosa's M6b");
    run.tray_activate().unwrap();
    assert_eq!(field(&run, "activates"), "1");
    run.close().unwrap();
}
