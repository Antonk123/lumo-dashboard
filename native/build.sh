#!/bin/sh
# Usage: sh native/build.sh [--release | --web-only] (Rust, wasm32 target, wasm-bindgen-cli)
set -eu
case "${CARGO_TARGET_DIR:-}" in
  ""|/*) ;;
  *) CARGO_TARGET_DIR="$PWD/$CARGO_TARGET_DIR" ;;
esac
cd "$(dirname "$0")"
: "${CARGO_TARGET_DIR:=$PWD/target}"
export CARGO_TARGET_DIR
export LUMO_DIST="$PWD/web"
cargo build --locked --profile wasm -p lumo-ui --target wasm32-unknown-unknown --features hydrate
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
hash_file() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -c1-16
}
wasm="$CARGO_TARGET_DIR/wasm32-unknown-unknown/wasm/lumo_ui.wasm"
bundle="lumo-$(hash_file "$wasm")-$(hash_file build.sh)"
wasm-bindgen "$wasm" --target web --remove-name-section --remove-producers-section --out-dir "$stage" --out-name "$bundle" --no-typescript
printf '\nawait __wbg_init();\n' >>"$stage/$bundle.js"
for sheet in style groups discover studio attention deck insights settings; do
    cat "../src/$sheet.css" >>"$stage/site.css"
    printf '\n' >>"$stage/site.css"
done
style="style-$(hash_file "$stage/site.css")"
mkdir -p web/assets
rm -f web/assets/lumo-*.js web/assets/lumo-*_bg.wasm web/assets/style-*.css
cp -R ../public/. web/
rm -f web/logo-*.svg
for catalog in ui/logos/catalog.txt ui/logos/local/catalog.txt; do
    [ -f "$catalog" ] || continue
    while IFS='|' read -r slug rest || [ -n "$slug" ]; do
        [ -n "$slug" ] || continue
        cp "${catalog%/*}/$slug.svg" "web/logo-$slug.svg"
    done < "$catalog"
done
cp "$stage/$bundle.js" "$stage/${bundle}_bg.wasm" web/assets/
cp "$stage/site.css" "web/assets/$style.css"
sed -e "s/@bundle@/$bundle/g" -e "s/@style@/$style/g" index.html >web/index.html
if [ "${1:-}" = --web-only ]; then
    exit 0
fi
cargo build --locked -p lumo-server "$@"
