# Security Policy

## Supported Versions

Security fixes are released on the latest `0.3.x` release line on `main`. Please
verify you are running the latest published release before reporting an issue.

| Version | Supported |
| --- | --- |
| Latest `0.3.x` | Yes |
| Older releases | No |

## Reporting a Vulnerability

Do **not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately using GitHub Security Advisories:

- <https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/security/advisories/new>

Please include:

- A clear description of the issue and its impact
- Steps to reproduce or a minimal proof of concept
- Affected Flightdeck version and Linux distribution
- Any sanitized logs (never include live Microsoft/Xbox tokens, keyring dumps,
  or personal filesystem paths)

You can expect an initial acknowledgement within 7 days and coordinated
disclosure once a fix is verified and published.

## Security Model & Trust Boundaries

Flightdeck is a local desktop launcher that coordinates a native Rust backend,
an iced desktop UI, compatibility components (Wine/Proton, Xodus broker), and
signed/checksum-verified updates:

1. **Loopback HTTP API (`native/server.rs`)**
   - Binds strictly to `127.0.0.1` on an ephemeral port.
   - Authenticates all API reads and writes via an owner-private (`0600`)
     per-session random token (`X-Flightdeck-Token`) checked in constant time.
   - Enforces single `Host` header validation (`127.0.0.1:<port>` or
     `localhost:<port>`), `Origin` and `Sec-Fetch-Site: cross-site` rejection,
     strict `application/json` content-type checks, 16 KiB body cap, 10-second
     body read timeout, and restrictive security headers (`CSP`, `nosniff`,
     `no-store`, `same-origin`).
   - Never prints the session token to stdout, URLs, or unauthenticated replies.
2. **Microsoft / Xbox Authentication & Keyring Isolation**
   - The launcher does not handle Microsoft passwords or forge entitlements;
     sign-in and licensing belong to the pinned Xodus broker backed by the Linux
     Secret Service keyring.
   - Private runtime directories and socket directories are created with
     restrictive permissions (`0700` / `umask 077`).
   - Diagnostic and problem-report exports strip tokens and account identifiers,
     and `flightdeck-tools source-check` blocks credentials, private keys, JWTs,
     and personal absolute paths from entering source archives.
3. **Binary Auto-Updates & Add-on Integrity**
   - Launcher updates, compatibility bundles, media/MobiFlight payloads, and
     Fenix patch releases are verified against pinned SHA-256 digests and strict
     archive extraction checks (rejecting symlinks, path traversal, special
     files, and oversized entries) before replacing active files while holding
     the launcher lock.
4. **Hardening & Supply Chain**
   - Production Rust crates forbid or deny `unsafe_code` and `clippy::unwrap_used`.
   - CI validates locked dependencies (`--locked`), runs `cargo audit` against
     RustSec advisories, runs CodeQL static analysis, and pins GitHub Actions
     and container base images by immutable digest.
