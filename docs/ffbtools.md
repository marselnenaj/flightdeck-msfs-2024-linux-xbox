# FliteSim FFBTools (CLS-60)

[Deutsche Anleitung](ffbtools.de.md)

The experimental **Mods → FliteSim FFBTools** integration runs FliteSim's official
Windows app in the selected Xbox or Steam MSFS 2020/2024 profile. FFBTools drives
force-feedback yokes such as the CLS-60 over USB HID and reads flight data through
SimConnect, so it has to share the simulator's Windows profile.

1. Select the correct simulator installation and close MSFS and its companion apps.
2. Choose **Install FFBTools**. Flightdeck downloads FFBTools **3.4.7** from
   FliteSim, verifies its size and SHA-256, and adds the FliteSim devices to this
   profile's HID allowlist after saving a registry backup. It also replaces
   FFBTools' `hidapi.dll` with a build that works under Wine and keeps a backup
   ([details](../compat/ffbtools/README.md)).
3. Allow device access in Linux as described below, then connect the yoke.
4. Choose **Open FFBTools** and check that the yoke is detected. Assign the yoke's
   axes in the simulator as FliteSim describes in its
   [MSFS setup guide](https://help.flitesim.com/en/articles/9962919-how-to-setup-cls-60-120-in-microsoft-flight-simulator-2020-2024).

Optional **Start FFBTools with MSFS** manages only this profile's startup entry.
Your FFBTools profiles are stored in the Windows profile under
`AppData/Local/FliteSim/FFBTools` and are never changed by Flightdeck.

**Update yoke firmware on Windows.** An interrupted or misdirected firmware update
can disable the yoke, and flashing through Wine has not been tested.

## Linux device access

If the card reports that Linux denies access, create
`/etc/udev/rules.d/70-flightdeck-flitesim.rules` with an administrator editor:

```udev
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="572c|573[2-9a-e]", TAG+="uaccess"
```

Reload the rules with `sudo udevadm control --reload-rules`, reconnect the yoke
and refresh the status. FliteSim uses STMicroelectronics' shared USB vendor ID, so
the rule names the product IDs instead of opening every STM32 device.

## Tested scope

With a real CLS-60 (firmware 3.2.0) in the Xodus runner's Wine 11, FFBTools 3.4.7
detects the yoke and follows its movement, exchanging about 300 position reports a
second. The HID allowlist is changed only for the exact verified `winebus.sys`;
another runner is reported and left alone. Force feedback in the simulator, the
SimConnect connection and other FliteSim devices still need testing.
