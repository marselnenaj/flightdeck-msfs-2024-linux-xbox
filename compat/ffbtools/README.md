# FFBTools HID compatibility payload

FFBTools 3.4.7 talks to FliteSim devices through its bundled `hidapi.dll`, an
unmodified build of [hidapi 0.14.0](https://github.com/libusb/hidapi/tree/hidapi-0.14.0).
Flightdeck downloads FFBTools from FliteSim and replaces only this DLL with a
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

The pins are in `../ffbtools.lock.json`. `flightdeck-tools ffbtools-build` takes
`--sources`, `--work` and `--output`; `--download` fetches only the pinned hidapi
source archive. It checks the source, patch and patched file, builds twice and
requires the pinned result. Use Ubuntu 24.04's `gcc-mingw-w64-x86-64`; users need
no compiler.

At runtime only the exact original DLL is replaced, after a backup in the
installation's `private/ffbtools-hid-backup`. Any other version is left unchanged.
