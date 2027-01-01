# FliteSim FFBTools (CLS-60)

[English instructions](ffbtools.md)

Die experimentelle Integration **Mods → FliteSim FFBTools** startet FliteSims
offizielle Windows-App im gewählten Xbox- oder Steam-Profil von MSFS 2020/2024.
FFBTools steuert Force-Feedback-Yokes wie den CLS-60 über USB-HID und liest
Flugdaten über SimConnect. Deshalb muss es das Windows-Profil des Simulators
mitverwenden.

1. Die richtige Simulator-Installation wählen, MSFS und Begleitprogramme schließen.
2. **FFBTools installieren** wählen. Flightdeck lädt FFBTools **3.4.7** von
   FliteSim, prüft Größe und SHA-256 und ergänzt nach einer Registry-Sicherung die
   HID-Geräteliste dieses Profils um die FliteSim-Geräte. Außerdem ersetzt es die
   `hidapi.dll` von FFBTools durch eine unter Wine funktionierende Version und
   behält eine Sicherung ([Details auf Englisch](../compat/ffbtools/README.md)).
3. Den Gerätezugriff unter Linux wie unten beschrieben freigeben und den Yoke
   anschließen.
4. **FFBTools öffnen** wählen und prüfen, ob der Yoke erkannt wird. Die Achsen im
   Simulator nach FliteSims
   [MSFS-Anleitung](https://help.flitesim.com/en/articles/9962919-how-to-setup-cls-60-120-in-microsoft-flight-simulator-2020-2024)
   zuweisen.

Mit **FFBTools mit MSFS starten** öffnet der Simulator FFBTools selbst; Flightdeck
öffnet es nur, solange MSFS geschlossen ist. Verwaltet wird nur der Starteintrag
dieses Profils. Bei der Xbox-Version startet Flightdeck dann zusätzlich ein kleines,
untätiges Programm mit dem Namen des Simulators, weil FFBTools MSFS sonst als
getrennt meldet ([Details auf Englisch](../compat/ffbtools/README.md#process-name)). Deine
FFBTools-Profile liegen im Windows-Profil unter `AppData/Local/FliteSim/FFBTools`
und werden von Flightdeck nie verändert.

**Yoke-Firmware unter Windows aktualisieren.** Ein abgebrochenes oder fehlerhaftes
Firmware-Update kann den Yoke unbrauchbar machen; das Flashen über Wine ist nicht
getestet.

## Gerätezugriff unter Linux

Meldet die Karte fehlende Rechte, dort **Befehl kopieren** wählen, den Befehl
einmal in einem Terminal ausführen. Er fragt nach deinem Administratorpasswort, legt
eine udev-Regel an und wendet sie auf den angeschlossenen Yoke an. Bleibt der Hinweis
stehen, den Yoke neu verbinden:

```sh
echo 'SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="572c|573[2-9a-e]", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-flightdeck-flitesim.rules >/dev/null && sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change
```

FliteSim verwendet die gemeinsame USB-Hersteller-ID von STMicroelectronics. Die
Regel nennt deshalb die Produkt-IDs, statt jedes STM32-Gerät freizugeben. Flightdeck
ändert Geräterechte nie selbst.

## Getesteter Umfang

Mit einem echten CLS-60 (Firmware 3.2.0) im Wine 11 des Xodus-Runners erkennt
FFBTools 3.4.7 den Yoke und folgt seinen Bewegungen mit rund 300 Positionsmeldungen
pro Sekunde. Die HID-Liste wird nur beim genau geprüften `winebus.sys` geändert;
andere Runner werden gemeldet und bleiben unverändert. In der Xbox-Version von
MSFS 2024 verbindet sich FFBTools mit einer C172 mit dem Simulator; der Yoke bewegt
die Steuerung im Cockpit, hält seine Trimmung und wird mit der Geschwindigkeit
schwerer. Auch die Einrichtung von Grund auf und der Autostart funktionieren dort:
FFBTools öffnet sich mit dem Simulator, verbindet sich und wird mit ihm geschlossen.
MSFS 2020, Steam und weitere FliteSim-Geräte müssen noch geprüft werden.
