# Maintainer: nyavke-abs <nyavke-abs@users.noreply.github.com>
pkgname=tty-fx
pkgver=0.2.0
pkgrel=1
pkgdesc="Terminal ASCII/Braille player for video, GIFs, scenes, audio, clock, and lyrics"
arch=('x86_64' 'aarch64')
url="https://github.com/nyavke-abs/tty-fx"
license=('MIT')
depends=('gcc-libs' 'glibc')
makedepends=('cargo' 'cmake')
optdepends=(
    'ffmpeg: video playback (mp4, webm, mkv)'
    'pipewire: system audio capture for audio mode (pw-record)'
    'libpulse: PulseAudio capture fallback for audio mode (parec)'
    'fontconfig: automatic system TrueType font lookup'
)
options=('!lto')
source=("$pkgname-$pkgver.tar.gz::$url/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('ce6e47ee92661b3fa37f007d002476eec3f633551d590b0378ea0de19f80522d')

prepare() {
    cd "$pkgname-$pkgver"
    export RUSTUP_TOOLCHAIN=stable
    cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')"
}

build() {
    cd "$pkgname-$pkgver"
    export RUSTUP_TOOLCHAIN=stable
    export CARGO_TARGET_DIR=target
    cargo build --frozen --release
}

check() {
    cd "$pkgname-$pkgver"
    export RUSTUP_TOOLCHAIN=stable
    cargo test --frozen
}

package() {
    cd "$pkgname-$pkgver"
    install -Dm755 "target/release/$pkgname" "$pkgdir/usr/bin/$pkgname"
    install -Dm644 "man/tty-fx.1" "$pkgdir/usr/share/man/man1/tty-fx.1"
    install -Dm644 "LICENSE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
}
