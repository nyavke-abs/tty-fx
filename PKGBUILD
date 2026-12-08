pkgname=tty-fx
pkgver=0.1.0
pkgrel=1
pkgdesc="Terminal ASCII player for video, GIFs, scenes, audio visualizer, clock, text effects, and karaoke lyrics"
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
sha256sums=('fdf7d7ec5baa1ccb71fbfd0b29e2c1fe2de21273b772d0c3ee71c0c11d60cad2')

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

package() {
    cd "$pkgname-$pkgver"
    install -Dm755 "target/release/$pkgname" "$pkgdir/usr/bin/$pkgname"
    install -Dm644 "man/tty-fx.1" "$pkgdir/usr/share/man/man1/tty-fx.1"
    install -Dm644 "man/ru/tty-fx.1" "$pkgdir/usr/share/man/ru/man1/tty-fx.1"
    install -Dm644 "LICENSE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
}
