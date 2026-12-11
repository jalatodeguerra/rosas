//! `rosas-run PATH`: run a Colibri program (a file or a package folder) in a Rune window.
//!
//! `rosas-run --headless PATH [--press KEY]...` runs it without a window or GPU, presses the
//! nodes with those keys in order, and prints the text nodes after each step (with `--texts`).

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut headless = false;
    let mut texts = false;
    let mut presses = Vec::new();
    let mut path: Option<PathBuf> = None;
    let mut size = (640.0f32, 480.0f32);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--headless" => headless = true,
            "--texts" => texts = true,
            "--press" => match args.next() {
                Some(key) => presses.push(key),
                None => return usage("--press needs a key"),
            },
            "--size" => {
                let parsed = args.next().and_then(|v| {
                    let (w, h) = v.split_once('x')?;
                    Some((w.parse().ok()?, h.parse().ok()?))
                });
                match parsed {
                    Some(s) => size = s,
                    None => return usage("--size needs WIDTHxHEIGHT"),
                }
            }
            "-h" | "--help" => return usage(""),
            _ if path.is_none() => path = Some(PathBuf::from(arg)),
            _ => return usage(&format!("unexpected argument `{arg}`")),
        }
    }
    let Some(path) = path else {
        return usage("no program given");
    };
    let result = if headless {
        run_headless(&path, texts, &presses)
    } else {
        rosas_run::window::run_sized(&path, "Rosa's", size)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("rosas-run: {message}");
            ExitCode::FAILURE
        }
    }
}

fn usage(problem: &str) -> ExitCode {
    if !problem.is_empty() {
        eprintln!("rosas-run: {problem}");
    }
    eprintln!("usage: rosas-run [--size WxH] [--headless [--texts] [--press KEY]...] PATH");
    ExitCode::from(2)
}

fn run_headless(path: &std::path::Path, texts: bool, presses: &[String]) -> Result<(), String> {
    let mut run = rosas_run::headless::Headless::start(path)?;
    run.wait_sent(1)?;
    if texts {
        println!("{:?}", run.texts());
    }
    for key in presses {
        run.press(key)?;
        if texts {
            println!("{:?}", run.texts());
        }
    }
    run.close()
}
