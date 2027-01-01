<p align="center">
  <img src="../ui/mark.svg" width="76" alt="Flightdeck-Logo">
</p>
<h1 align="center">Flightdeck</h1>
<p align="center">
  Linux-Launcher für Microsoft Flight Simulator 2024 und 2020 auf Xbox PC und Steam.
</p>
<p align="center">
  <a href="#loslegen"><strong>Loslegen</strong></a> &nbsp;·&nbsp;
  <a href="index.md">Dokumentation</a> &nbsp;·&nbsp;
  <a href="known-issues.de.md">Bekannte Probleme</a> &nbsp;·&nbsp;
  <a href="changelog.md">Änderungen</a> &nbsp;·&nbsp;
  <a href="https://discord.gg/fAhHR2DkqN">Discord</a> &nbsp;·&nbsp;
  <a href="../README.md">English</a>
</p>

![Originales Flightdeck-Flugzeugmotiv](../ui/flight-panorama.png)

Flightdeck installiert und startet deine **gekaufte Xbox-PC-/Microsoft-Store-Version
von MSFS 2024 oder 2020** unter Linux über Wine/Proton. Melde dich mit deinem
Microsoft-Konto an, lade das lizenzierte Spiel herunter und starte es über die
native Rust-Oberfläche. Windows, die Xbox-App und eine bestehende MSFS-Installation
sind für die Xbox-PC-Einrichtung nicht erforderlich. Flightdeck erkennt außerdem
bestehende **Steam-Installationen** und verwaltet deren optionale Einrichtung von
Fenix, GSX, Navigraph Hub/Simlink, Orbx Central und MobiFlight;
Spieldownloads, Updates und Kontoanmeldung übernimmt Steam.

**Lade die [neueste stabile Version](https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/latest).**
Launcher, Installer und Updater benötigen kein Python.

## Neu

- **0.3.21:** Verbessert die **Updates**-Seite mit einem 1-Klick-Button
  **Update herunterladen & installieren** für neue MSFS-Versionen, klaren
  Hinweisen, wenn MSFS läuft oder ein ausstehender Spielstand-Hinweis Updates
  sperrt (mit direktem Button **Spielstände öffnen**), einer präzisen
  Statusanzeige oben rechts, Live-Status für den Fenix-Patch auf Updates,
  schnelleren MSFS-Downloads (`--parallel 16` statt `4`) sowie
  Electron-Stabilitätsflags für Navigraph Hub unter Wine/Proton 11.
  [Details](changelog.md#0321--23-december-2026)
- **0.3.20:** Behebt, dass Steam MSFS 2024 bei geöffnetem SayIntentions.AI
  nicht startet (Proton-`waitforexitandrun`-Sperre): ergänzt `exe.xml`-Autostart
  für SayIntentions.AI (inklusive App-spezifischer WebView2-Policy), erlaubt das
  Öffnen und Schließen von SayIntentions.AI in einer bereits laufenden
  MSFS-Sitzung und beendet den ungenutzten `wineserver` sauber beim Schließen.
  [Details](changelog.md#0320--23-december-2026)
- **0.3.19:** Behebt falsche Speicherplatz-Fehlermeldungen und langsame
  Profilkopien bei großen MSFS-Prefixen (z. B. 300+ GB unter Steam): erkennt
  Copy-on-Write-Reflinks auf Btrfs/XFS und schließt große Simulator-Daten
  (`Packages`, `StreamedPackages`, `RollingCache.ccc`) bei SayIntentions.AI- und
  GSX-Kopien auf ext4 aus — inklusive atomarer O(1)-Übergabe und
  absturzgesicherter Wiederherstellung.
  [Details](changelog.md#0319--19-december-2026)
- **0.3.18:** Zeigt die **SayIntentions.AI**-Karte unter **Mods** nun auch für
  Steam-MSFS-Installationen an (zuvor nur bei Xbox-Profilen sichtbar) und
  beendet SayIntentions-Begleitprozesse sauber beim Schließen einer
  Steam-Sitzung.
  [Details](changelog.md#0318--19-december-2026)
- **0.3.17:** Fügt prefix-sichere, experimentelle **SayIntentions.AI**-Unterstützung
  für Xbox und Steam hinzu (`.NET 4.8`, WPF-Schriften, Visual C++, WebView2 und
  Update Hub in einer isolierten Profilkopie mit atomarem Rollback), aktiviert
  standardmäßig schnelle Wine-/Proton-Synchronisierung (NTSYNC, fsync, esync)
  für MSFS, Fenix-Helfer und eigene Proton-Runner (Fallback per
  `FLIGHTDECK_SYNC_MODE=server`), richtet einen verwalteten 16-GiB-Shader-Cache
  für Mesa, NVIDIA, DXVK und VKD3D-Proton ein, reduziert `WINEDEBUG`-Overhead im
  Normalbetrieb (vollständige Kanäle per `FLIGHTDECK_DIAGNOSTIC_LOG=1`), erkennt
  installierte Nexus-Launcher-Runtimes automatisch und zeigt im
  Einrichtungsbereich klare Hinweise zu NVIDIA-Kompatibilitätsmodus und
  DLSS/Frame Generation an.
  [Details](changelog.md#0317--17-december-2026)
- **0.3.16:** Flightdeck repariert defekte MSFS-Spielpaket-, Runner- und
  XDG-Verknüpfungen beim Start und Verbinden automatisch, wenn ein geprüftes
  Spielpaket noch in einem verschobenen Arbeitsordner, einer Rückfallversion
  oder einem internen Updateordner vorhanden ist. Deinstallation und
  **Reparatur** funktionieren nun auch bei fehlendem oder beschädigtem
  Spielpaket, und neue automatische Installationen liegen vollständig im
  Runtime-Ordner ohne versteckten `.flightdeck-install-*`-Ordner.
  [Details](changelog.md#0316--12-december-2026)
- **0.3.15:** Fenix startet wieder zuverlässig, auch wenn ein Prefix noch
  Wines eingebaute `mscoree.dll` enthält (Flightdeck stellt Microsofts geprüfte
  native Loader automatisch wieder her), und Microsoft-Anmeldung sowie
  Downloads funktionieren auch mit unverschlüsseltem `gnome-keyring` (leeres
  Passwort, z. B. Omarchy-Standard). Außerdem Korrekturen für .NET-10-Neustartcodes,
  Fenix-/GSX-/Steam-Fenix-Wiederherstellung, Start-Preflight und systemd-D-Bus-Erkennung.
  [Details](changelog.md#0315--9-december-2026)

Frühere Versionen stehen in der [Änderungsübersicht](changelog.md).

## Loslegen

1. Lade **Flightdeck-Linux-x86_64.tar.gz** aus der
   [neuesten Veröffentlichung](https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/latest),
   entpacke es und öffne **Install Flightdeck.desktop**. Eventuell musst du den
   lokalen Starter im Dateimanager freigeben. Alternativ dort `./install.sh` ausführen.
2. Für Xbox PC: Wähle **MSFS installieren**, die Edition 2024 oder 2020 und einen
   Zielordner. Melde dich über **Anmelden & installieren** mit dem Microsoft-Konto
   an, dem die PC-Version gehört. Für Steam: Installiere die Windows-Version über
   Steam und wähle die erkannte Installation in Flightdeck.
   [Steam einrichten](steam.de.md)
3. Öffne **Flightdeck** über dein Anwendungsmenü und starte den Simulator.
   Auf der Übersicht wechselst du zwischen installierten Editionen. Jede behält
   ihre eigene Runtime, ihr Wine-Profil, ihre Updates und lokalen Spielstände.

**Bazzite:** Im Desktop-Modus installieren. Meldet der Installer einen
symbolischen Link im Pfad, hilft die [Installationsanleitung mit Ausweichlösung](install.md#bazzite-and-symbolic-link-errors).

Du benötigst eine Internetverbindung und eine gekaufte PC-Lizenz. Plane mindestens
**100 GiB freien Speicher** ein, auch für gestreamte Inhalte, Caches und aufbewahrte
Spielversionen. Die angezeigte Größe des Basisspiel-Downloads ist nur ein Teil davon.

Das Binärpaket benötigt Linux x86-64 mit **glibc 2.39+**, Vulkan-Treiber,
einen Wayland- oder X11-Desktop und einen Linux-Secret-Service-Schlüsselbund.
Zur vollständigen Runtime gehören außerdem GTK 3, WebKitGTK 4.1, OpenSSL 3 und
GStreamer Good/Bad/Libav. Der Launcher benötigt außerdem libgcc_s,
libxkbcommon und die Bibliotheken des verwendeten Wayland-/X11-Desktops.
Setup prüft fehlende Voraussetzungen. Die Launcher-Prüfungen auf Ubuntu 24.04,
Debian 13, Fedora 44, Arch Linux und openSUSE Tumbleweed bestanden am
8. Oktober 2026. Der geprüfte Umfang steht in der
[Linux-Testmatrix](install.md#linux-test-matrix).
Diese Containerprüfungen bestätigen keine Simulator- oder Grafiktreiber-Kompatibilität.
[Voraussetzungen und Installationsoptionen](install.md)

Aktualisiere den Launcher über **Updates → Flightdeck** oder den vollständigen
Installer. Bei 0.1.21 und älter, der 0.2.0-Vorschau oder der zurückgezogenen 0.2.0
ist einmal der vollständige Installer nötig. Bestehende Runtimes und Spielstände
bleiben erhalten. [Update und Rollback](install.md#update-and-rollback) ·
[Migration älterer Versionen](rust-transition.md)

## Im Launcher

| Bereich | Funktionen |
| --- | --- |
| **Installation und Updates** | Lizenzierte Downloads, erneute Versuche, Pause/Fortsetzen, Dateiprüfung, vollständige Reparatur und Rollback. [Details](game-updates.md) |
| **Mods** | Community-Ordner verwalten sowie optionale Einrichtung von Fenix, GSX, Navigraph und Orbx im gewählten Profil. [Anleitung](addons.de.md) |
| **Spielstände** | Lokale Backups und automatischer Xbox-Cloud-Abgleich mit Konfliktbehandlung. [Anleitung](cloud-saves.de.md) |
| **Grafik und VR** | Automatische GPU-Einrichtung, NVIDIA-Kompatibilitätsoptionen und optionale OpenXR-Einrichtung. [Grafik](graphics.de.md) · [VR](vr.de.md) |
| **Diagnose** | Ausgewählte Prüfungen und kontrollierbare Problemberichte ohne rohe Spiellogs, Tokens oder Spielstandinhalte. [Anleitung](problem-reports.de.md) |

Die Oberfläche unterstützt Deutsch und Englisch. Der lokale Hintergrunddienst
startet automatisch; kein Terminal muss geöffnet bleiben. Das Schließen von
Flightdeck beendet einen laufenden Simulator nicht. Ein Download lässt sich nach
einem Dienst- oder Linux-Neustart noch nicht wiederaufnehmen.
[Grenzen von Pause/Fortsetzen](download-pause.de.md)

## Kompatibilität

Bestätigt mit 0.3.14 (Spieler und Maintainer, 6. Dezember 2026):

- **MSFS 2024, Xbox PC:** Installation, Lizenzierung und Start bis ins Cockpit
  und zum Abheben auf AMD; Spieler bestätigen die NVIDIA-Darstellung. Ein
  vollständiger isolierter Download aller 28.621 Spieldateien bestand, und
  Deluxe-Inhalte sind seit 0.3.14 lizenziert.
- **MSFS 2020, Xbox PC:** Installation, Updates und Start funktionieren wie
  bei MSFS 2024.
- **PC Game Pass:** Ein Konto mit aktivem PC Game Pass installiert und startet
  MSFS 2024 oder 2020 wie eine gekaufte Version.
- **Steam MSFS 2020/2024:** Erkennung und Start funktionieren. Downloads,
  Updates und Anmeldung übernimmt Steam. [Steam-Anleitung](steam.de.md)
- **Spielstände, Store und Marketplace:** Xbox-Cloud-Abgleich, Store und
  Marketplace im Spiel funktionieren.
- **Fenix A320:** Installation, Cockpit und Anzeigen funktionieren.
- **Weitere Add-ons:** Die Einrichtung von GSX, Navigraph Hub/Simlink, Orbx
  Central und MobiFlight ist experimentell; vollständige Flüge, GSX im Betrieb
  und Hardware-Verbindungen müssen noch bestätigt werden.
  [Add-on-Umfang](addons.de.md#kompatibilität-und-wiederherstellung) ·
  [MobiFlight / WinWing](mobiflight.de.md) ·
  [FliteSim FFBTools, noch nicht veröffentlicht](ffbtools.de.md)

Noch nicht geprüft: alle GPUs und Treiber und echte VR-Headsets. Offen sind unter anderem ein fehlendes oder schwarzes
Startvideo und eine VSync-Bildratenbegrenzung. Vorhandene Dateien bestätigen
weder Aktivierung noch funktionierende Flugzeugsysteme.
[Bekannte Probleme](known-issues.de.md) ·
[Marketplace-Umfang](marketplace-collections.md)

## Community

In der [Flightdeck-Community auf Discord](https://discord.gg/fAhHR2DkqN) kannst du
Fragen stellen, dein Linux-Setup teilen und an Flightdeck mitarbeiten.
Reproduzierbare Fehler bitte über [GitHub Issues](https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/issues) melden.

[Credits und Danksagungen](credits.md) nennen die Mitwirkenden und Projekte
hinter Flightdeck. Im Launcher gibt es außerdem eine eigene **Credits**-Seite.

## Lokale Daten

Flightdeck verwendet Rust mit einer nativen Oberfläche und einer API, die nur
auf Loopback lauscht. Herkunftsprüfungen und ein Sitzungstoken schützen jeden
API-Lesezugriff und jede Aktion. Desktop- und Headless-Clients lesen das Token
aus der nur für den Benutzer zugänglichen `desktop-service.json` im gewählten
Zustandsordner und senden es im Header `X-Flightdeck-Token`. Nicht authentifizierte
Statusabfragen können keine Sitzung initialisieren. Der Launcher enthält keine
Telemetrie und benötigt kein CDN. Microsoft-Anmeldung, Downloads und Online-Inhalte
des Simulators verwenden weiterhin ihre jeweiligen Netzwerkdienste.

Runtime-Dateien, Zugangsdaten, Spielstände und Logs gehören nicht zu Quell- oder
Release-Archiven. Die Oberfläche kann lokale Pfade zeigen; Screenshots vor dem
Teilen prüfen.

## Dokumentation und Entwicklung

Der [Dokumentationsindex](index.md) führt zu Nutzeranleitungen, Entwicklung und
technischen Hintergründen. [BUILDING.md](../BUILDING.md) enthält Build- und
Prüfbefehle, der [Beitragsleitfaden](contributing.md) beschreibt Review und Releases.
Tests verwenden isolierte Beispieldaten. Frühere Versionsmeldungen stehen in der
[Änderungsübersicht](changelog.md); die frühere Python-/Web-Anwendung bleibt in der
Git-Historie verfügbar.

## Lizenz

Launcher, Oberfläche und neue Integrationstools stehen unter [MIT](../LICENSE).
Xodus behält GPL-3.0-only, Wine/GDK-Komponenten LGPL-2.1-or-later. Native Pakete
enthalten Lizenzhinweise und vollständige zugehörige Quellen. Der separat geladene
Runner behält seine eigenen Lizenzen; Manrope steht unter SIL Open Font License 1.1.
[Lizenzhinweise](../compat/THIRD_PARTY_NOTICES.md) · [Paket-Herkunft](binary-release.md)

Flightdeck ist unabhängig und wird nicht von Microsoft, Xbox, Asobo oder den
Upstream-Projekten unterstützt. MSFS-Dateien, kostenpflichtige Add-ons, proprietäre
SDK-Header, Zugangsdaten und Spiellizenzen werden nicht mitgeliefert. Das Titelbild
ist originales Flightdeck-Artwork und kein Simulator-Screenshot.
[Herkunft der Grafiken](artwork.md)
