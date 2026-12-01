# Licence findings

- **FlowDesk = RustDesk derivative under AGPL-3.0** (`LICENCE`). The earlier MIT instruction is withdrawn; `libs/flowdesk_update` is declared `AGPL-3.0-only`. Keep upstream copyright/licence notices and `LICENCE` in every distributed package.
- **Source offer (AGPL §13, §6).** Users of a distributed build must be able to get its *corresponding source*: exact tag + commit, `libs/hbb_common` submodule commit, `Cargo.lock`, `flutter/pubspec.lock`, vcpkg commit + triplet, build scripts, and the release workflow. Every release page and the in-app About screen must link to that tag. The website must show the same link next to each download. Network-use (§13) applies to modified server-side parts too: if `hbbs/hbbr` is modified, offer its source as well.
- **Inspected, not yet cleared (not run here; submodule and registry metadata unavailable):**
  - `Cargo.lock`: 1033 packages incl. many `git+https://github.com/rustdesk-org/*` forks → each needs a source pin in the corresponding-source bundle; run `cargo deny check licenses` / `cargo about` in CI on a host with the submodule.
  - `vcpkg.json` lists ffmpeg, libvpx, aom, opus, libyuv, libjpeg-turbo, libsodium, mfx-dispatch: ffmpeg/hwcodec build flags decide LGPL vs GPL obligations → **verify the actual enabled features before shipping**.
  - Flutter/Dart packages (`flutter/pubspec.lock`) and Sciter (deprecated UI, binary) not inventoried; do not ship Sciter builds without reviewing its licence.
  - Fonts/assets (e.g. Vazirmatn, OFL) need their notices bundled.
- New dependencies in `libs/flowdesk_update`: ed25519-dalek, sha2, serde(_json), semver, url, base64, hex, getrandom (all MIT/Apache-2.0 per their published metadata; confirm with `cargo deny` in CI).
- **No ERP code copied.** Peeky not used.
- **Release-contract material:** FlowDesk remains a RustDesk derivative under AGPL-3.0. The verifier was written from a specification supplied by the product owner; no third-party fixtures, specification text or code are included in this repository.
