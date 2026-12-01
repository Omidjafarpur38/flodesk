# Manual Windows acceptance — assignee: Omid Jafarpour

**Status: ALL STEPS PENDING (nothing here has been run).** Fill *Actual / Pass-Fail / Evidence* per step. Evidence = screenshot/log path + SHA-256 of the file used.

Preconditions: clean Windows 10/11 x64 VM, snapshot `S0` taken before step 1; authorized **test** rendezvous/relay server (never customer devices); OLD = `flowdesk-<old>-win-x64-install.exe` and `-portable.exe` sha256 `________`; NEW = `flowdesk-<new>-win-x64-install.exe` sha256 `________`; broken build NEW-BAD (fails to start) sha256 `________`; fingerprint from website `________`.

| # | Step | Expected | Actual | Pass/Fail | Evidence |
|---|---|---|---|---|---|
| 1 | Download OLD; run `flodesk-release verify` with pinned fingerprint | OK; hash matches; tool states "not Authenticode" | | | |
| 2 | Record Defender/SmartScreen behaviour on first run (do not disable) | Observed text recorded verbatim (a warning is acceptable) | | | |
| 3 | Install OLD (UAC prompt) | Installs to Program Files; shortcuts; service `FlowDesk/RustDesk` present; result message clear | | | |
| 4 | Separate snapshot: run portable exe only | No service, no Run key, no startup entry created | | | |
| 5 | Set test server + key in Settings → Network; connect from an authorized test peer | Connection works; wrong key is rejected | | | |
| 6 | Autostart on/off in UI; reboot each way | On: starts after boot; Off: does not; both visible to user | | | |
| 7 | Settings/ID/server captured (hash of config files) | recorded as baseline | | | |
| 8 | Upgrade OLD→NEW via update | NEW running; config hashes unchanged; previous version retained | | | |
| 9 | Induce failure: update to NEW-BAD (or lock the exe with another process) | Automatic recovery to NEW; no data loss; log explains | | | |
| 10 | Publish a later signed manifest whose `revokedVersions` lists NEW | Client falls back to retained healthy previous; never to an unhealthy one | | | |
| 11 | Attempt downgrade without approval | Refused | | | |
| 12 | Administrator-approved downgrade | Works; recorded as approved downgrade | | | |
| 13 | Tamper: altered installer / wrong-channel manifest / forged manifest (expect BAD_SIGNATURE / WRONG_CHANNEL / BAD_CHECKSUM) | Each rejected before execution | | | |
| 14 | Uninstall | Result message; service, shortcuts, Run entries removed | | | |
| 15 | List leftovers (files, services, registry, scheduled tasks) | Only documented user data remains | | | |
| 16 | Restore snapshot `S0` | Clean | | | |

Defender/SmartScreen observed: ____________________  Overall verdict: ☐ pass ☐ fail   Signed/date: ________
