#!/usr/bin/env bash
# Compila upgrade_modules en modo release dentro de un contenedor Ubuntu 20.04
# usando podman. El binario queda en dist/upgrade_modules.
#
# Uso: ./build.sh
#      ./build.sh --rebuild-image   # reconstruye la imagen (p. ej. para actualizar Rust)
set -euo pipefail

cd "$(dirname "$0")"

IMAGE="upgrade_modules-builder:ubuntu20.04"
# Directorio de compilacion separado del target/ del host: los artefactos del
# host estan enlazados contra otra glibc y no sirven dentro del contenedor.
TARGET_DIR="target/ubuntu20.04"

if [[ "${1:-}" == "--rebuild-image" ]]; then
    podman build --no-cache --pull -t "$IMAGE" -f Containerfile .
elif ! podman image exists "$IMAGE"; then
    podman build -t "$IMAGE" -f Containerfile .
fi

# El volumen con nombre conserva el registro de crates entre compilaciones.
podman run --rm \
    -v "$PWD":/src:Z \
    -v upgrade_modules-cargo-registry:/opt/cargo/registry \
    -e CARGO_TARGET_DIR="/src/$TARGET_DIR" \
    "$IMAGE" \
    cargo build --release --locked

mkdir -p dist
cp "$TARGET_DIR/release/upgrade_modules" dist/upgrade_modules

echo
echo "Binario listo: $PWD/dist/upgrade_modules"
