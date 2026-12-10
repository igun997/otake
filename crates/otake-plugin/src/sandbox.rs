//! The sandbox a plugin runs in. A plugin is a WebAssembly module with one import, the call
//! to its host, so it reaches nothing that [`HostCalls`] does not hand to it. It holds a
//! bounded amount of memory, and work that goes on too long without a call to the host is
//! cut off.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use otake_core::{Error, Result};
use serde_json::{json, Value};
use tokio::runtime::Handle;
use wasmtime::{
    AsContextMut as _, Caller, Config, Engine, Extern, ExternType, Linker, Memory, Module, Store,
    StoreLimits, StoreLimitsBuilder, Trap, TypedFunc, ValType,
};

use crate::host::HostCalls;
use crate::protocol::{self, Answer, Call, Describe};

/// How often the clock that cuts off long work ticks.
const TICK: Duration = Duration::from_millis(50);

/// The largest message either way: a body of 8 MiB in base64, and room around it.
const MAX_MESSAGE: usize = 24 * 1024 * 1024;

/// The longest pause before a plugin that keeps failing is started again.
const MAX_PAUSE: Duration = Duration::from_secs(300);

/// The engine that compiles and runs modules, and the clock its limits go by. One per
/// process.
pub struct Runtime {
    engine: Engine,
    stop: Arc<AtomicBool>,
}

impl Runtime {
    pub fn new() -> Result<Runtime> {
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config)
            .map_err(|e| Error::internal(format!("cannot start the plugin runtime: {e}")))?;
        let stop = Arc::new(AtomicBool::new(false));
        let (clock, stopped) = (engine.clone(), stop.clone());
        std::thread::Builder::new()
            .name("otake-plugin-clock".to_owned())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    std::thread::sleep(TICK);
                    clock.increment_epoch();
                }
            })?;
        Ok(Runtime { engine, stop })
    }

    /// Compiles a module and checks that it is a plugin: that it asks the host for nothing
    /// but the one call, and has the functions Otake calls.
    pub fn compile(&self, wasm: &[u8]) -> Result<Module> {
        let module = Module::new(&self.engine, wasm).map_err(|e| {
            Error::invalid(format!("the module is not WebAssembly Otake can run: {e}"))
        })?;
        for import in module.imports() {
            let host_call = import.module() == "otake"
                && import.name() == "host_call"
                && matches!(import.ty(), ExternType::Func(ty) if signature(&ty, 2, Some(true)));
            if !host_call {
                return Err(Error::invalid(format!(
                    "the module imports `{}.{}`; a plugin is built for wasm32-unknown-unknown and imports only `otake.host_call`",
                    import.module(),
                    import.name()
                )));
            }
        }
        let exports = [
            ("otake_alloc", 1, Some(false)),
            ("otake_free", 2, None),
            ("otake_call", 2, Some(true)),
        ];
        for (name, params, result) in exports {
            let sound = matches!(
                module.get_export(name),
                Some(ExternType::Func(ty)) if signature(&ty, params, result)
            );
            if !sound {
                return Err(Error::invalid(format!(
                    "the module does not export `{name}` as a plugin does"
                )));
            }
        }
        if !matches!(module.get_export("memory"), Some(ExternType::Memory(_))) {
            return Err(Error::invalid("the module does not export its memory"));
        }
        Ok(module)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Whether a function takes `params` 32-bit numbers and gives back nothing (`None`), a
/// 64-bit number (`Some(true)`) or a 32-bit one (`Some(false)`).
fn signature(ty: &wasmtime::FuncType, params: usize, result: Option<bool>) -> bool {
    let params_fit = ty.params().len() == params && ty.params().all(|p| matches!(p, ValType::I32));
    let results: Vec<ValType> = ty.results().collect();
    let result_fits = matches!(
        (result, results.as_slice()),
        (None, []) | (Some(true), [ValType::I64]) | (Some(false), [ValType::I32])
    );
    params_fit && result_fits
}

struct State {
    limits: StoreLimits,
    calls: Arc<HostCalls>,
    tokio: Handle,
    /// How many ticks of the clock the plugin may work between two calls to the host.
    ticks: u64,
}

/// One running module.
struct Sandbox {
    store: Store<State>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    free: TypedFunc<(u32, u32), ()>,
    call: TypedFunc<(u32, u32), u64>,
}

impl Sandbox {
    fn start(
        engine: &Engine,
        module: &Module,
        calls: Arc<HostCalls>,
        tokio: Handle,
    ) -> Result<Sandbox> {
        let limits = calls.limits();
        let ticks = (limits.work.as_millis() / TICK.as_millis()).max(1) as u64;
        let state = State {
            limits: StoreLimitsBuilder::new()
                .memory_size(limits.memory)
                .memories(1)
                .instances(1)
                .build(),
            calls,
            tokio,
            ticks,
        };
        let mut store = Store::new(engine, state);
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(ticks);

        let mut linker = Linker::new(engine);
        linker
            .func_wrap("otake", "host_call", host_call)
            .map_err(|e| Error::internal(format!("cannot set up the plugin's host: {e}")))?;
        let broken = |e: wasmtime::Error| stopped(&e, "while starting");
        let instance = linker.instantiate(&mut store, module).map_err(broken)?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| Error::invalid("the module does not export its memory"))?;
        Ok(Sandbox {
            alloc: instance
                .get_typed_func(&mut store, "otake_alloc")
                .map_err(broken)?,
            free: instance
                .get_typed_func(&mut store, "otake_free")
                .map_err(broken)?,
            call: instance
                .get_typed_func(&mut store, "otake_call")
                .map_err(broken)?,
            memory,
            store,
        })
    }

    /// One call. The outer error means the instance is broken and has to go; the inner one
    /// is the plugin's own answer.
    fn call(&mut self, method: &str, params: Value) -> Result<Result<Value>> {
        let request = serde_json::to_vec(&json!({"method": method, "params": params}))
            .map_err(|e| Error::internal(e.to_string()))?;
        if request.len() > MAX_MESSAGE {
            return Ok(Err(Error::invalid("the call is too large for a plugin")));
        }
        let broken = |e: wasmtime::Error| stopped(&e, &format!("in `{method}`"));
        self.store.set_epoch_deadline(self.store.data().ticks);
        let at = self
            .alloc
            .call(&mut self.store, request.len() as u32)
            .map_err(broken)?;
        self.memory
            .write(&mut self.store, at as usize, &request)
            .map_err(|_| {
                Error::internal("the plugin gave a place for the call that is not in its memory")
            })?;
        let packed = self
            .call
            .call(&mut self.store, (at, request.len() as u32))
            .map_err(broken)?;
        let (ptr, len) = ((packed >> 32) as u32, packed as u32);
        if len as usize > MAX_MESSAGE {
            return Err(Error::internal("the plugin's answer is too large"));
        }
        let mut answer = vec![0u8; len as usize];
        self.memory
            .read(&self.store, ptr as usize, &mut answer)
            .map_err(|_| Error::internal("the plugin's answer is not in its memory"))?;
        self.free
            .call(&mut self.store, (ptr, len))
            .map_err(broken)?;
        let answer: Answer = serde_json::from_slice(&answer)
            .map_err(|e| Error::internal(format!("the plugin's answer cannot be read: {e}")))?;
        Ok(protocol::result(answer))
    }
}

/// The plugin's one import: reads a call out of its memory, has the host carry it out, and
/// writes the answer into a buffer the plugin allocates.
fn host_call(mut caller: Caller<'_, State>, ptr: u32, len: u32) -> wasmtime::Result<u64> {
    let memory = caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or_else(|| wasmtime::Error::msg("the module has no memory"))?;
    if len as usize > MAX_MESSAGE {
        return Err(wasmtime::Error::msg("a call to the host is too large"));
    }
    let mut request = vec![0u8; len as usize];
    memory.read(&caller, ptr as usize, &mut request)?;
    let answer = match serde_json::from_slice::<Call>(&request) {
        Ok(call) => {
            let state = caller.data();
            let calls = state.calls.clone();
            protocol::answer(
                state
                    .tokio
                    .block_on(calls.handle(&call.method, call.params)),
            )
        }
        Err(e) => protocol::answer(Err(Error::invalid(format!("the call cannot be read: {e}")))),
    };
    let bytes = serde_json::to_vec(&answer)?;
    let alloc = caller
        .get_export("otake_alloc")
        .and_then(Extern::into_func)
        .ok_or_else(|| wasmtime::Error::msg("the module has no otake_alloc"))?
        .typed::<u32, u32>(&caller)?;
    let at = alloc.call(&mut caller, bytes.len() as u32)?;
    memory.write(&mut caller, at as usize, &bytes)?;
    // What the host did took its own time; the plugin's starts again.
    let ticks = caller.data().ticks;
    caller.as_context_mut().set_epoch_deadline(ticks);
    Ok((u64::from(at) << 32) | bytes.len() as u64)
}

/// Why an instance stopped, in words for the person who installed the plugin.
fn stopped(error: &wasmtime::Error, whereabouts: &str) -> Error {
    match error.downcast_ref::<Trap>() {
        Some(Trap::Interrupt) => Error::unavailable(format!(
            "the plugin worked too long {whereabouts} without an answer and was stopped"
        )),
        Some(Trap::UnreachableCodeReached) => Error::unavailable(format!(
            "the plugin stopped {whereabouts}: it failed, or it ran out of the memory it may use"
        )),
        Some(trap) => Error::unavailable(format!("the plugin stopped {whereabouts}: {trap}")),
        None => Error::unavailable(format!("the plugin stopped {whereabouts}: {error}")),
    }
}

/// What an instance runs: a module in the sandbox, or, for a plugin an admin trusted, a
/// program of its own.
#[derive(Clone)]
enum Program {
    Module { engine: Engine, module: Module },
    Native(std::path::PathBuf),
}

enum Running {
    Sandbox(Sandbox),
    Process(crate::native::Process),
}

impl Program {
    fn start(&self, calls: Arc<HostCalls>, tokio: Handle) -> Result<Running> {
        match self {
            Program::Module { engine, module } => {
                Sandbox::start(engine, module, calls, tokio).map(Running::Sandbox)
            }
            Program::Native(program) => {
                crate::native::Process::start(program, calls, tokio).map(Running::Process)
            }
        }
    }
}

impl Running {
    fn call(&mut self, method: &str, params: Value) -> Result<Result<Value>> {
        match self {
            Running::Sandbox(sandbox) => sandbox.call(method, params),
            Running::Process(process) => process.call(method, params),
        }
    }
}

/// A plugin in one workspace: what it runs, what the host does for it, and the instance that
/// is running, if one is. An instance that breaks is dropped; the next call starts a new
/// one, after a pause that grows when it keeps breaking.
pub struct Instance {
    program: Program,
    calls: Arc<HostCalls>,
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    running: Option<Running>,
    /// How often in a row it broke.
    failures: u32,
    /// Not started again before this.
    paused_until: Option<Instant>,
}

impl Instance {
    pub fn new(runtime: &Runtime, module: Module, calls: HostCalls) -> Instance {
        Instance {
            program: Program::Module {
                engine: runtime.engine.clone(),
                module,
            },
            calls: Arc::new(calls),
            inner: Arc::default(),
        }
    }

    /// A plugin that is a program of its own: it runs outside the sandbox, with the rights of
    /// whoever runs Otake, and speaks the same messages over its standard input and output.
    /// What it asks of the host is checked as ever; what it does by itself is not.
    pub fn native(program: &std::path::Path, calls: HostCalls) -> Instance {
        Instance {
            program: Program::Native(program.to_owned()),
            calls: Arc::new(calls),
            inner: Arc::default(),
        }
    }

    /// Calls the plugin and waits for its answer. Calls to one instance run one after
    /// another.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let (program, calls, inner) =
            (self.program.clone(), self.calls.clone(), self.inner.clone());
        let tokio = Handle::current();
        let method = method.to_owned();
        // The module runs on a thread of its own: its calls to the host wait there for
        // requests and files without holding up anything else.
        tokio::task::spawn_blocking(move || {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            let inner = &mut *guard;
            if let Some(until) = inner.paused_until {
                let now = Instant::now();
                if now < until {
                    return Err(Error::unavailable(format!(
                        "the plugin stopped {} times in a row; it is started again in {} s",
                        inner.failures,
                        (until - now).as_secs().max(1)
                    )));
                }
            }
            let outcome = match inner.running.as_mut() {
                Some(running) => running.call(&method, params),
                None => program
                    .start(calls, tokio)
                    .and_then(|running| inner.running.insert(running).call(&method, params)),
            };
            match outcome {
                Ok(answer) => {
                    inner.failures = 0;
                    inner.paused_until = None;
                    answer
                }
                Err(broken) => {
                    inner.running = None;
                    inner.failures += 1;
                    // Once is bad luck; from the second time on it waits, twice as long
                    // each time.
                    inner.paused_until = (inner.failures > 1).then(|| {
                        let pause = Duration::from_secs(1 << (inner.failures - 1).min(16));
                        Instant::now() + pause.min(MAX_PAUSE)
                    });
                    Err(broken)
                }
            }
        })
        .await
        .map_err(|e| Error::internal(format!("the plugin's thread ended badly: {e}")))?
    }

    /// What the plugin offers.
    pub async fn describe(&self) -> Result<Describe> {
        let described = self.call("describe", Value::Null).await?;
        serde_json::from_value(described)
            .map_err(|e| Error::invalid(format!("the plugin describes itself wrongly: {e}")))
    }

    /// Drops the running instance; the next call starts a fresh one.
    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        *inner = Inner::default();
    }
}
