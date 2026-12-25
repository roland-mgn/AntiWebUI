#!/bin/sh
# Makes a page out of an example, in target/web/<example>:
#
#   src/anti-webui/examples/web_chat/build.sh [<example> [<package>]] [cargo's options...]
#
# It needs the `wasm32-unknown-unknown` target of rustup and `wasm-bindgen` of the version in
# Cargo.lock (`cargo install wasm-bindgen-cli --version ...`), and uses `wasm-opt` of Binaryen if
# there is one. The fonts are Fontsource's packages on npm; each is fetched once. Then serve the
# directory: `python3 -m http.server -d target/web/web_chat`.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
example=web_chat
package=anti-webui
case "${1:-}" in "" | -*) ;; *) example=$1; shift ;; esac
case "${1:-}" in "" | -*) ;; *) package=$1; shift ;; esac
target=${CARGO_TARGET_DIR:-$root/target}
out=$target/web/$example

cd "$root"
cargo build --release --target wasm32-unknown-unknown -p "$package" --example "$example" "$@"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-name app --out-dir "$out" \
    "$target/wasm32-unknown-unknown/release/examples/$example.wasm"
if command -v wasm-opt >/dev/null; then
    # Only what every browser with WebGL 2 or WebGPU has; `--all-features` makes a file that none
    # of them load.
    wasm-opt -O3 --enable-bulk-memory --enable-bulk-memory-opt --enable-nontrapping-float-to-int \
        --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue \
        --enable-call-indirect-overlong "$out/app_bg.wasm" -o "$out/app_bg.opt.wasm"
    mv "$out/app_bg.opt.wasm" "$out/app_bg.wasm"
fi
cp "$here/index.html" "$out/index.html"

font() {
    fonts=$target/web/fonts/$1
    if [ ! -d "$fonts" ]; then
        mkdir -p "$fonts.part"
        curl -fsSL "https://registry.npmjs.org/$2" | tar -xzf - -C "$fonts.part" --strip-components=1
        mv "$fonts.part" "$fonts"
    fi
    mkdir -p "$out/fonts"
    cp -r "$fonts" "$out/fonts/"
}
font noto-sans-jp @fontsource-variable/noto-sans-jp/-/noto-sans-jp-5.3.2.tgz
font noto-sans-mono @fontsource-variable/noto-sans-mono/-/noto-sans-mono-5.3.1.tgz
# Emoji as COLR version 0, which can be drawn; Noto Color Emoji on the web is version 1.
font twemoji twemoji-colr-font/-/twemoji-colr-font-15.0.3.tgz

echo "$out"
