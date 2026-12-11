//! The windowed backend: Rune on the main thread, the Colibri `Vm` on a second thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};

use rosas_embed::EmbedOptions;

use crate::HostOptions;
use crate::native::{Backend, Counters, Incoming, Sink};

/// Opens a window and runs the program at `path` until it ends or the window closes.
///
/// Must be called on the process main thread (Rune never uses `with_any_thread`).
pub fn run(path: &Path, title: &'static str) -> Result<(), String> {
    run_sized(path, title, (640.0, 480.0))
}

/// Like [`run`], with the initial window size in points.
pub fn run_sized(path: &Path, title: &'static str, size: (f32, f32)) -> Result<(), String> {
    run_with(path, title, size, &HostOptions::default())
}

/// Like [`run_sized`], with the program's arguments, environment and clock (see [`HostOptions`]).
pub fn run_with(
    path: &Path,
    title: &'static str,
    size: (f32, f32),
    options: &HostOptions,
) -> Result<(), String> {
    let options = options.clone();
    let (app, handle) =
        rosas_embed::build_app(EmbedOptions::new().title(title).size(size.0, size.1));
    let (tx, rx) = mpsc::channel::<Incoming>();
    let event_tx = tx.clone();
    let counters = Arc::new(Counters::default());
    let event_counters = Arc::clone(&counters);
    handle.set_on_event(move |event| {
        event_counters.incoming.fetch_add(1, Ordering::SeqCst);
        let _ = event_tx.send(Incoming::Rune(event));
    });

    let vm_handle = handle.clone();
    let path: PathBuf = path.to_path_buf();
    let vm_thread = std::thread::Builder::new()
        .name("colibri".into())
        .stack_size(crate::VM_STACK_SIZE)
        .spawn(move || -> Result<(), String> {
            // The `Vm` is built here, on this thread: it is `!Send`.
            let result = (|| {
                let backend = Backend::new(Sink::Window(vm_handle.clone()), rx, tx, counters);
                let mut vm = crate::load_vm(&path, backend, &options).map_err(|e| e.to_string())?;
                vm.run_main().map_err(|e| e.to_string())?;
                // Coroutines `main` started and did not wait for.
                vm.run_event_loop().map_err(|e| e.to_string())
            })();
            // Whatever the reason the program ended, the window has no one to talk to.
            vm_handle.unmount();
            result
        })
        .map_err(|e| e.to_string())?;

    // `App::args` keeps Rune from reading our command line as its own flags.
    let window = app.args(Vec::new()).try_run();
    // The window is gone (or never opened); make sure the program learns it even if it is
    // mid-wait, then wait for it to end.
    handle.unmount();
    let program = vm_thread
        .join()
        .map_err(|_| "the Colibri thread panicked".to_string())?;
    window.and(program)
}
