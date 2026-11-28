#!/usr/bin/env bash
# Lance cargo dans le conteneur de compilation. Exemple : build/cargo.sh test
set -euo pipefail
cd "$(dirname "$0")/.."
exec podman run --rm --security-opt label=disable \
  -v "$PWD":/src -w /src -v sillon-cargo:/usr/local/cargo/registry \
  sillon-build cargo "$@"
