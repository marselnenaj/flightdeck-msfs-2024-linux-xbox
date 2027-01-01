<p align="center">
  <img src="ui/mark.svg" width="76" alt="Flightdeck logo">
</p>
<h1 align="center">Flightdeck</h1>
<p align="center">
  A Linux launcher for Microsoft Flight Simulator 2024 and 2020 on Xbox PC and Steam.
</p>
<p align="center">
  <a href="#get-started"><strong>Get started</strong></a> &nbsp;·&nbsp;
  <a href="docs/index.md">Documentation</a> &nbsp;·&nbsp;
  <a href="docs/known-issues.md">Known issues</a> &nbsp;·&nbsp;
  <a href="docs/changelog.md">Changes</a> &nbsp;·&nbsp;
  <a href="https://discord.gg/fAhHR2DkqN">Discord</a> &nbsp;·&nbsp;
  <a href="docs/readme.de.md">Deutsch</a>
</p>

![Original Flightdeck aircraft artwork](ui/flight-panorama.png)

Flightdeck installs and launches your **purchased Xbox PC / Microsoft Store copy
of MSFS 2024 or 2020** through Wine/Proton. Sign in with your Microsoft account,
download the licensed game and start it from the native Rust desktop application.
Windows, the Xbox app and a previous MSFS installation are not required for Xbox PC setup.
Flightdeck also detects existing **Steam installations** and manages their optional
Fenix, GSX, Navigraph Hub/Simlink, Orbx Central and MobiFlight setup; Steam handles game
downloads, updates and account sign-in.

**Download the [latest stable release](https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/latest).**
The launcher, installer and updater need no Python.

## What's new

- **0.3.21:** Improves the **Updates** page UX with a 1-click **Download &
  install update** button for new MSFS versions, clear explanations when MSFS
  or a pending cloud-save notice disables updates (with a direct **Open Saves**
  link), an accurate header status pill, live Fenix patch status on Updates,
  faster default MSFS downloads (`--parallel 16`, up from `4`), and Electron
  stability flags for Navigraph Hub under Wine/Proton 11.
  [Details](docs/changelog.md#0321--23-december-2026)
- **0.3.20:** Fixes Steam MSFS 2024 failing to launch while SayIntentions.AI is
  open (Proton `waitforexitandrun` deadlock): adds `exe.xml` auto-start for
  SayIntentions.AI (with per-app WebView2 registry policy), lets you open and
  close SayIntentions.AI inside an already-running MSFS session, and cleans up
  idle `wineserver` processes on exit.
  [Details](docs/changelog.md#0320--23-december-2026)
- **0.3.19:** Fixes prefix-staging disk-space checks and slow copies on large
  MSFS prefixes (e.g. 300+ GB Steam prefixes) by detecting CoW reflinks on
  Btrfs/XFS and excluding heavy MSFS data (`Packages`, `StreamedPackages`,
  `RollingCache.ccc`) from SayIntentions.AI and GSX staging copies on ext4 with
  atomic O(1) rename handoff and crash-safe recovery.
  [Details](docs/changelog.md#0319--19-december-2026)
- **0.3.18:** Shows the **SayIntentions.AI** setup card under **Mods** for
  Steam MSFS installations as well (previously rendered only on Xbox profiles)
  and cleans up SayIntentions companion processes when a Steam simulator session
  exits.
  [Details](docs/changelog.md#0318--19-december-2026)
- **0.3.17:** Adds prefix-safe experimental **SayIntentions.AI** support for
  Xbox and Steam (staged `.NET 4.8`, WPF fonts, Visual C++, WebView2, and Update
  Hub with atomic rollback), enables Wine/Proton fast synchronization (NTSYNC,
  fsync, esync) by default across MSFS, Fenix helpers, and custom Proton runners
  (with `FLIGHTDECK_SYNC_MODE=server` as fallback), adds a managed 16 GiB
  persistent shader cache for Mesa, NVIDIA, DXVK, and VKD3D-Proton, reduces
  normal-launch `WINEDEBUG` overhead (full channels via
  `FLIGHTDECK_DIAGNOSTIC_LOG=1`), auto-discovers installed Nexus Launcher
  runtimes, and displays NVIDIA compatibility/DLSS guidance directly in Setup.
  [Details](docs/changelog.md#0317--17-december-2026)
- **0.3.16:** Flightdeck automatically heals broken MSFS game/runner/XDG links
  on startup and reconnect when a verified game package still exists in a moved
  workspace, rollback backup or internal update folder; uninstalling and
  **Repair** now work cleanly even when the game package is missing or broken;
  and new automatic installations are self-contained inside the runtime folder
  without leaving a hidden `.flightdeck-install-*` dependency behind.
  [Details](docs/changelog.md#0316--12-december-2026)
- **0.3.15:** Fenix starts reliably again when a prefix holds Wine's builtin
  `mscoree.dll` (Flightdeck restores Microsoft's verified native loaders
  automatically), and Microsoft sign-in/downloads work on unencrypted
  (empty-password) `gnome-keyring` setups such as Omarchy defaults. Also fixes
  .NET 10 reboot handling, interrupted Fenix/GSX/Steam Fenix recovery, launch
  preflight guards and systemd D-Bus session detection.
  [Details](docs/changelog.md#0315--9-december-2026)

Earlier versions are listed in the [changelog](docs/changelog.md).

## Get started

1. Download **Flightdeck-Linux-x86_64.tar.gz** from the
   [latest release](https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/latest),
   extract it and open **Install Flightdeck.desktop**. Your file manager may ask
   you to trust this local launcher. Alternatively, run `./install.sh` there.
2. For Xbox PC, choose **Install MSFS**, select 2024 or 2020 and a destination,
   then **Sign in & install** with the Microsoft account that owns the PC edition.
   For Steam, install the Windows edition through Steam, then select the detected
   installation in Flightdeck. [Steam setup](docs/steam.md)
3. Open **Flightdeck** from your application menu and start the simulator.
   Select an installed edition on the overview to switch between separate
   runtimes, Wine prefixes, updates and local saves.

**Bazzite:** Install in Desktop Mode. If the installer reports that its path
contains a symbolic link, follow the [installation workaround](docs/install.md#bazzite-and-symbolic-link-errors).

An Internet connection and a purchased PC license are required. Allow at least
**100 GiB free**, including room for streamed content, caches and retained game
versions. The displayed base-game download size is only part of that storage.

The binary package requires Linux x86-64 with **glibc 2.39+**, Vulkan drivers,
a Wayland or X11 desktop and a Linux Secret Service keyring. The full runtime
also needs GTK 3, WebKitGTK 4.1, OpenSSL 3 and GStreamer Good/Bad/Libav plugins;
the launcher also needs libgcc_s and libxkbcommon, plus the selected
Wayland/X11 libraries. Setup checks missing prerequisites.
Launcher checks passed on Ubuntu 24.04, Debian 13, Fedora 44, Arch Linux and
openSUSE Tumbleweed on 8 October 2026. See the
[Linux test matrix](docs/install.md#linux-test-matrix) for the tested scope.
These container checks do not establish simulator or GPU-driver compatibility.
[Requirements and installation options](docs/install.md)

Install newer launchers through **Updates → Flightdeck** or their full installer.
For versions 0.1.21 and earlier, the 0.2.0 preview or withdrawn 0.2.0 release,
use the full installer once; existing runtimes and saves are preserved.
[Updates and rollback](docs/install.md#update-and-rollback) ·
[Older-version migration](docs/rust-transition.md)

## In the launcher

| Area | What it provides |
| --- | --- |
| **Install and updates** | Licensed downloads, retry and pause/resume, game-file verification, full repair and rollback. [Details](docs/game-updates.md) |
| **Mods** | Community-folder management and optional Fenix, GSX, Navigraph and Orbx setup in the selected profile. [Guide](docs/addons.md) |
| **Saves** | Local backups and automatic Xbox cloud sync with conflict recovery. [Guide](docs/cloud-saves.md) |
| **Graphics and VR** | Automatic GPU setup, NVIDIA compatibility options and optional OpenXR setup. [Graphics](docs/graphics.md) · [VR](docs/vr.md) |
| **Diagnostics** | Selected checks and reviewable problem reports without raw game logs, tokens or save contents. [Guide](docs/problem-reports.md) |

The interface supports German and English. The local background service starts
automatically; no terminal needs to remain open. Closing Flightdeck leaves a
running simulator alone. Download recovery after a service or Linux restart is
not yet supported. [Pause/resume limits](docs/download-pause.md)

## Compatibility

Confirmed on 0.3.14 (players and the maintainer, 6 December 2026):

- **MSFS 2024, Xbox PC:** installation, licensing and launch to the cockpit and
  takeoff on AMD; players confirm NVIDIA rendering. A complete isolated download
  of all 28,621 game files passed, and Deluxe content is licensed since 0.3.14.
- **MSFS 2020, Xbox PC:** installation, updates and launch work like MSFS 2024.
- **PC Game Pass:** an account with an active PC Game Pass installs and launches
  MSFS 2024 or 2020 like a purchased copy.
- **Steam MSFS 2020/2024:** detection and launch work. Steam handles downloads,
  updates and sign-in. [Steam guide](docs/steam.md)
- **Saves, Store and Marketplace:** Xbox cloud sync, in-game Store and
  Marketplace work.
- **Fenix A320:** installation, cockpit and displays work.
- **Other add-ons:** GSX, Navigraph Hub/Simlink, Orbx Central and MobiFlight
  setup are experimental; complete flights, GSX operation and hardware
  connections need validation.
  [Add-on scope](docs/addons.md#compatibility-and-recovery) ·
  [MobiFlight / WinWing](docs/mobiflight.md) ·
  [FliteSim FFBTools, unreleased](docs/ffbtools.md)

Not yet validated: every GPU and driver and physical VR headsets. Open issues include a missing or black startup video and a
VSync frame limit. Installed files alone do not prove activation or working
aircraft systems. [Known issues](docs/known-issues.md) ·
[Marketplace scope](docs/marketplace-collections.md)

## Community

Join the [Flightdeck Discord community](https://discord.gg/fAhHR2DkqN) to ask
questions, share your Linux setup and help develop Flightdeck. For reproducible
bugs, use [GitHub Issues](https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/issues).

[Credits and acknowledgements](docs/credits.md) name the collaborators and
projects behind Flightdeck. The launcher also has a **Credits** page.

## Local by design

The launcher uses Rust with a native desktop interface and a loopback-only API.
Local-origin checks and a per-session token protect every API read and action.
Desktop and headless clients obtain the token from the owner-private
`desktop-service.json` in the selected state directory and send it in the
`X-Flightdeck-Token` header; unauthenticated status requests cannot bootstrap a
session. There is no telemetry or CDN dependency in the launcher.
Microsoft sign-in, downloads and the simulator's online content still use their
respective network services.

Runtime files, credentials, saves and logs stay outside source and release
archives. The interface can show local paths; review screenshots before sharing.

## Documentation and development

Start with the [documentation index](docs/index.md) for user guides, development
instructions and technical references. [BUILDING.md](BUILDING.md) contains the
build and test commands; [contributing](docs/contributing.md) covers review and
release checks. Tests use isolated fixtures. Historical version bulletins are
in the [changelog](docs/changelog.md), and the retired Python/web application
remains available in Git history.

## License

The launcher, UI and new integration tooling use [MIT](LICENSE). Xodus retains
GPL-3.0-only; Wine/GDK-derived components retain LGPL-2.1-or-later. Native packages
include dependency notices and complete corresponding sources. The separately
downloaded runner retains its own licenses; Manrope uses SIL Open Font License 1.1.
[Third-party notices](compat/THIRD_PARTY_NOTICES.md) · [Package provenance](docs/binary-release.md)

Flightdeck is independent and not endorsed by Microsoft, Xbox, Asobo or the
upstream projects. It distributes no MSFS files, paid add-ons, proprietary SDK
headers, credentials or game licenses. The cover is original Flightdeck artwork,
not a simulator screenshot. [Artwork provenance](docs/artwork.md)
