# Scripts

`scripts/` holds development and measurement tooling. Anything shipped to users lives in the Rust crates, not here.

## Python toolchain

`scripts/pyproject.toml` and `scripts/uv.lock` pin ruff, mypy, and pytest for the Python files. Run them with [uv](https://docs.astral.sh/uv/), from the repository root:

```bash
uv run --directory scripts --locked ruff format --check .
uv run --directory scripts --locked ruff check .
uv run --directory scripts --locked --exact mypy
uv run --directory scripts --locked pytest -q
```

Pre-commit runs `uv lock --check`, ruff format, and ruff check on commit, and mypy and pytest on push. CI runs the same four commands in the repository checks job. `just fmt-check`, `just lint`, `just typecheck`, and `just test` include them.

## The Core ML converters

`convert-lossprint-coreml.py` and `convert-beat-this-coreml.py` each have an opt-in uv dependency group in `scripts/pyproject.toml`, `lossprint` and `beat-this`, locked in `scripts/uv.lock`. They carry the converters' exact pins (torch 2.15.0 and numpy 2.5.5 against torch 2.7.0 and numpy 2.2.6; the Beat This! converter documents why it needs the older stack in its header), so the groups conflict and are declared as such under `[tool.uv] conflicts`. `default-groups = ["dev"]` keeps the ML stacks out of a plain `uv sync` and out of the hooks and CI, which only install ruff, mypy, and pytest. The groups apply to Python 3.12 on Apple silicon macOS, which is where Core ML conversion runs.

```bash
uv run --directory scripts --locked --group lossprint python convert-lossprint-coreml.py [path/to/model.onnx]
uv run --directory scripts --locked --group beat-this python convert-beat-this-coreml.py
```

Both write to `crates/audio/models/` and `SHA256SUMS`. The first run downloads torch and the other packages; uv caches them. Lock-file transitive dependencies are pinned too, so a rerun uses the same versions the models were checked with.

Running a converter installs its group into `scripts/.venv`, so mypy runs with `--exact`, which removes the packages that are not in the default groups first, so it sees the `dev` environment, which has no coremltools, torch, onnx, or numpy, so those imports are untyped (`ignore_missing_imports` in `scripts/pyproject.toml`). The files keep their hyphenated names because they are run as commands and never imported.

The converters are not tested in CI: they need Xcode, a network download, and minutes of CPU, and their output is verified by the Rust tests and `crates/audio/models/SHA256SUMS`.

## What is Python and what is not

- `compute_unit_power.py` is Python because it parses `powermetrics` output and averages samples, which the old awk one-liner made hard to test. `tests/` runs it against a captured sample. The `sudo powermetrics` run itself is manual (see [manual verification](manual-verification.md)).
- `build-apple-helper.sh` and `build-readme-logos.sh` stay bash: they are short sequences of `swift`, `xcrun`, `lipo`, and `inkscape` commands with almost no logic of their own.
- `ane-watch.c` stays C: it polls IOKit registry properties every 20 ms.
