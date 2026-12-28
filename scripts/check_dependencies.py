"""Check every shipped dependency graph separately, including dev dependencies."""

import subprocess
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def check(root: Path) -> None:
    targets = tomllib.loads((root / "deny.toml").read_text())["graph"]["targets"]
    if not targets:
        raise ValueError("No dependency targets configured")
    for target in targets:
        print(f"Checking dependencies for {target}", flush=True)
        subprocess.run(
            ["cargo", "deny", "--locked", "--target", target, "check"],
            cwd=root,
            check=True,
        )


if __name__ == "__main__":
    check(ROOT)
