//! Rosa's host.
//!
//! Rune owns the process main thread (winit refuses to start anywhere else). A Colibri `Vm` is
//! `!Send` but can be built on any thread, so it lives on a second thread of its own. The two
//! meet in the host module `rosas_native`, which has three functions:
//!
//! * `send(line: str)`: one NDJSON `HostCommand` for Rune (`replace_tree`, `patch`, ...).
//! * `next_event() -> str`: JSON of the next Rune `EmbedEvent`; waits through `Ctx::run_async`,
//!   so other coroutines keep running. When the window closes it returns `{"type":"unmounted"}`
//!   (and keeps returning it). `{"type":"wake"}` is a wake-up (below).
//! * `wake()`: pushes a synthetic `wake` event into the same channel, so a coroutine that
//!   changed state ends the app loop's wait (`Cx.notify` calls it).
//!
//! There are two backends behind those functions: a real window ([`window`]) and Rune's
//! GPU-free [`rosas_embed::HeadlessEmbed`] ([`headless`]), which tests drive step by step.

pub mod headless;
pub mod native;
pub mod tray;
pub mod window;

use std::path::Path;

use colibri_runtime as colibri;

/// Stack of the thread the `Vm` runs on. Colibri keeps its calls on the heap, but host calls that
/// call back into Colibri use the Rust stack, so the Colibri CLI also runs on a big one (the
/// pages are only committed when touched).
pub const VM_STACK_SIZE: usize = 256 * 1024 * 1024;

/// What the program sees of the world beyond `rosas_native`: its arguments (`os.args()`), a fixed
/// environment, and a frozen wall clock, all optional. Tests use them to be hermetic (a temporary
/// data folder, a known "now"); the command line fills `args` from what follows the program path.
#[derive(Clone, Debug, Default)]
pub struct HostOptions {
    /// What `os.args()` returns.
    pub args: Vec<String>,
    /// When set, exactly these variables are the program's environment (instead of the process's).
    pub env: Option<Vec<(String, String)>>,
    /// When set, the wall clock (`datetime.now()`, `time.unix()`) is frozen at this Unix time.
    pub unix_time: Option<f64>,
}

impl HostOptions {
    fn std_config(&self) -> colibri_std::StdConfig {
        let mut config = colibri_std::StdConfig {
            args: self.args.clone(),
            ..colibri_std::StdConfig::default()
        };
        if let Some(vars) = &self.env {
            config.env = colibri_std::EnvSource::Fixed(vars.iter().cloned().collect());
        }
        if let Some(t) = self.unix_time {
            config.clock = Box::new(colibri_std::ManualClock::new(t));
        }
        config
    }
}

fn new_vm(
    backend: native::Backend,
    big_stack: bool,
    options: &HostOptions,
) -> Result<colibri::Vm, colibri::Error> {
    // Programs may read and write files (the board app keeps its data in a folder), read the
    // environment and the clock. No network, no FFI.
    let mut builder = colibri::Vm::builder()
        .allow(colibri::Cap::Fs)
        .allow(colibri::Cap::Os);
    if big_stack {
        // Only on a thread that really has that stack (`VM_STACK_SIZE`).
        builder = builder
            .max_call_depth(colibri::DEFAULT_MAX_CALL_DEPTH)
            .native_stack_budget(VM_STACK_SIZE - 16 * 1024 * 1024);
    }
    let mut vm = builder.build();
    colibri_std::install_with(&mut vm, options.std_config())?;
    native::register(&mut vm, backend)?;
    Ok(vm)
}

fn entry_of(path: &Path) -> colibri::Entry<'_> {
    if path.is_dir() {
        colibri::Entry::Package(path)
    } else {
        colibri::Entry::File(path)
    }
}

/// A `Vm` with the standard library and the `rosas_native` module (backed by `backend`), and the
/// program at `path` (a `.colibri` file or a package folder) loaded and run up to `main`.
pub fn load_vm(
    path: &Path,
    backend: native::Backend,
    options: &HostOptions,
) -> Result<colibri::Vm, colibri::Error> {
    let mut vm = new_vm(backend, true, options)?;
    vm.load_path(path)?;
    Ok(vm)
}

/// Like [`load_vm`], but `main` has not started: [`colibri::Vm::start_entry`] runs it as a
/// coroutine that the host ticks.
pub fn load_vm_deferred(
    path: &Path,
    backend: native::Backend,
    options: &HostOptions,
) -> Result<colibri::Vm, colibri::Error> {
    // The headless driver runs on the caller's thread (a test thread), so the default budget.
    let mut vm = new_vm(backend, false, options)?;
    vm.load_from_deferred(&colibri::DiskFs, entry_of(path))?;
    Ok(vm)
}
