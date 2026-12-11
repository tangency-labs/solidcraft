// A worker of the build with threads (src/threads.rs): the page's own wasm, on the page's memory.
//
// The page sends its wasm-bindgen script, its compiled module, its shared memory, this worker's
// number and its stack size. The worker starts the wasm on them and runs copies of the kernel's
// parallel work until the page closes (`solidcraft_thread_run` never returns). Work that traps
// (a panic) is reported to the page's pool as failed, and the worker stops.
self.solidcraftThread = true;
const fail = (error) => setTimeout(() => { throw error; });
self.addEventListener(
  "message",
  async (event) => {
    const { glue, module, memory, index, stack } = event.data || {};
    const here = new URL("./", self.location.href).href;
    const script = new URL(String(glue), self.location.href);
    if (script.origin !== self.location.origin || !script.href.startsWith(here)
      || !/^(?:threads\/)?solidcraft-web(?:-[0-9a-f]+)?\.js$/.test(script.href.slice(here.length))) {
      fail(new Error("a SolidCraft thread was sent a file that isn't the app's"));
      return;
    }
    let bindings;
    try {
      bindings = await import(script.href);
      await bindings.default({ module_or_path: module, memory, thread_stack_size: stack });
    } catch (error) {
      fail(error);
      return;
    }
    try {
      bindings.solidcraft_thread_run(index);
    } catch (error) {
      try { bindings.solidcraft_thread_failed(index); } catch (_) { /* the pool stops counting on it anyway */ }
      fail(error);
    }
  },
  { once: true },
);
