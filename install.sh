#!/usr/bin/env sh
set -eu

PREFIX="${PREFIX:-/usr/local}"
BIN_DIR="$PREFIX/bin"
MAN_DIR="$PREFIX/share/man/man1"

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo not found. Install Rust: https://rustup.rs" >&2
    exit 1
fi

echo "Building tty-fx..."
cargo build --release

SUDO=""
if [ ! -w "$PREFIX" ]; then
    if command -v sudo >/dev/null 2>&1; then
        SUDO="sudo"
    else
        echo "No write permission for $PREFIX. Set PREFIX=\$HOME/.local or run as root." >&2
        exit 1
    fi
fi

$SUDO install -Dm755 target/release/tty-fx "$BIN_DIR/tty-fx"
$SUDO install -Dm644 man/tty-fx.1 "$MAN_DIR/tty-fx.1"

echo "Installed to $BIN_DIR/tty-fx"
echo "Manual: man tty-fx"
