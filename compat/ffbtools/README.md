# FFBTools HID compatibility payload

FFBTools 3.4.7 talks to FliteSim devices through its bundled `hidapi.dll`, an
unmodified build of [hidapi 0.14.0](https://github.com/libusb/hidapi/tree/hidapi-0.14.0).
Flightdeck downloads FFBTools from FliteSim and replaces only this file with a
**modified** build of the same version. hidapi is used under its BSD-style license,
reproduced in `HIDAPI-LICENSE.txt`.

`hidapi-wine.patch` changes `windows/hid.c` in two places:

- **Interface number.** hidapi reads it only when the parent device's compatible IDs
  name `USB`. Wine names that bus `WINEBUS`, so every interface is reported as `-1`
  and FFBTools ignores the yoke, whose control channel is interface 1. The patch
  falls back to the `&MI_` token that Wine keeps in the interface path.
- **Pending reads.** After a timeout hidapi leaves the overlapped read running for
  the next call. FFBTools starts one on its setup thread, which then exits. Under
  Wine the event is then signalled while the result stays pending, so the next read
  waits forever: the yoke is listed, but position and force feedback never run. The
  patch cancels the read on timeout and returns a report that arrived meanwhile.
  Reports that arrive between two reads are queued by the HID class driver.

## Process name

FFBTools reports MSFS as connected only while a process with the simulator's
executable name exists, even if SimConnect already works. The Xodus runner starts
the Xbox edition from an inherited file, and its process then has no name. When
FFBTools starts with the simulator, Flightdeck runs `sim-name.exe`, built from
`sim-name.c` (MIT), under that name beside the game and ends it with the game. It
only sleeps. Steam installations do not use it.

## Graphics libraries

Qt's window plugin needs `libvkd3d-1.dll`, `libvkd3d-shader-1.dll` and
`libvkd3d-utils-1.dll` through Wine's Direct3D. Proton puts them in `system32` of
its own profiles; the Xbox edition's profile lacks them, and FFBTools then ends with
"no Qt platform plugin could be initialized". Flightdeck copies the missing files
from the selected runner into FFBTools' folder, never into `system32`.

## Build

The pins are in `../ffbtools.lock.json`. `flightdeck-tools ffbtools-build` takes
`--sources`, `--work` and `--output`; `--download` fetches only the pinned hidapi
source archive. It checks the source, patch and patched file, builds twice and
requires the pinned results. Use Ubuntu 24.04's `gcc-mingw-w64-x86-64`; users need
no compiler.

At runtime only the exact original DLL is replaced, after a backup in the
installation's `private/ffbtools-hid-backup`. Any other version is left unchanged.
