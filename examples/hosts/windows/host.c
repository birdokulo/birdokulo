// SPDX-License-Identifier: AGPL-3.0-or-later
// A Windows host without an SDK: a Win32 window, the map drawing into it through the C ABI (kind 5, the HWND, with the
// HINSTANCE as display), tiles from an archive, the frame read back from the surface and checked (../common/host.h).
// Then the window's content is captured with PrintWindow and checked too, for information: without a desktop
// compositor (a service session, as on hosted CI runners) a flip-model swap chain may not show in it.
//   host [--out frame.ppm] <archive.bmap> [lon lat zoom]
// Built and run by run.cmd.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "host.h"

enum { WIDTH = 512, HEIGHT = 384 };

static LRESULT CALLBACK window_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

static void pump(void *ctx) {
    (void)ctx;
    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

// The window's content as the system composes it (PW_RENDERFULLCONTENT), checked like the read-back.
static void check_print_window(HWND hwnd, uint32_t background) {
    HDC screen = GetDC(hwnd);
    HDC dc = CreateCompatibleDC(screen);
    BITMAPINFO info;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = WIDTH;
    info.bmiHeader.biHeight = -HEIGHT; // top-down
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    void *bits = NULL;
    HBITMAP bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &bits, NULL, 0);
    HGDIOBJ old = SelectObject(dc, bitmap);
    BOOL printed = PrintWindow(hwnd, dc, PW_CLIENTONLY | 2 /* PW_RENDERFULLCONTENT */);
    GdiFlush();
    if (!printed || bits == NULL) {
        host_logf("PrintWindow: failed (%lu) - not counted", GetLastError());
    } else {
        uint8_t *bgrx = bits;
        for (size_t i = 0; i < (size_t)WIDTH * HEIGHT; i++) {
            uint8_t b = bgrx[4 * i];
            bgrx[4 * i] = bgrx[4 * i + 2];
            bgrx[4 * i + 2] = b;
            bgrx[4 * i + 3] = 255;
        }
        host_logf("the window's content, from PrintWindow (for information, not counted):");
        host_check_pixels(bgrx, WIDTH, HEIGHT, background);
    }
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    ReleaseDC(hwnd, screen);
}

int main(int argc, char **argv) {
    const char *archive_path = NULL;
    host_view view = host_default_view();
    int rest = 0;
    double numbers[3];
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
            view.out = argv[++i];
        } else if (archive_path == NULL) {
            archive_path = argv[i];
        } else if (rest < 3) {
            numbers[rest++] = atof(argv[i]);
        }
    }
    if (archive_path == NULL || (rest != 0 && rest != 3)) {
        fprintf(stderr, "usage: host [--out frame.ppm] <archive.bmap> [lon lat zoom]\n");
        return 2;
    }
    if (rest == 3) {
        view.lon = numbers[0];
        view.lat = numbers[1];
        view.zoom = numbers[2];
    }
    host_archive archive;
    if (host_archive_open_file(&archive, archive_path) != 0) return 1;

    HINSTANCE instance = GetModuleHandleW(NULL);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = window_proc;
    wc.hInstance = instance;
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.lpszClassName = L"BirdokuloHost";
    RegisterClassW(&wc);
    RECT rect = {0, 0, WIDTH, HEIGHT};
    AdjustWindowRect(&rect, WS_OVERLAPPEDWINDOW, FALSE);
    HWND hwnd = CreateWindowExW(0, wc.lpszClassName, L"birdokulo host (HWND)", WS_OVERLAPPEDWINDOW, CW_USEDEFAULT,
                                CW_USEDEFAULT, rect.right - rect.left, rect.bottom - rect.top, NULL, NULL, instance,
                                NULL);
    if (hwnd == NULL) {
        host_logf("FAIL: no window (%lu)", GetLastError());
        return 1;
    }
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    pump(NULL);
    host_logf("surface: hwnd, %d x %d", WIDTH, HEIGHT);

    BirdokuloMap *map = birdokulo_map_new_for_surface(NULL, 5, hwnd, instance, WIDTH, HEIGHT, 1.0, 14);
    int failed = 1;
    if (map == NULL) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(NULL),
                  birdokulo_map_error_text(NULL));
    } else {
        view.between_frames = pump;
        failed = host_run(map, &archive, view);
        if (!failed) check_print_window(hwnd, birdokulo_map_theme_info(map, 0));
        birdokulo_map_free(map);
    }
    DestroyWindow(hwnd);
    host_archive_close(&archive);
    return failed;
}
