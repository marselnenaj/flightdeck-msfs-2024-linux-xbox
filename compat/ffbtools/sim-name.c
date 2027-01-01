/* SPDX-License-Identifier: MIT
   FFBTools reports the simulator as connected only while a process with its
   executable name exists. The Xodus runner starts the Xbox edition from an
   inherited file, which leaves that name empty. Flightdeck starts this idle
   program under the expected name beside the game and ends it with the game. */
#include <windows.h>

int WINAPI WinMain(HINSTANCE instance, HINSTANCE previous, LPSTR arguments, int show) {
    (void)instance; (void)previous; (void)arguments; (void)show;
    Sleep(INFINITE);
    return 0;
}
