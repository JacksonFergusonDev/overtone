from __future__ import annotations

import re
import subprocess
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

import pytest

import check_actions_caches as checker

NOW = datetime(2026, 6, 15, 12, 0, tzinfo=UTC)
WORKFLOWS = Path(__file__).resolve().parents[2] / ".github" / "workflows"


def stamp(age: timedelta) -> str:
    return (NOW - age).strftime("%Y-%m-%dT%H:%M:%SZ")


def cache(
    key: str, size_gb: float = 1.0, ref: str = "refs/heads/main"
) -> dict[str, Any]:
    return {
        "key": key,
        "ref": ref,
        "size_in_bytes": int(size_gb * checker.GB),
        "created_at": stamp(timedelta(days=1)),
    }


def all_caches(*missing: str) -> list[dict[str, Any]]:
    return [
        cache(f"{t.prefix}0000aaaa-1111bbbb")
        for t in checker.TARGETS
        if t.name not in missing
    ]


def run(
    run_id: int,
    event: str = "push",
    status: str = "completed",
    actor: str = "someone",
    age: timedelta = timedelta(days=1),
) -> dict[str, Any]:
    return {
        "id": run_id,
        "event": event,
        "status": status,
        "actor": {"login": actor},
        "created_at": stamp(age),
    }


def job(
    name: str,
    age: timedelta = timedelta(days=1),
    conclusion: str | None = "success",
) -> dict[str, Any]:
    return {
        "name": name,
        "conclusion": conclusion,
        "started_at": stamp(age),
        "completed_at": stamp(age - timedelta(minutes=30)),
    }


class Api:
    def __init__(
        self,
        caches: list[dict[str, Any]],
        runs: dict[str, list[dict[str, Any]]] | None = None,
        jobs: dict[int, list[dict[str, Any]]] | None = None,
    ) -> None:
        self.caches = caches
        self.runs = runs or {}
        self.jobs = jobs or {}
        self.paths: list[str] = []

    def __call__(self, path: str) -> list[dict[str, Any]]:
        self.paths.append(path)
        if path.startswith("actions/caches"):
            return [{"actions_caches": self.caches}]
        if match := re.match(r"actions/workflows/([^/]+)/runs", path):
            return [{"workflow_runs": self.runs.get(match[1], [])}]
        match = re.match(r"actions/runs/(\d+)/jobs", path)
        assert match, path
        return [{"jobs": self.jobs.get(int(match[1]), [])}]


def check(api: Api, threshold: float = 8.0) -> checker.Report:
    return checker.check(api, "main", threshold, NOW)


def test_every_cache_present_passes_without_looking_at_runs() -> None:
    api = Api(all_caches())

    report = check(api)

    assert report.errors == []
    assert report.warnings == []
    assert api.paths == ["actions/caches?per_page=100"]


@pytest.mark.parametrize("target", checker.TARGETS, ids=lambda t: t.name)
def test_missing_cache_fails_when_its_job_passed_recently(
    target: checker.Target,
) -> None:
    called = target.job if target.name == "Android" else f"Caller / {target.job}"
    api = Api(
        all_caches(target.name),
        runs={target.workflow: [run(1)]},
        jobs={1: [job(called)]},
    )

    report = check(api)

    assert len(report.errors) == 1
    assert f"No {target.name} cache" in report.errors[0]
    assert f"gh workflow run {target.workflow} --ref main" in report.errors[0]
    assert "**Failed.**" in report.summary


def test_cache_saved_only_by_a_pull_request_is_still_missing() -> None:
    android = checker.TARGETS[-1]
    api = Api(
        [
            *all_caches("Android"),
            cache(f"{android.prefix}0000aaaa-1111bbbb", ref="refs/pull/1/merge"),
        ],
        runs={"android.yml": [run(1)]},
        jobs={1: [job(android.job)]},
    )

    assert len(check(api).errors) == 1


@pytest.mark.parametrize(
    "found",
    [
        job("Android APK (aarch64 debug)", age=timedelta(days=8)),
        job("Android APK (aarch64 debug)", conclusion="failure"),
        job("Android APK (aarch64 debug)", conclusion="skipped"),
        job("Publish Android prerelease"),
        # Finished after the caches were listed, so its cache may not be listed.
        job("Android APK (aarch64 debug)", age=timedelta(minutes=10)),
    ],
    ids=["expired", "failed", "skipped", "other job", "just finished"],
)
def test_missing_cache_is_only_a_warning_when_not_expected(
    found: dict[str, Any],
) -> None:
    api = Api(all_caches("Android"), runs={"android.yml": [run(1)]}, jobs={1: [found]})

    report = check(api)

    assert report.errors == []
    assert len(report.warnings) == 1


def test_pull_request_runs_do_not_make_a_cache_expected() -> None:
    api = Api(
        all_caches("Android"),
        runs={"android.yml": [run(1, event="pull_request")]},
        jobs={1: [job("Android APK (aarch64 debug)")]},
    )

    assert check(api).errors == []


def test_an_earlier_success_counts_when_the_newest_run_failed() -> None:
    name = "Android APK (aarch64 debug)"
    api = Api(
        all_caches("Android"),
        runs={"android.yml": [run(2), run(1)]},
        jobs={
            2: [job(name, conclusion="failure")],
            1: [job(name, age=timedelta(days=3))],
        },
    )

    assert len(check(api).errors) == 1


def test_usage_over_the_threshold_fails() -> None:
    api = Api([*all_caches(), cache("other", size_gb=3.5, ref="refs/pull/1/merge")])

    report = check(api)

    assert len(report.errors) == 1
    assert "8.50 GB" in report.errors[0]


def test_usage_at_the_threshold_passes() -> None:
    api = Api([*all_caches(), cache("other", size_gb=3.0)])

    assert check(api).errors == []


@pytest.mark.parametrize("status", ["queued", "in_progress"])
def test_usage_over_the_threshold_waits_for_running_builds(status: str) -> None:
    api = Api(
        [*all_caches(), cache("other", size_gb=6.0)],
        runs={"ci.yml": [run(1, status=status)]},
    )

    report = check(api)

    assert report.errors == []
    assert "have not finished" in report.warnings[0]


def repair(api: Api) -> tuple[checker.Report, list[tuple[str, tuple[str, ...]]]]:
    started: list[tuple[str, tuple[str, ...]]] = []
    report = checker.check(
        api,
        "main",
        9.5,
        NOW,
        lambda workflow, inputs: started.append((workflow, inputs)),
    )
    return report, started


def missing(*names: str, runs: list[dict[str, Any]] | None = None) -> Api:
    targets = [t for t in checker.TARGETS if t.name in names]
    return Api(
        all_caches(*names),
        runs={t.workflow: [run(1), *(runs or [])] for t in targets},
        jobs={1: [job(t.job) for t in targets]},
    )


def test_repair_starts_each_workflow_once() -> None:
    report, started = repair(missing("Linux x64", "Linux arm64", "Android"))

    assert started == [("ci.yml", ()), ("android.yml", ("publish=false",))]
    # Repairing doesn't hide the failure that sends the alert.
    assert len(report.errors) == 3
    assert all("Started" in error for error in report.errors)


def test_repair_leaves_present_caches_alone() -> None:
    assert repair(Api(all_caches()))[1] == []


@pytest.mark.parametrize(
    "earlier",
    [
        run(2, status="in_progress"),
        run(2, event="workflow_dispatch", actor=checker.REPAIR_ACTOR),
    ],
    ids=["already running", "rebuilt recently"],
)
def test_repair_does_not_start_again(earlier: dict[str, Any]) -> None:
    report, started = repair(missing("Linux x64", runs=[earlier]))

    assert started == []
    assert "Not rebuilding" in report.errors[0]


@pytest.mark.parametrize(
    "earlier",
    [
        run(2, event="workflow_dispatch"),
        run(
            2,
            event="workflow_dispatch",
            actor=checker.REPAIR_ACTOR,
            age=timedelta(days=4),
        ),
    ],
    ids=["started by a person", "old repair"],
)
def test_other_dispatched_runs_do_not_block_a_repair(earlier: dict[str, Any]) -> None:
    assert len(repair(missing("Linux x64", runs=[earlier]))[1]) == 1


def test_a_failed_start_is_reported() -> None:
    def fail(workflow: str, inputs: tuple[str, ...]) -> None:
        raise subprocess.CalledProcessError(1, "gh")

    report = checker.check(missing("Linux x64"), "main", 9.5, NOW, fail)

    assert "failed" in report.errors[0]


def test_targets_match_the_workflows() -> None:
    """A renamed job or target would otherwise never be expected again."""
    ci = (WORKFLOWS / "ci.yml").read_text(encoding="utf-8")
    native = (WORKFLOWS / "native.yml").read_text(encoding="utf-8")
    android = (WORKFLOWS / "android.yml").read_text(encoding="utf-8")
    built = set(re.findall(r'"platform": "([^"]+)".*?"target": "([^"]+)"', ci))

    assert built == {
        (t.name, t.prefix.removeprefix("v0-rust-").split("-native-")[0])
        for t in checker.TARGETS
        if t.workflow == "ci.yml"
    }
    assert re.search(r"^jobs:\n  native:\n    name: Rust and desktop / ", native, re.M)
    assert re.search(
        r"^  android:\n    name: Android APK \(aarch64 debug\)$", android, re.M
    )
    assert "key: aarch64-linux-android" in android
    # A repair dispatches with these, which GitHub rejects if undeclared.
    for target in checker.TARGETS:
        workflow = (WORKFLOWS / target.workflow).read_text(encoding="utf-8")
        for value in target.inputs:
            assert f"      {value.split('=')[0]}:\n" in workflow
