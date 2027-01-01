"""The setup scripts source setup-common.sh, which has to work from any folder."""

from __future__ import annotations

import subprocess
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1]


@pytest.mark.parametrize("script", ["setup-dev.sh", "setup-linux.sh"])
def test_help_from_another_folder_describes_the_script(
    tmp_path: Path, script: str
) -> None:
    result = subprocess.run(
        ["bash", str(SCRIPTS / script), "--help"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        check=False,
    )
    assert result.returncode == 0, result.stdout + result.stderr
    assert result.stdout.startswith("Set up a fresh checkout for development on ")
    assert f"scripts/{script} [options]" in result.stdout
