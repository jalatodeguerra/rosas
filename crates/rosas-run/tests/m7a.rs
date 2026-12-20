//! M7a tests: multiple native windows sharing live state.

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn test_program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start() -> Headless {
    let mut run = Headless::start(&test_program("m7a")).expect("m7a program loads");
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
fn secondary_window_opens_syncs_both_ways_and_closes() {
    let mut run = start();
    assert!(run.windows().is_empty());

    run.click_at("open-sub").unwrap();
    assert_eq!(run.windows(), vec!["sub"]);
    assert!(run.window_has("sub", "sub-inc"));
    assert_eq!(run.window_texts("sub").unwrap()[0], "sub:0");
    assert_eq!(field(&run, "sub"), "true");

    // Increment in secondary window -> both windows update.
    run.window_click_at("sub", "sub-inc").unwrap();
    assert_eq!(field(&run, "count"), "1");
    assert_eq!(run.window_texts("sub").unwrap()[0], "sub:1");

    // Increment in primary window -> secondary window updates.
    run.click_at("inc").unwrap();
    assert_eq!(field(&run, "count"), "2");
    assert_eq!(run.window_texts("sub").unwrap()[0], "sub:2");

    // Close from program via cx.close_window.
    run.click_at("close-sub").unwrap();
    assert!(run.windows().is_empty());
    assert_eq!(field(&run, "closed"), "1");
    assert_eq!(field(&run, "sub"), "false");
    run.close().unwrap();
}

#[test]
fn user_close_runs_callback_and_allows_reopen() {
    let mut run = start();
    run.click_at("open-sub").unwrap();
    assert_eq!(run.windows(), vec!["sub"]);

    run.window_close("sub").unwrap();
    assert!(run.windows().is_empty());
    assert_eq!(field(&run, "closed"), "1");
    assert_eq!(field(&run, "sub"), "false");

    // Re-opening the same id works cleanly.
    run.click_at("open-sub").unwrap();
    assert_eq!(run.windows(), vec!["sub"]);
    assert_eq!(field(&run, "sub"), "true");
    run.window_click_at("sub", "sub-close").unwrap();
    assert!(run.windows().is_empty());
    assert_eq!(field(&run, "closed"), "2");
    run.close().unwrap();
}

#[test]
fn multiple_secondary_windows_sync_independently() {
    let mut run = start();
    run.click_at("open-two").unwrap();
    assert_eq!(run.windows(), vec!["w1", "w2"]);

    run.window_click_at("w1", "sub-inc").unwrap();
    assert_eq!(field(&run, "count"), "1");
    assert_eq!(run.window_texts("w1").unwrap()[0], "w1:1");
    assert_eq!(run.window_texts("w2").unwrap()[0], "w2:1");

    run.window_close("w1").unwrap();
    assert_eq!(run.windows(), vec!["w2"]);
    run.window_click_at("w2", "sub-inc").unwrap();
    assert_eq!(field(&run, "count"), "2");
    assert_eq!(run.window_texts("w2").unwrap()[0], "w2:2");
    run.close().unwrap();
}
