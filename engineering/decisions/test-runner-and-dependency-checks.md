# Test runner and dependency checks

Decided December 18, 2026. The Rust tests run under cargo-nextest, and CI and the pre-push hook run cargo-deny on the dependency tree.

## cargo-nextest

`just test`, the pre-push hook, and the native CI job run `cargo nextest run --locked --workspace`. nextest skips doctests, so each of them follows with `cargo test --locked --workspace --doc`.

- **Why.** Every test runs in its own process, so global state such as the bundled SQLCipher and Core ML model handles can't leak between tests. A test that hangs is stopped instead of stalling the run (`slow-timeout` in `.config/nextest.toml`), and the `ci` profile retries a failure twice and reports a test that passed on retry as flaky, so slow shared runners stop failing a build on timing alone without hiding the flake.
- **First run.** On this Mac, 1,392 tests passed and 10 were skipped in 186 seconds, with the three Core ML parity tests taking 66 to 159 seconds each while the rest ran beside them. The TypeScript bindings under `app/src/bindings/` came out unchanged. We haven't compared wall-clock time with `cargo test` on the same tree.
- **Run one test crate.** `cargo nextest run --locked -p overtone-sync-serato`. Add `--profile ci` to see the retry behavior.

## cargo-deny

`deny.toml` enforces three things:

- **Licenses.** Every dependency must carry a license compatible with GPL-3.0-only. The allowlist holds the permissive licenses the tree uses today, plus MPL-2.0 (symphonia). A new license fails the check until someone reads it and adds it.
- **Advisories.** A RustSec advisory against a locked crate fails the check. Yanked crates only warn.
- **Sources.** Crates come from crates.io only; a git or alternate-registry dependency fails.

The check runs against the six targets the app ships for, so a platform-specific dependency can't slip past a check on one machine. The pre-push hook runs the offline part (`licenses bans sources`) when `Cargo.toml`, `Cargo.lock` or `deny.toml` changes. CI and `just deny` also check advisories, which need the network to fetch the advisory database.

The headless-crate ALSA check in `ci.yml` stays a `cargo tree` grep. cargo-deny can ban a crate, but not for one feature combination of one package.
