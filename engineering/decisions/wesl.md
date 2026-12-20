# WESL for shared shader code

**Status:** spiked on a branch, measured on an M3 Mac. Verdict: don't adopt now. The proof (the transition shader built with WESL) is in one commit that is not meant to be merged.

## Question

The visualizers' WGSL is joined by `shader!` (`gpu.rs`), which is `concat!(include_str!(...))` of files per shader, and the rig composes more at run time (`format!("{RIG} {source} {PLACE}")` in `rig.rs`). [WESL](https://wesl-lang.dev) 0.6.0 (`wesl` crate, MIT or Apache-2.0, October 2026, MSRV 1.97.1, the repo pins 1.100.1) adds `import`, tree shaking, and conditional compilation on top of WGSL and writes plain WGSL. Would it cut duplication or make the shaders easier to work on?

## What was checked

- **wgpu 31:** `wesl` has no dependency on wgpu or naga. It produces a WGSL string, so wgpu 31 and naga 31 see ordinary WGSL and nothing about their versions matters.
- **One piece ported:** `shaders/wesl/transition.wesl` is `screen.wgsl` and `transition.wgsl` joined, with the local `TAU` and `hash` removed and `import package::math::{TAU, hash12 as hash};` in their place, and `shaders/wesl/math.wesl` holding `TAU` and `hash12`. `build.rs` compiles it with `wesl::Compiler` and writes `$OUT_DIR/transition.wgsl`, which `transition.rs` includes.
- **It compiles through naga for Metal and draws the same:** `the_shaders_are_valid` and `the_pipelines_build` pass, naga writes MSL and HLSL for it, and the transition golden sheet (nine transitions, three moments each, from [golden images](golden-images.md)) is bit for bit identical to the one drawn from the joined files (PSNR infinite, 0 values changed).

## Measurements

Apple M3 (8 cores), debug build (dependencies are optimized), quiet machine (load average about 2). Medians, with the range or the 10th to 90th percentile in brackets.

| What | Joined files | WESL |
| --- | --- | --- |
| Shader text handed to naga | 20,297 B, 519 lines | 15,595 B, 425 lines (comments and unused declarations dropped) |
| naga parse (200 runs) | 1.09 ms (1.02 to 1.10) | 1.01 ms (0.95 to 1.02) |
| naga validate | 0.20 ms | 0.19 ms |
| naga MSL | 0.41 ms | 0.40 ms |
| naga HLSL | 0.90 ms | 0.86 ms |
| MSL and HLSL size | 38.8 KB and 33.2 KB | 37.6 KB and 32.3 KB |
| Metal: module and 7 render pipelines, source new to Metal's cache (6 processes of 10 rounds) | 390 ms (389 to 391) | 389 ms (388 to 390) |
| Metal: the same again, cached | 3.4 ms (3.3 to 3.5) | 3.3 ms (3.2 to 3.4) |
| New crates in `Cargo.lock` | | 19 (`wesl`, `wesl-core`, `wesl-macros`, `wgsl-parse`, `wgsl-types`, `logos` three, `lexical` seven, `annotate-snippets`, `lalrpop-util`, and others) |
| Clean `cargo build -p overtone-visualizer --lib` (3 runs each, alternating) | 32.0 s wall (31.5 to 32.0), 190 s CPU | 58.8 s wall (57.5 to 59.6), 354 s CPU |
| Unit time of the 19 new crates in that build | | 67 s (65 to 68) |
| `build.rs` run | | 0.2 s for one shader |

Run time is no different, since WESL is gone by then. The cost is in the build: 27 s more wall time on a clean build of the library alone. That build compiles 47 more units than without WESL, some of which (such as `regex`) the whole app already builds, so the app's own clean build would grow by less. That was not measured.

A new shader is one whose hashing functions differ from anything Metal has seen (a constant in the hash was changed for each round); the one pipeline that doesn't hash stays cached in both columns.

## Does it reduce duplication?

Not much. The same small helpers are defined in a few files (a grep over the 4,458 lines of WGSL):

| Helper | Files |
| --- | --- |
| `TAU` | `rig.wgsl`, `transition.wgsl`, and the `common.wgsl` of Ink, Particles, and Black Hole |
| `on_sphere`, `hash1` | `rig.wgsl`, Particles' `common.wgsl`, Black Hole's `dots.wgsl` |
| `bell`, `noise3`, `modulo` | `rig.wgsl`, Black Hole |
| `hash` (the same Hoskins hash) | `transition.wgsl`, Fractal's `rings.wgsl` |

That is roughly 60 lines in all, under 2% of the shaders, and some of it differs on purpose (`hash1` is two different functions). The `rig*.wgsl` files do not repeat each other. WESL would give those helpers a home and make each file say what it needs, but the saving is small.

## Costs and problems

- **Runtime composition doesn't fit.** The rig and every visualizer join a scene's source with the rig's at run time, with the scene's own bindings in groups 1 to 3. WESL does imports at build time or through its run-time compiler. The build-time path can't take a string made at run time, and the run-time path puts the compiler, 19 crates, and a parse of every shader into the app. Only shaders that are fixed text, such as the transitions, could move without redesigning the rig.
- **Hot reload:** a shader built by `build.rs` isn't joined by `shader!`, so it isn't reloaded by the hot reload feature without running the WESL compiler in the example too.
- **Mangled names.** Imports are renamed in the output. The default escape mangler gives `_1math_hash12`; the hash mangler (used here) gives `hash12_15890387797554541551`. Any naga error or GPU capture shows those names, and comments don't survive.
- **Windows and FXC.** WESL itself only writes WGSL, so the FXC risk is in the names it makes and in naga's HLSL for them. naga's HLSL for the ported shader has no `__` and no names that start with an underscore other than naga's own temporaries (`_e12`), which the baseline has too (145 against 143 distinct). The escape mangler's names start with an underscore, which is why the hash mangler was chosen. **FXC and DXC were not run:** there is no Windows or D3D compiler on this Mac, so whether the HLSL compiles there is unverified.

## Verdict

Reject for now. WESL works and costs nothing at run time, but the saving is small, the runtime-composed rig can't use it without a redesign, and it adds 19 crates and about 27 s to a clean build of the library. Revisit if the shaders grow a real shared library (a common noise, color, or camera module used by many) or if wgpu or naga starts to take WESL directly. The cheaper steps if the duplicates bother you: move `TAU`, `hash1`, `on_sphere`, `bell`, and `hash12` into `rig.wgsl` or one `shaders/math.wgsl` that `shader!` joins, which needs no new dependency.
