# Changelog

The full release history and detailed release notes are maintained in
[docs/changelog.md](docs/changelog.md).

## Latest Release

- **0.3.25** (26 December 2026) — Full in-flight FPS, stutter, and reliability
  audit fixes across Xbox & Steam: fix Xbox `cloud-auto` holding the UI in 2s
  polling during flight, throttle unfocused in-flight UI polling to 30s and
  suppress automatic Vulkan GPU probes / heavy `mods` scans while MSFS runs,
  cache Iced UI `svg::Handle`s to avoid CPU SVG re-rasterization on every
  redraw, stop `fenix/api.rs` from running back-to-back `/proc` scans +
  `getconf` forks + 25-DLL SHA-256 hashes during flight, trust the active
  `pidfd` watcher in `steam_session::status()` with a 15s start-failure
  cooldown, back off `display_refresh` on non-Fenix flights, harden
  `SNAPSHOT_CACHE` (generation-guarded against TOCTOU) and `RELEASE_CACHE`
  (never cache transient I/O errors), set `WINELOADER`/`WINESERVER` on native
  Xbox launches and report managed NVIDIA backport DLLs as `matches_backport`,
  fix Steam Fenix update throttle (`force = false`), match live sync mode in
  Navigraph OAuth forwarding, serialize live SayIntentions launch, fix
  child-before-wineserver cleanup order, clean up orphaned GSX staging trees on
  recovery, verify both 64-bit/32-bit HKLM views in SayIntentions WebView2
  policy checks, launch Xbox/Store builds from a standard
  `XboxGames/<Title>/Content` view path & working directory for companion
  bridges such as ChasePlane, and update the Store license broker
  (`compat-v0.3.25`) so retired/unlisted pre-order SKUs (such as MSFS 2020
  SKU `0017`) no longer abort valid license checks with `"unsupported"`.
- **0.3.24** (24 December 2026) — Eliminate periodic in-flight FPS drops /
  stutters caused by background Flightdeck polling while MSFS is running:
  replace `steam_companions`' 4x/sec `/proc/*/environ` scans (which contended
  on MSFS's kernel `mm->mmap_lock`) with zero-overhead `pidfd` liveness polls,
  stop `display_refresh` from rescanning `/proc` and `/proc/net/tcp` every
  second after the one-time MCDU startup refresh completes, back off
  `fenix_autostart` polling during long flights, coalesce concurrent read-only
  add-on snapshots via a 750ms prefix process cache (moving Steam process
  probing out of the coordinator lock), stop re-reading multi-MB `system.reg`
  on every snapshot in `framework::status` and `sayintentions`, and slow UI
  polling from 2s to 10s during steady in-flight play (keeping 2s for
  launch/stop/sync transitions and instant refresh on window focus).
- **0.3.23** (23 December 2026) — Fix intermittent blanking and partial
  rendering in **SayIntentions.AI** when the app is active: add
  `--in-process-gpu` and `--disable-software-rasterizer` to the per-executable
  `HKLM`/`HKCU` WebView2 policies, disable `d3d9` strictly for SayIntentions
  WPF executables (`SayIntentionsAI.exe`, `SayIntentionsUpdater3.exe`,
  `sayintentions.exe`) via `HKCU\Software\Wine\AppDefaults\...\DllOverrides` so
  WPF D3D9 repaints no longer overdraw the embedded WebView2 child window,
  configure `mscoree=native` for `si_telemetry.exe` when .NET 4.8 is ready,
  ensure `WebView2Loader.dll` is placed beside `SayIntentionsAI.exe`, and
  propagate `--disable-gpu-sandbox` across both Navigraph Hub launch and OAuth
  callback forwarding (#37).
- **0.3.22** (23 December 2026) — Fix blank main panel, map, and popup windows
  in **SayIntentions.AI** under Wine/Proton: write per-executable WebView2
  policies to **`HKLM\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments`**
  (`/reg:64` and `/reg:32`, plus `HKCU`) because elevated Wine/Proton processes
  ignore `HKCU` and `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` overrides, add
  `--disable-direct-composition` and `--disable-gpu-sandbox` alongside
  `--no-sandbox --disable-gpu --disable-gpu-compositing`, and automatically
  apply the updated policy on SayIntentions launch and MSFS auto-start without
  affecting Fenix or requiring a fresh prepare.
- **0.3.21** (23 December 2026) — Overhaul the **Updates** page UX (1-click
  **Download & install update** CTA, clear blocker banners with direct **Open
  Saves** links across Updates/Setup/Mods/Diagnostics, accurate status pills and
  hero states during active work, scroll reset on page navigation, and full
  DE/EN localization), speed up MSFS streaming downloads (`--parallel 16`,
  `FLIGHTDECK_DOWNLOAD_PARALLEL=1..=32`) and Steam status polling (no VDF scans
  under the coordinator lock, inline download hashing, single `/proc` scan per
  snapshot), pass Electron stability flags to Navigraph Hub (#37), unify
  Wine/Proton sync & `wineserver` cleanup across all add-ons/VR/Steam
  companions, and harden security & rollback safety across prefix recovery,
  fd-anchored file/log writes, TAR decompression limits, and callback/URL
  validation.
- **0.3.20** (23 December 2026) — Fix Steam MSFS 2024 hanging on Proton
  `waitforexitandrun` when using SayIntentions.AI: add `exe.xml` auto-start
  support for SayIntentions.AI (with per-app WebView2 policy), allow opening
  and closing SayIntentions.AI inside an already-running MSFS Proton/Wine
  session (matching the live `wineserver` sync mode without locking `pfx.lock`),
  shut down idle `wineserver` cleanly on exit, and guard Steam launches if
  SayIntentions.AI is still running before MSFS starts.
- **0.3.19** (19 December 2026) — Fix prefix-staging disk-space checks and
  copies for large MSFS prefixes: detect CoW reflinks (Btrfs/XFS), exclude heavy
  simulator data (`Packages`, `StreamedPackages`, `RollingCache.ccc`, and
  in-prefix `InstalledPackagesPath`) from SayIntentions.AI and GSX staging on
  non-reflink filesystems (ext4) with O(1) atomic handoff and crash-safe
  recovery, and skip heavy package trees during prefix link relocation.
- **0.3.18** (19 December 2026) — Display the **SayIntentions.AI** card under
  **Mods** on Steam MSFS installations and stop SayIntentions companion
  processes when a Steam MSFS session exits.
- **0.3.17** (17 December 2026) — Prefix-safe experimental SayIntentions.AI
  support (staged `.NET 4.8`, Visual C++, WebView2, and Update Hub with atomic
  rollback) for Xbox and Steam; fast sync (NTSYNC/fsync/esync) enabled by
  default across MSFS, Fenix helpers, and custom Proton runners; managed 16 GiB
  persistent shader cache for Mesa, NVIDIA, DXVK, and VKD3D-Proton; quieter
  normal-launch `WINEDEBUG` logging; automatic Nexus Launcher runtime discovery;
  and clearer NVIDIA compatibility/DLSS status text in Setup.
- **0.3.16** (12 December 2026) — Automatic healing of broken MSFS game-package,
  runner, and XDG symlinks; self-contained relative internal symlinks for new
  installations; uninstall/repair resilience when the active game package is
  missing or damaged.
- **0.3.15** (9 December 2026) — Automatic native Microsoft `mscoree.dll`
  restoration for .NET 4.8 prefixes; versioned base64 keyring envelope with
  write read-back verification for Xodus; Wine reboot exit code (`194`) handling
  for .NET 10 Desktop Runtime.

See [docs/changelog.md](docs/changelog.md) for the complete changelog across all
versions.
