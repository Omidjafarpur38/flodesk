# FlowDesk release, verification and update procedures

**Honesty rules.** Ed25519 signatures here are *FlowDesk release signatures*, **not Windows Authenticode**. Expect SmartScreen/Defender prompts; never disable them or promise none. No release is published or "successful" until the acceptance ticket has evidence.

## Trust model (contract `flow-release/1`)
- Manifest = canonical JSON (sorted keys, no whitespace), published byte-identically; detached Ed25519 signature (`manifest.json.sig`, base64) over exactly those bytes; optional detached `<artifact>.sig`. Key fingerprint = SHA-256 of the DER SPKI.
- Anchors are per **product and channel** (`FLODESK_UPDATE_ANCHORS="flodesk:stable:<spki-b64>,flodesk:beta:<spki-b64>"` at build time). Unset ⇒ nothing verifies (fail closed). Stable and beta never share a key; a test key must never be anchored in a production build.
- Check order (first failure wins): `TLS_REQUIRED, BAD_SIGNATURE, BAD_MANIFEST, WRONG_PRODUCT, WRONG_CHANNEL, WRONG_ARCH, KEY_ID_MISMATCH, REVOKED, INCOMPATIBLE, DOWNGRADE, MISSING_ARTIFACT/BAD_SIZE/BAD_CHECKSUM, BAD_ARTIFACT_SIGNATURE` (`src/contract.rs`). Beyond the contract the client also enforces: artifact URL = fixed HTTPS base + manifest file name (no credentials/query/`..`), redirect chain ≤3 hops over allow-listed HTTPS hosts, size cap, unknown host version ⇒ `INCOMPATIBLE` when a minimum is declared.
- Revocation is `revokedVersions` in a later signed manifest. The client persists the union of every list it has verified and never un-revokes, so replaying an old manifest does not hide a revocation (the contract has no sequence/expiry: a *freeze* attack that withholds new manifests is not detectable; see gaps).
- Update transaction (`updater.rs`): lock (30-min lease) → staging `.part` with resume → size/SHA-256 (+ detached signature when required) → `versions/<v>/` → `state.json` Switching → activate → health check → commit (previous retained) or **automatic recovery to the confirmed current**. A revoked running version moves to the retained previous only if that is confirmed, hash-intact and not revoked. Explicit downgrade needs an approval record and is logged. User settings live outside `versions/` and are never touched.

## Commands that were actually run (Linux)
```bash
cd libs/flowdesk_update
cargo test --locked                                   # 26 pass (8 contract, 5 gate, 10 lifecycle, 3 producer→consumer) + 1 compile_fail doctest
# conformance fixtures from the contract owner are not part of this repository
python3 -I scripts/flowdesk/check_version.py --tag v1.5.3 && python3 -m unittest scripts/flowdesk/test_check_version.py
flodesk-release keygen|build-manifest|verify|site-metadata   # exercised; tests/producer_consumer.rs runs the real scripts/flowdesk/package_release.sh and verifies its output
cargo deny --locked check licenses bans sources                 # crate only: pass (deny.toml)
openssl pkeyutl -verify -pubin -inkey pub.pem -rawin -in <file> -sigfile <decoded .sig>   # independent: verified
```
Not run: any Windows build/install/update/rollback/uninstall; `cargo test --workspace`; `cargo deny`; the GitHub workflows; compile of the `src/updater.rs` hook.

## Developer procedure
1. Bump version in all four sources; `python3 -I scripts/flowdesk/check_version.py` must pass (CI also checks `--tag`).
2. Build with locked deps: `git submodule update --init`; Windows steps in `flutter-build.yml` (vcpkg commit, Rust 1.75, Flutter 3.24.5). Record `rustc -V`, `cargo -V`, flutter, vcpkg commit in `BUILD-INFO.txt`. Byte-for-byte reproducibility is **not claimed** (no evidence).
3. Build FlowDesk with `python3 build.py ... --flowdesk` (cargo feature `flowdesk`: replaces the upstream updater). Production anchors/manifest URL come from `FLODESK_UPDATE_ANCHORS` / `FLODESK_UPDATE_MANIFEST_URL`; absent ⇒ updates are off. See `INTEGRATION.md`.
4. `cd libs/flowdesk_update && cargo test --locked` before any PR. PR jobs have no secrets.

## Release-manager procedures
**Key creation (once, offline/protected):** `flodesk-release keygen --out-dir <secure> --name flodesk-stable-2026` (one key per channel). Store the private PEM only as environment secrets `RELEASE_ED25519_PRIVATE_KEY_PEM_FLODESK_STABLE` / `_BETA` in GitHub environment `flowdesk-release` (required reviewers, tag-only deployment rule); public PEMs as repo vars `FLODESK_PUBLIC_PEM_STABLE/_BETA`. Publish each **fingerprint** out-of-band (website, install guide).
**Build/sign:** push tag `vX.Y.Z` (stable) or `vX.Y.Z-beta.N` ⇒ `flowdesk-release.yml` ⇒ version check → build (no secrets) → `package-and-sign` (only that channel's key) → self-verify → **draft** release with `flowdesk-*-win-x64[-install].exe`, `.sig` files, `manifest.json(.sig)`, `SHA256SUMS`, `BUILD-INFO.txt`. *Unverified:* artifact hand-off from `flutter-build.yml` (upstream uploads the signed exe only with upstream signing secrets; adjust `package_release.sh` on first run).
**Independent verification of the first installer (user, before trusting the updater):**
```bash
flodesk-release verify --manifest manifest.json --sig manifest.json.sig \
  --pubkey flodesk-stable.public.pem --expect-fingerprint <fingerprint from website, read aloud/printed> \
  --product flodesk --channel stable --arch win-x64 --installed 0.0.0 \
  --file flowdesk-X.Y.Z-win-x64-install.exe --artifact-sig flowdesk-X.Y.Z-win-x64-install.exe.sig
```
(build the tool from the tagged source; or verify with OpenSSL ≥3: `base64 -d manifest.json.sig > m.sig; openssl pkeyutl -verify -pubin -inkey <pub.pem> -rawin -in manifest.json -sigfile m.sig`, then `Get-FileHash -Algorithm SHA256` against the manifest/`SHA256SUMS`). Windows will additionally show "unknown publisher".
**Pilot:** publish nothing; deliver the draft files to 1–3 pilot machines; run `ACCEPTANCE-TICKET.md`. Only on all-pass: publish to `beta` channel first, then promote the same bytes to `stable` with a new manifest (channel is signed; beta ≠ stable).
**Rollout:** upload to `https://poshakerp.top/downloads/flowdesk/<channel>/`; update ERP homepage metadata (below); keep previous release files.
**Emergency rollback / revocation:** publish a new signed manifest (next patch version, or the previous good binary re-versioned) whose `revokedVersions` lists the bad version(s); `flodesk-release build-manifest ... --revoked X.Y.Z`. Clients that verify it record the revocation permanently and fall back to their retained, confirmed previous version if the revoked one is running. Deliberately moving a fleet to an older build is an explicit, logged administrator downgrade (`--allow-downgrade-by`/updater approval), never automatic; a revoked installed version may move to a lower safe version without it.
**Key rotation:** (1) generate the new key; (2) ship a release signed by the old key whose build anchors **both**; (3) after adoption sign with the new key; (4) a later build drops the old anchor; (5) if the old key is compromised, clients cannot be rotated remotely: distribute a fresh installer out-of-band with the new fingerprint.

## Release metadata for the website
- `flodesk-release site-metadata` emits: id, product, version, channel, arch, filename, `url` (`/downloads/<file>`), sizeBytes, sha256, manifestUrl, signatureUrl, keyFingerprint, `authenticode:"none"`, publishedAt and `source{url,noticesUrl,license:"AGPL-3.0"}`. `approval` is left `null`: it belongs to the owner. Only `stable` entries are meant to be shown.
- The page must also show the AGPL source link for that tag, the key fingerprint, and a plain statement that the release is Ed25519-signed but **not Authenticode-signed**.
- The signed manifest carries file names only; the updater builds the download URL from the fixed origin `https://poshakerp.top/downloads/` and follows redirects only within that origin and path (≤3 hops).
- **Known limitation, not fixed here:** the manifest has no expiry or sequence, so a freeze (an old genuine manifest served indefinitely) cannot be detected; only the persisted union of `revokedVersions` limits replay. A schema change is for the contract owner to decide; `flow-release/1` is used unchanged.
- **Installer vs portable:** the packer is a single binary whose behaviour depends on its file name (`*install.exe` installs; `libs/portable/src/main.rs`; `build.py` renames its own output to `...-install.exe`). FlowDesk publishes two fixed names (`flowdesk-<v>-win-x64-install.exe` / `-portable.exe`); the client selects by explicit kind plus exact expected name and rejects any ambiguity (extra `*install.exe`, missing, duplicate, or the unsuffixed name).
