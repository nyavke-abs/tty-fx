#!/usr/bin/env sh
set -eu

PREFIX="${PREFIX:-/usr/local}"
BIN_DIR="$PREFIX/bin"
MAN_EN_DIR="$PREFIX/share/man/man1"
MAN_RU_DIR="$PREFIX/share/man/ru/man1"

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo не найден. Установи Rust: https://rustup.rs" >&2
    exit 1
fi

echo "Сборка tty-fx..."
cargo build --release

SUDO=""
if [ ! -w "$PREFIX" ]; then
    if command -v sudo >/dev/null 2>&1; then
        SUDO="sudo"
    else
        echo "Нет прав на запись в $PREFIX. Задай PREFIX=\$HOME/.local или запусти от root." >&2
        exit 1
    fi
fi

$SUDO install -Dm755 target/release/tty-fx "$BIN_DIR/tty-fx"
$SUDO install -Dm644 man/tty-fx.1 "$MAN_EN_DIR/tty-fx.1"
$SUDO install -Dm644 man/ru/tty-fx.1 "$MAN_RU_DIR/tty-fx.1"

echo "Установлено в $BIN_DIR/tty-fx"
echo "Справка: man tty-fx"
