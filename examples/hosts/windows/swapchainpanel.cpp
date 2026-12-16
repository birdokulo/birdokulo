// SPDX-License-Identifier: AGPL-3.0-or-later
// A Windows host for a XAML SwapChainPanel (kind 9), the smallest there is: a Win32 window hosting system XAML
// (Windows.UI.Xaml, the panel UWP apps use) through a XAML island, a SwapChainPanel as the island's content, and the
// map drawing into it through the C ABI – wgpu makes a DX12 swap chain for composition and hands it to the panel
// with ISwapChainPanelNative::SetSwapChain. Tiles from an archive, the frame read back from the surface and checked
// (../common/host.h). C++/WinRT with headers made from the Windows SDK's metadata by its own cppwinrt.exe – no NuGet
// package, no app package. Exits with 77 (skipped) when XAML cannot be hosted in this session.
//   swapchainpanel [--out frame.ppm] <archive.bmap>
// Built and run by run.cmd. WinUI 3's panel (Microsoft.UI.Xaml, Windows App SDK) is not covered (docs/map.md).
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <unknwn.h>

#include <windows.ui.xaml.hosting.desktopwindowxamlsource.h>
#include <windows.ui.xaml.media.dxinterop.h>

// windows.h defines GetCurrentTime as a macro; the XAML projection has a method of that name (warning C4002).
#undef GetCurrentTime

#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.UI.Xaml.Controls.h>
#include <winrt/Windows.UI.Xaml.Hosting.h>
#include <winrt/Windows.UI.Xaml.h>

#include <cstdio>
#include <cstring>

#include "host.h"

namespace xaml = winrt::Windows::UI::Xaml;

namespace {

constexpr int kWidth = 512, kHeight = 384;

LRESULT CALLBACK window_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

// Window messages – XAML lays out and composes the panel's content from them.
void between_frames(void *) {
    MSG msg;
    while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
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
        std::fprintf(stderr, "usage: swapchainpanel [--out frame.ppm] <archive.bmap>\n");
        return 2;
    }
    host_archive archive;
    if (host_archive_open_file(&archive, archive_path) != 0) return 1;

    HINSTANCE instance = GetModuleHandleW(nullptr);
    WNDCLASSW wc = {};
    wc.lpfnWndProc = window_proc;
    wc.hInstance = instance;
    wc.lpszClassName = L"BirdokuloSwapChainPanel";
    RegisterClassW(&wc);
    RECT rect = {0, 0, kWidth, kHeight};
    AdjustWindowRect(&rect, WS_OVERLAPPEDWINDOW, FALSE);
    HWND hwnd = CreateWindowExW(0, wc.lpszClassName, L"birdokulo host (SwapChainPanel)", WS_OVERLAPPEDWINDOW,
                                CW_USEDEFAULT, CW_USEDEFAULT, rect.right - rect.left, rect.bottom - rect.top, nullptr,
                                nullptr, instance, nullptr);
    if (hwnd == nullptr) {
        host_logf("FAIL: no window (%lu)", GetLastError());
        return 1;
    }
    ShowWindow(hwnd, SW_SHOW);

    int failed = 1;
    try {
        winrt::init_apartment(winrt::apartment_type::single_threaded);
        // XAML on this thread, and an island in the window to show it.
        xaml::Hosting::WindowsXamlManager manager = nullptr;
        xaml::Hosting::DesktopWindowXamlSource source = nullptr;
        HWND island = nullptr;
        try {
            manager = xaml::Hosting::WindowsXamlManager::InitializeForCurrentThread();
            source = xaml::Hosting::DesktopWindowXamlSource();
            auto native = source.as<IDesktopWindowXamlSourceNative>();
            winrt::check_hresult(native->AttachToWindow(hwnd));
            winrt::check_hresult(native->get_WindowHandle(&island));
        } catch (winrt::hresult_error const &e) {
            host_logf("SKIP: XAML cannot be hosted here (0x%08lx): %ls", static_cast<unsigned long>(e.code()),
                      e.message().c_str());
            host_archive_close(&archive);
            return 77;
        }
        SetWindowPos(island, nullptr, 0, 0, kWidth, kHeight, SWP_SHOWWINDOW);
        xaml::Controls::SwapChainPanel panel;
        panel.Width(kWidth);
        panel.Height(kHeight);
        source.Content(panel);
        between_frames(nullptr);
        host_logf("surface: SwapChainPanel (XAML island), %d x %d", kWidth, kHeight);

        // Kind 9 takes the panel's ISwapChainPanelNative (wgpu calls SetSwapChain on it, on this – the UI – thread).
        auto panel_native = panel.as<ISwapChainPanelNative>();
        BirdokuloMap *map =
            birdokulo_map_new_for_surface(nullptr, 9, panel_native.get(), nullptr, kWidth, kHeight, 1.0, 14);
        if (map == nullptr) {
            host_logf("FAIL: no map for the surface: error %u: %s", birdokulo_map_error(nullptr),
                      birdokulo_map_error_text(nullptr));
        } else {
            view.between_frames = between_frames;
            failed = host_run(map, &archive, view);
            birdokulo_map_free(map);
        }
        source.Close();
        manager.Close();
    } catch (winrt::hresult_error const &e) {
        host_logf("FAIL: 0x%08lx: %ls", static_cast<unsigned long>(e.code()), e.message().c_str());
        failed = 1;
    }
    DestroyWindow(hwnd);
    host_archive_close(&archive);
    return failed;
}
