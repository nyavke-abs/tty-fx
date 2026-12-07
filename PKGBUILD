pkgname=tty-fx
pkgver=0.1.0
pkgrel=1
pkgdesc="Terminal ASCII player for video, GIFs, images, built-in scenes, and synced karaoke lyrics"
arch=('x86_64' 'aarch64')
url="https://github.com/nyavke-abs/tty-fx"
license=('MIT')
depends=('gcc-libs' 'ffmpeg')
makedepends=('cargo')
source=("$pkgname-$pkgver.tar.gz::$url/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('SKIP')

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
