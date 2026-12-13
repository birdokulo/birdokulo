// SPDX-License-Identifier: AGPL-3.0-or-later
// A Windows host for DirectComposition: a Win32 window with a composition target, one IDCompositionVisual as its
// root, and the map drawing into the visual through the C ABI (kind 10; wgpu makes a DX12 swap chain for composition
// and sets it as the visual's content), tiles from an archive, the frame read back from the surface and checked
// (../common/host.h). Exits with 77 (skipped) when DirectComposition is not available – a session without a desktop
// compositor, as on some CI runners.
//   composition [--out frame.ppm] <archive.bmap>
// Built and run by run.cmd. C++ only because dcomp.h has no C interface.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include <dcomp.h>

#include <cstdio>
#include <cstring>

#include "host.h"

namespace {

constexpr int kWidth = 512, kHeight = 384;

LRESULT CALLBACK window_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

struct Composition {
    IDCompositionDesktopDevice *device = nullptr;
};

// Window messages, and a commit so the visual's new content is composed.
void between_frames(void *ctx) {
    MSG msg;
    while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    static_cast<Composition *>(ctx)->device->Commit();
}

} // namespace

int main(int argc, char **argv) {
    const char *archive_path = nullptr;
    host_view view = host_default_view();
    for (int i = 1; i < argc; i++) {
        if (std::strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
            view.out = argv[++i];
        } else if (archive_path == nullptr) {
            archive_path = argv[i];
        }
    }
    if (archive_path == nullptr) {
        std::fprintf(stderr, "usage: composition [--out frame.ppm] <archive.bmap>\n");
        return 2;
    }
    host_archive archive;
    if (host_archive_open_file(&archive, archive_path) != 0) return 1;

    HINSTANCE instance = GetModuleHandleW(nullptr);
    WNDCLASSW wc = {};
    wc.lpfnWndProc = window_proc;
    wc.hInstance = instance;
    wc.lpszClassName = L"BirdokuloComposition";
    RegisterClassW(&wc);
    RECT rect = {0, 0, kWidth, kHeight};
    AdjustWindowRect(&rect, WS_OVERLAPPEDWINDOW, FALSE);
    // WS_EX_NOREDIRECTIONBITMAP: the window shows only what DirectComposition composes.
    HWND hwnd = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, wc.lpszClassName, L"birdokulo host (DirectComposition)",
                                WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, rect.right - rect.left,
                                rect.bottom - rect.top, nullptr, nullptr, instance, nullptr);
    if (hwnd == nullptr) {
        host_logf("FAIL: no window (%lu)", GetLastError());
        return 1;
    }
    ShowWindow(hwnd, SW_SHOW);

    Composition composition;
    IDCompositionTarget *target = nullptr;
    IDCompositionVisual2 *visual = nullptr;
    HRESULT hr = DCompositionCreateDevice2(nullptr, __uuidof(IDCompositionDesktopDevice),
                                           reinterpret_cast<void **>(&composition.device));
    if (SUCCEEDED(hr)) hr = composition.device->CreateTargetForHwnd(hwnd, TRUE, &target);
    if (SUCCEEDED(hr)) hr = composition.device->CreateVisual(&visual);
    if (SUCCEEDED(hr)) hr = target->SetRoot(visual);
    if (SUCCEEDED(hr)) hr = composition.device->Commit();
    if (FAILED(hr)) {
        host_logf("SKIP: DirectComposition is not available here (0x%08lx)", static_cast<unsigned long>(hr));
        host_archive_close(&archive);
        return 77;
    }
    host_logf("surface: composition visual, %d x %d", kWidth, kHeight);

    // IDCompositionVisual2 derives from IDCompositionVisual: the same object is what kind 10 takes.
    IDCompositionVisual *handle = visual;
    BirdokuloMap *map = birdokulo_map_new_for_surface(nullptr, 10, handle, nullptr, kWidth, kHeight, 1.0, 14);
    int failed = 1;
    if (map == nullptr) {
        host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(nullptr),
                  birdokulo_map_error_text(nullptr));
    } else {
        view.between_frames = between_frames;
        view.ctx = &composition;
        failed = host_run(map, &archive, view);
        birdokulo_map_free(map);
    }
    visual->Release();
    target->Release();
    composition.device->Release();
    DestroyWindow(hwnd);
    host_archive_close(&archive);
    return failed;
}
