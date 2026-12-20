# Shader hot reload in the visualizer examples

**Status:** spiked and working in `capture`, built but not run in the `particles` window, on a branch. Development only: nothing in it reaches the app.

## Decision

Add a `hot-reload` feature to `overtone-visualizer` that rebuilds a scene from the `.wgsl` files on disk when one changes. Run an example with it:

```sh
cargo run -p overtone-visualizer --features hot-reload --example capture -- <track> --at 5 --watch
cargo run -p overtone-visualizer --features hot-reload --example particles -- <track>
```

The app never turns the feature on, so a shipped build has no watcher, no `notify`, and no extra comments in its shaders.

## How it works

- **`shader!`** (`gpu.rs`) joins each shader's files with `concat!(include_str!(...))`, so the text is a constant and nothing says where it came from. With the feature, the macro puts a `//@wgsl <caller file> <relative path>` comment before each file. WGSL ignores it, and the constants stay constants, so none of the roughly 45 shader definitions had to change.
- **`gpu::module`**, the one place that compiles a module, calls `reload::apply`, which reads every marked file from disk again, but only once `reload::watch()` has been called. Nothing is cached, so the next build of a scene gets the new text.
- **`reload::watch`** uses [`notify`](https://crates.io/crates/notify) 9.0.0 (CC0-1.0, November 2026, MSRV 1.91) on `crates/visualizer/src`, keeps `.wgsl` events, and groups saves that land within 40 ms.
- **A bad edit** doesn't end the process. `Choice::try_open` (`examples/shared`) builds the scene inside a validation error scope and returns the error, so the example prints it and keeps the last good picture. `reload::explain` also prints naga's own message with the line and a caret, because wgpu's error only says the shader failed.

## Measurements

Apple M3, debug build, quiet machine (load average about 2), an Oscilloscope sheet at 320 x 200. Each timing is the median of 12 edits (range in brackets).

| What | Result |
| --- | --- |
| File saved to the change seen | 58 ms (54 to 75), of which 40 ms is the grouping delay. |
| File saved to the new sheet, an edit that changes a number | 0.42 s (0.41 to 0.53), twice over. This is `capture` decoding and warming up the audio again plus about 0.24 s building the shaders. |
| The same, an edit to a comment only | 0.33 s (0.32 to 0.34), with about 0.15 s building the shaders, since Metal already has the compiled result. |
| A shader with a typo | Reported in 0.2 s with `Validation Error ... label = 'grade'` and naga's message, the sheet stayed byte for byte the same, no crash. |
| Fixing the typo | Back to a sheet identical to the original, byte for byte. |
| A visible edit (heavier vignette) | Changed the sheet. |

On a machine at load average near 200 the same loop took 3 to 9 s.

## Verdict: adopt

It is about 130 lines, behind a feature, and it works. `capture --watch` answers in under half a second on a quiet machine, so it needs no caching of its own. Before merging:

- Run the `particles` window and check a reload while a track plays (see [manual verification](../manual-verification.md#shader-hot-reload)). That window was built and not run.
- The substitution is by marker comment, so it reloads the files `shader!` joins and nothing else: a Rust-side change such as a new uniform field still needs a rebuild, and a shader built from another language at build time would need that compiler at run time.

## Why not the alternatives

- **Turning the `const` sources into functions** that read files in a dev build touches every visualizer. The marker comment touches one macro and one function.
- **`wgpu`'s own shader-reload support:** there is none in wgpu itself.
- **Reloading in the app:** the feature is off in the app on purpose. A watcher in a shipped build is a cost with no user.
