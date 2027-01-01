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

**FFBTools mit MSFS starten** verwaltet nur den Starteintrag dieses Profils. Deine
FFBTools-Profile liegen im Windows-Profil unter `AppData/Local/FliteSim/FFBTools`
und werden von Flightdeck nie verändert.

**Yoke-Firmware unter Windows aktualisieren.** Ein abgebrochenes oder fehlerhaftes
Firmware-Update kann den Yoke unbrauchbar machen; das Flashen über Wine ist nicht
getestet.

## Gerätezugriff unter Linux

Meldet die Karte fehlende Rechte, lege mit einem Administrator-Editor
`/etc/udev/rules.d/70-flightdeck-flitesim.rules` an:

```udev
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="572c|573[2-9a-e]", TAG+="uaccess"
```

Regeln mit `sudo udevadm control --reload-rules` neu laden, den Yoke neu verbinden
und den Status aktualisieren. FliteSim verwendet die gemeinsame USB-Hersteller-ID
von STMicroelectronics. Die Regel nennt deshalb die Produkt-IDs, statt jedes
STM32-Gerät freizugeben.

## Getesteter Umfang

Mit einem echten CLS-60 (Firmware 3.2.0) im Wine 11 des Xodus-Runners erkennt
FFBTools 3.4.7 den Yoke und folgt seinen Bewegungen mit rund 300 Positionsmeldungen
pro Sekunde. Die HID-Liste wird nur beim genau geprüften `winebus.sys` geändert;
andere Runner werden gemeldet und bleiben unverändert. Force Feedback im Simulator,
die SimConnect-Verbindung und weitere FliteSim-Geräte müssen noch geprüft werden.
