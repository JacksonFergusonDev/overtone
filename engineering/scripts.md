# Scripts

`scripts/` holds development and measurement tooling. Anything shipped to users lives in the Rust crates, not here.

## Python toolchain

`scripts/pyproject.toml` and `scripts/uv.lock` pin ruff, mypy, and pytest for the Python files. Run them with [uv](https://docs.astral.sh/uv/), from the repository root:

```bash
uv run --directory scripts --locked ruff format --check .
uv run --directory scripts --locked ruff check .
uv run --directory scripts --locked mypy
uv run --directory scripts --locked pytest -q
```

Pre-commit runs `uv lock --check`, ruff format, and ruff check on commit, and mypy and pytest on push. CI runs the same four commands in the repository checks job. `just fmt-check`, `just lint`, `just typecheck`, and `just test` include them.

## The Core ML converters

`convert-lossprint-coreml.py` and `convert-beat-this-coreml.py` have conflicting pins (torch 2.15.0 and numpy 2.5.5 against torch 2.7.0 and numpy 2.2.6; the Beat This! converter documents why it needs the older stack in its header). One `uv.lock` resolution cannot satisfy both, and the shipped models are only reproducible with the exact pins. So each converter stays a self-contained [PEP 723](https://peps.python.org/pep-0723/) script that `uv run --script` resolves into its own environment, and neither is in `scripts/uv.lock`. They still get ruff and mypy: the tool environment never installs coremltools, torch, onnx, or numpy, so mypy treats those imports as untyped (`ignore_missing_imports` in `scripts/pyproject.toml`). The files keep their hyphenated names because they are run as commands and never imported.

The converters are not tested in CI: they need Xcode, a network download, and minutes of CPU, and their output is verified by the Rust tests and `crates/audio/models/SHA256SUMS`.

## What is Python and what is not

- `compute_unit_power.py` is Python because it parses `powermetrics` output and averages samples, which the old awk one-liner made hard to test. `tests/` runs it against a captured sample. The `sudo powermetrics` run itself is manual (see [manual verification](manual-verification.md)).
- `build-apple-helper.sh` and `build-readme-logos.sh` stay bash: they are short sequences of `swift`, `xcrun`, `lipo`, and `inkscape` commands with almost no logic of their own.
- `ane-watch.c` stays C: it polls IOKit registry properties every 20 ms.
