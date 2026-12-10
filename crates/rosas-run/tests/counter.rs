//! M0 acceptance test: the counter example, headless (no display, no GPU).
//!
//! The Colibri program renders "Pressed 0 times", the test presses the button by its key, and the
//! program (through `rosas_native`, Rune's embedding protocol and a real Rune `Runtime`) has to
//! re-render "Pressed 1 times".

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn example(name: &str) -> PathBuf {
    // crates/rosas-run -> the repository root. No `..` and no `canonicalize` (on Windows that
    // gives a `\\?\` path).
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = root
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/rosas-run");
    root.join("examples").join(name)
}

#[test]
fn counter_press_changes_the_text() {
    let mut run = Headless::start(&example("counter")).expect("the counter loads");
    run.wait_sent(1).expect("the first render is sent");
    assert_eq!(run.texts(), ["Pressed 0 times", "Add one"]);

    run.press("add").expect("the button can be pressed");
    assert_eq!(run.texts()[0], "Pressed 1 times");

    run.press("add").expect("the button can be pressed again");
    run.press("add").expect("and again");
    assert_eq!(run.texts()[0], "Pressed 3 times");

    run.close()
        .expect("the program ends when the window closes");
}

#[test]
fn unknown_key_is_an_error() {
    let mut run = Headless::start(&example("counter")).expect("the counter loads");
    run.wait_sent(1).expect("the first render is sent");
    assert!(run.press("nope").is_err());
    run.close()
        .expect("the program ends when the window closes");
}
