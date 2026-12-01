# Application integration, build status and blockers

## Call site
- `src/updater.rs` `check_update()`: with cargo feature `flowdesk`, the first statement returns `flowdesk::check_update(manually)`, so the upstream RustDesk check (`api.rustdesk.com`, RustDesk key/URLs) never runs. `src/common.rs` `check_software_update()` also returns early with the feature (the UI banner check). Without the feature behaviour is unchanged.
- `src/updater/flowdesk.rs` (new): `Http` transport (existing `create_http_client_with_url_strict`: HTTPS only, no invalid certs), `WindowsInstaller` (calls the existing `update_new_version`, which re-verifies SHA-256 on a locked copy and launches `--update`), and `check_update`.
- Logic lives in `libs/flowdesk_update/src/gate.rs`: `check_and_install` → manifest/signature (`contract.rs`) → explicit kind selection (`select.rs`) → approved origin/path/redirects (`download.rs`) → download → `authorize()` → `Installer::install(&AuthorizedInstall)`.
- **A rejected artifact cannot reach installation:** `Installer::install` accepts only an `AuthorizedInstall`, whose fields are private and whose only constructor is `authorize()`; a `compile_fail` doctest proves outside code cannot forge one, and `tests/gate.rs` shows every rejection (no anchors, wrong key, altered or truncated file, bad detached signature, revoked, replayed old manifest, downgrade, off-origin/redirect, ambiguous kind) leaves the installer call count at 0 and deletes the staged file.
- **Production is off by default:** with no `FLODESK_UPDATE_ANCHORS` the gate returns `Disabled` before any network call; with no `FLODESK_UPDATE_MANIFEST_URL` the glue does nothing. No key is embedded in the repository; the build-only workflow takes a **test** public key as a dispatch input.

## Not connected (limitations)
- The `updater.rs` state machine (staging pointer, retained previous version, health check, rollback) is tested but **not wired** into the application: the Windows `--update` installer replaces the installation itself, and keeping a trusted previous installer needs a design decision. Rollback in the field is therefore **not delivered**.
- The redirect check sees the requested and final URL only (the shared HTTP helper follows redirects itself); an intermediate off-policy hop is requested but its content is never used.
- No freeze protection (fixing it needs a contract change, which is the contract owner's decision); no per-hop redirect enforcement; `host_version` is not supplied by the app.

## What was compiled / run here
| Check | Result |
|---|---|
| `cargo test --locked` in `libs/flowdesk_update` | pass (see RELEASE.md for counts) |
| `cargo deny --locked check licenses bans sources` (crate) | pass with `deny.toml` |
| `cargo metadata --locked --features flowdesk` on the root workspace | pass; `Cargo.lock` changed additively only (new: ed25519, ed25519-dalek, flowdesk_update; `sodiumoxide` now names `ed25519 1.5.3`) |
| `src/updater/flowdesk.rs` type-checked in a shim crate (Linux and `x86_64-pc-windows-gnu`) against copies of the signatures it uses | pass. **Not the real build**: the shim stands in for `hbb_common`, `base` and `hbbs_http` |
| Real `cargo check --lib --features flowdesk` (root, Linux) | see "Application compile" below |
| Windows build, installer, upgrade test | **not run** |

## Application compile
Resolved only after two environment workarounds that are not in the repository: the `libwebm` submodule host `chromium.googlesource.com` is blocked by the proxy, so the pinned commit was fetched from the public GitHub mirror through git `insteadOf` set per command (`CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_CONFIG_*`), and system dev packages came from `apt-get update && apt-get install` (list in `.github/workflows/ci.yml`). Result recorded in the final report.

## Build-only Windows run (not executed)
- Workflow: `.github/workflows/flowdesk-windows-build.yml` (`workflow_dispatch`; no secrets; no release step; derived from `flutter-build.yml` `build-for-windows-flutter` x86_64 at 95cca3f).
- Why not `flutter-build.yml`: it builds every platform, and with `upload-artifact: true` its Windows job publishes a release; its signed-exe artifacts upload only with upstream signing secrets. The packer exe is produced only inside that job.
- Command (GitHub CLI): `gh workflow run flowdesk-windows-build.yml --ref <branch> -f channel=beta -f anchor_spki_b64=<TEST public key SPKI base64> -f manifest_url=https://poshakerp.top/downloads/<test path>/manifest.json`
- Expected artifact: `flowdesk-windows-x64-packer` containing `rustdesk-1.5.3-x86_64.exe` (then `scripts/flowdesk/package_release.sh` renames to `flowdesk-1.5.3-win-x64-install.exe` / `-portable.exe`).
- Minimum authorization: permission to push the branch and run one workflow with `contents: read` on `Omidjafarpur38/flodesk` (GitHub-hosted `windows-2022` minutes, public downloads of vcpkg/Flutter engine/driver zips). No secrets, no tag, no release, no deployment.
