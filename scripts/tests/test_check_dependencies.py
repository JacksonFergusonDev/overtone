import subprocess
from pathlib import Path
from unittest.mock import patch

import pytest

import check_dependencies


def test_checks_every_platform_and_propagates_failures(tmp_path: Path) -> None:
    (tmp_path / "deny.toml").write_text('[graph]\ntargets = ["a", "b"]\n')
    with patch("check_dependencies.subprocess.run") as run:
        run.side_effect = [None, subprocess.CalledProcessError(1, "cargo")]
        with pytest.raises(subprocess.CalledProcessError):
            check_dependencies.check(tmp_path)
        assert [call.args[0] for call in run.call_args_list] == [
            ["cargo", "deny", "--locked", "--target", target, "check"]
            for target in ("a", "b")
        ]
        assert all(call.kwargs["check"] for call in run.call_args_list)
