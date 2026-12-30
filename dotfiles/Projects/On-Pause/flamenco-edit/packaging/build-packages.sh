#!/usr/bin/env bash
# Build Quill's packages into dist/, or the folder in OUT.
#
#   packaging/build-packages.sh [arch|fedora|all]   (default: all)
#
# Arch uses makepkg. Fedora builds in a container (podman or docker), against that
# release's own libraries: set FEDORA_IMAGE for another one.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
out="${OUT:-$root/dist}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"
name="flamenco-edit-$version"
FEDORA_IMAGE="${FEDORA_IMAGE:-docker.io/library/fedora:latest}"
mkdir -p "$out"

arch() {
    (cd "$root/packaging/arch" && PKGDEST="$out" makepkg -f --noconfirm)
}

fedora() {
    engine="$(command -v podman || command -v docker)" || { echo "podman or docker is needed for the Fedora package" >&2; exit 1; }
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    tar -C "$root" -czf "$work/$name.tar.gz" --transform "s|^|$name/|" \
        Cargo.toml Cargo.lock README.md src data flamenco-ui/Cargo.toml flamenco-ui/src
    cp "$root/packaging/fedora/flamenco-edit.spec" "$work/"
    "$engine" run --rm --security-opt label=disable -v "$work:/work" "$FEDORA_IMAGE" bash -euc '
        dnf -y -q install rpm-build cargo gcc wayland-devel mesa-libEGL-devel libxkbcommon-devel desktop-file-utils
        # not as root, which may write files the tests expect to be read-only
        useradd -m builder
        cp /work/* /home/builder/
        su builder -c "cd && rpmbuild -bb --define \"_sourcedir /home/builder\" --define \"_rpmdir /home/builder/rpm\" flamenco-edit.spec"
        mkdir /work/rpm && cp /home/builder/rpm/*/*.rpm /work/rpm/'
    cp "$work"/rpm/*.rpm "$out/"
}

case "${1:-all}" in
    arch) arch ;;
    fedora) fedora ;;
    all) arch; fedora ;;
    *) echo "usage: $0 [arch|fedora|all]" >&2; exit 2 ;;
esac
ls -1 "$out"
