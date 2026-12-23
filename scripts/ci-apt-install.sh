#!/usr/bin/env bash
# Installs apt packages on a GitHub Actions Linux runner.
#
# usage: scripts/ci-apt-install.sh PACKAGE...
#
# A stalled mirror can hang one download for minutes, so this drops a connection
# that stalls for 20 s and retries. Give the step a timeout-minutes as well.
set -euo pipefail

if [[ $# -eq 0 ]]; then
    echo "usage: scripts/ci-apt-install.sh PACKAGE..." >&2
    exit 2
fi

echo 'Acquire::http::Timeout "20"; Acquire::https::Timeout "20"; Acquire::Retries "5";' |
    sudo tee /etc/apt/apt.conf.d/80-ci-retries >/dev/null
sudo apt-get update
sudo apt-get install -y --no-install-recommends "$@"
