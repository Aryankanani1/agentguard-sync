#!/usr/bin/env bash
# T2.7 (FR-B10): measure the rebase-vs-full output token ratio with a real model (default Claude
# Haiku 4.5) under a hard budget cap (NFR-COST-02; default $2.00, illustrative prices). Needs
# ANTHROPIC_API_KEY, from the environment or from ./.env (git-ignored); the key is never printed.
# No server needed. Output: results/calibration/. Usage: bench/calibrate.sh [calibrate flags]
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ -z "${ANTHROPIC_API_KEY:-}" && -f .env ]]; then
  set -a
  # shellcheck disable=SC1091
  . ./.env
  set +a
fi
if [[ -z "${ANTHROPIC_API_KEY:-}" ]]; then
  echo "calibrate: set ANTHROPIC_API_KEY, or put ANTHROPIC_API_KEY=... in .env (git-ignored)" >&2
  exit 1
fi
mvn -q -f agents/pom.xml package -DskipTests
java -jar agents/target/agentguard-agents.jar calibrate "$@"
