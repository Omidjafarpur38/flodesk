# FlowDesk inventory (observed in this checkout)

| Item | Finding | Evidence |
|---|---|---|
| Upstream | Unmodified RustDesk **1.5.3**; repo has no FlowDesk/flodesk string at all. HEAD `95cca3f` == `origin/master`, clean tree before this work, branch `claude/adoring-maxwell-xxolsu`. | `git log`, `grep -ril flowdesk` (no hits) |
| Branding | Lives only in the ERP repo's `flodesk/rebrand.sh` (sed-style rebrand + hardcoded server/key). **Not reviewed/applied here**; `README` there defaults to a hard-coded server. | ERP `flodesk/README.md` |
| Submodule | `libs/hbb_common` pinned `fae47e0…` (not checked out here, so the root workspace cannot be built on this host) | `git submodule status` |
| Locks / toolchain | `Cargo.lock` (1033 packages, many `git+` deps from `rustdesk-org/*`), Rust 1.75 (Win), Flutter 3.24.5, vcpkg `9e593bb…` | `flutter-build.yml` env |
| Version sources | `Cargo.toml` (**authority**), `libs/portable/Cargo.toml`, `flutter/pubspec.yaml` (`1.5.3+71`), `flutter-build.yml` `VERSION`, git tag. `scripts/flowdesk/check_version.py` enforces equality incl. `v<version>` tag. | tested |
| Windows packages | portable-packer exe; same exe installs when its **file name ends in `install.exe`** (`core_main.rs:286`); MSI also built. Flutter UI; Sciter UI deprecated. | `core_main.rs`, `flutter-build.yml` |
| Install model | Installs to `%ProgramFiles%`, elevated, shortcuts in Start Menu/Desktop, registers Windows service via `sc create … start= auto` (SYSTEM). **No per-user mode exists.** A service is genuinely needed for remote control of UAC/lock screen; a per-user mode would change remote-access behavior, so it is out of scope. | `platform/windows.rs:1628, 4101` |
| Autostart | = the auto-start service (+ tray started by it). User control/removal path in the UI and uninstall cleanup: **PENDING observation on Windows** (acceptance steps 5–6, 11). Portable run: upstream asks before installing; confirm no service/Run key appears (step 4). | — |
| Persistent identifiers | RustDesk ID/keys in `RustDesk*.toml` under the user/service profile; preserved across upstream `--update`. FlowDesk must keep file names unless rebranded deliberately. **PENDING** confirm on Windows. | — |
| Existing updater | `src/updater*.rs`, `src/update_metadata*`: Ed25519 signed metadata in RustDesk's own format (not `flow-release/1`), **trusted key, app/package id `rustdesk` and URL prefix `github.com/rustdesk/...` are RustDesk's**; version query goes to `api.rustdesk.com`. A FlowDesk build that leaves it on would offer *RustDesk* upgrades. No staging pointer, no rollback, no revocation, no channels. | `update_metadata.rs:25`, `artifact.rs:110`, `common.rs:1177` |
| Native protocol | RustDesk rendezvous/relay protocol (hbbs/hbbr), NaCl-style key exchange pinned by the server public key `key=`; **not HTTPS**. HTTPS is used only for API/update traffic. Server identity = configured `key`. | not re-derived here; see upstream docs |
| Peeky | Not used. No dependency, sidecar or design import was made (no commit/path to cite). | — |

## Released vs this change
- **Done and tested on Linux:** `libs/flowdesk_update` (`flow-release/1` verifier, staging/rollback state machine, `flodesk-release` CLI), version check, CI/release workflow definitions.
- **Wired (see `INTEGRATION.md`):** cargo feature `flowdesk` routes `check_update()` to the FlowDesk gate and silences the upstream banner check. Rollback state machine is tested but not wired into the app.
- **Not done:** real FlowDesk key, any Windows build, installer, upgrade or rollback run.
