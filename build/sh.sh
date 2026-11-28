#!/usr/bin/env bash
# Commande libre dans le conteneur de compilation (sources de bibliothèques comprises).
cd "$(dirname "$0")/.."
exec podman run --rm --security-opt label=disable -v "$PWD":/src -w /src -v sillon-cargo:/usr/local/cargo/registry sillon-build bash -c "$1"
