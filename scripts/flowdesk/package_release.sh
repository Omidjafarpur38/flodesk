#!/usr/bin/env bash
# Runs only in the protected release environment. Inputs: in/ (CI artifacts), $TAG, $PUBLIC_PEM, and exactly
# the private key for the tag's channel in RELEASE_ED25519_PRIVATE_KEY_PEM_FLODESK_STABLE / _BETA.
# Optional: $FLODESK_RELEASE_BIN, $SOURCE_REPO (default Omidjafarpur38/flodesk). Never echo key material.
set -euo pipefail
: "${TAG:?}" "${PUBLIC_PEM:?}"
VER="${TAG#v}"
CHANNEL=stable; [[ "$VER" == *-beta.* ]] && CHANNEL=beta
UP=$(echo "$CHANNEL" | tr a-z A-Z)
KEYVAR="RELEASE_ED25519_PRIVATE_KEY_PEM_FLODESK_${UP}"
[[ -n "${!KEYVAR:-}" ]] || { echo "missing $KEYVAR" >&2; exit 1; }
BIN="${FLODESK_RELEASE_BIN:-libs/flowdesk_update/target/release/flodesk-release}"
REPO="${SOURCE_REPO:-Omidjafarpur38/flodesk}"
BASE=https://poshakerp.top/downloads/
mkdir -p out

# The packer exe is ONE binary: a name ending in install.exe makes it install, any other name runs portable
# (libs/portable/src/main.rs). So the two published names are fixed here and must stay unambiguous.
mapfile -t FOUND < <(find in -type f -name "rustdesk-${VER}-x86_64.exe")
[[ ${#FOUND[@]} -eq 1 ]] || { echo "expected exactly one rustdesk-${VER}-x86_64.exe in in/, found ${#FOUND[@]}" >&2; exit 1; }
INSTALL="flowdesk-${VER}-win-x64-install.exe"
PORTABLE="flowdesk-${VER}-win-x64-portable.exe"
cp "${FOUND[0]}" "out/$INSTALL"
cp "${FOUND[0]}" "out/$PORTABLE"
"$BIN" build-manifest --product flodesk --channel "$CHANNEL" --arch win-x64 --version "$VER" \
  --published-at "$(date -u +%F)" --artifact "out/$INSTALL" --artifact "out/$PORTABLE" --out-dir out
printf '%s\n' "$PUBLIC_PEM" > pub.pem
for f in "$INSTALL" "$PORTABLE"; do
  "$BIN" verify --manifest out/manifest.json --sig out/manifest.json.sig --pubkey pub.pem \
    --product flodesk --channel "$CHANNEL" --arch win-x64 --installed 0.0.0 --file "out/$f" \
    --artifact-sig "out/$f.sig" --manifest-url "${BASE}manifest.json" --artifact-base-url "$BASE" > /dev/null
  kind=${f##*-}; kind=${kind%.exe}
  "$BIN" site-metadata --manifest out/manifest.json --sig out/manifest.json.sig --pubkey pub.pem \
    --product flodesk --channel "$CHANNEL" --arch win-x64 --installed 0.0.0 --artifact-name "$f" \
    --id "flodesk-win-x64-$kind" --manifest-url "${BASE}manifest.json" --signature-url "${BASE}manifest.json.sig" \
    --artifact-base-url "$BASE" --source-url "https://github.com/$REPO/tree/$TAG" \
    --notices-url "https://github.com/$REPO/blob/$TAG/docs/flowdesk/LICENSES.md" > "out/site-metadata-$kind.json"
done
rm -f pub.pem
{ echo "tag=$TAG"; echo "commit=${GITHUB_SHA:-unknown}"; rustc -V; cargo -V; python3 -V; } > out/BUILD-INFO.txt
( cd out && sha256sum flowdesk-*.exe manifest.json > SHA256SUMS )
