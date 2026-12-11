//! M3 tests: the component kit (`rosas-kit`) and the theme. Deterministic and tick-driven: time
//! passes through `Headless::elapse` (virtual time), never through a sleep.

use std::path::PathBuf;

use rosas_run::headless::Headless;

fn program(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("programs")
        .join(name)
}

fn start(name: &str) -> Headless {
    let mut run = Headless::start_sized(&program(name), (800.0, 900.0)).expect("the program loads");
    run.wait_sent(1).expect("the first render is sent");
    run.settle().expect("the program settles");
    run
}

fn status(run: &Headless) -> String {
    run.texts().first().cloned().unwrap_or_default()
}

fn has_text(run: &Headless, t: &str) -> bool {
    run.texts().iter().any(|x| x == t)
}

#[test]
fn explore() {
    let mut run = start("m3");
    println!("{}", status(&run));
    run.click_at("cb").unwrap();
    println!("{}", status(&run));
    run.click_at("sel").unwrap();
    println!("{} pop={} focused={:?}", status(&run), run.has("sel.pop"), run.focused());
    run.key("down").unwrap();
    println!("{} focused={:?}", status(&run), run.focused());
    run.key("enter").unwrap();
    println!("{} pop={} focused={:?}", status(&run), run.has("sel.pop"), run.focused());
    run.close().unwrap();
}
