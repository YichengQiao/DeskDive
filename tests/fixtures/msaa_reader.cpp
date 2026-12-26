// DeskDive #255, isolated Win32 MSAA test. Build with the Windows SDK and MSVC.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <ole2.h>
#include <initguid.h>
#include <oleacc.h>
#include <cstdio>
#include <cstdint>
#include <cstdlib>
#include <string>
#include <vector>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")
#pragma comment(lib, "oleacc.lib")
#pragma comment(lib, "uuid.lib")

static constexpr wchar_t klass[] = L"DeskDive.Layer";
static constexpr wchar_t const* labels[] = {
    L"", L"Откройте настройки", L"保存更改 \U0001F4BE", L"Шаг 3 — 完成 \U0001F44D",
    L"Откройте настройки\n保存更改 \U0001F4BE\nШаг 3 — 完成 \U0001F44D"
};
static void check(bool ok, const char* what) {
    if (!ok) {
        std::fprintf(stderr, "probe failed: %s\n", what);
        std::exit(2);
    }
}
static void hrcheck(HRESULT h, const char* what) {
    if (FAILED(h)) {
        std::fprintf(stderr, "%s HRESULT=0x%08lx\n", what, static_cast<unsigned long>(h));
        std::exit(3);
    }
}
static HWND subject;
static std::vector<LONG> received;
static unsigned foregroundHits;
static void CALLBACK eventHandler(HWINEVENTHOOK, DWORD event, HWND h, LONG object,
                                  LONG child, DWORD, DWORD) {
    if (h != subject) return;
    if (event == EVENT_SYSTEM_FOREGROUND) ++foregroundHits;
    if (event == EVENT_OBJECT_LIVEREGIONCHANGED && child == CHILDID_SELF)
        received.push_back(object);
}
static void pump(DWORD duration) {
    const auto start = GetTickCount64();
    while (true) {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        const auto elapsed = GetTickCount64() - start;
        if (elapsed >= duration) break;
        MsgWaitForMultipleObjects(0, nullptr, FALSE, duration - static_cast<DWORD>(elapsed), QS_ALLINPUT);
    }
}

// Classify only synthetic names. Never print accessible text or screenshots.
static int nameAt(LONG object, bool viaEvent, IAccessible* cached = nullptr) {
    IAccessible* acc = nullptr;
    VARIANT child{};
    if (cached) {
        acc = cached;
        acc->AddRef();
        child.vt = VT_I4;
        child.lVal = CHILDID_SELF;
    } else if (viaEvent) {
        hrcheck(AccessibleObjectFromEvent(subject, object, CHILDID_SELF, &acc, &child), "from event");
    } else {
        hrcheck(AccessibleObjectFromWindow(subject, object, IID_IAccessible,
            reinterpret_cast<void**>(&acc)), "from window");
        child.vt = VT_I4;
        child.lVal = CHILDID_SELF;
    }
    check(acc != nullptr, "accessible object");
    BSTR value = nullptr;
    HRESULT hr = acc->get_accName(child, &value);
    acc->Release();
    VariantClear(&child);
    hrcheck(hr, "get_accName");
    std::wstring name(value ? value : L"", SysStringLen(value));
    SysFreeString(value);
    for (int i = 0; i < 5; ++i) if (name == labels[i]) return i;
    return -1;
}

static int reader(DWORD pid, HWND h) {
    DWORD owner = 0;
    wchar_t found[128]{};
    GetWindowThreadProcessId(h, &owner);
    GetClassNameW(h, found, 128);
    check(pid != GetCurrentProcessId() && pid == owner && std::wstring(found) == klass, "fixture identity");
    check((GetWindowLongW(h, GWL_STYLE) & WS_DISABLED) != 0 &&
        (GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_NOACTIVATE) != 0, "passive layer");
    subject = h;
    auto watch = [pid](DWORD event) {
        return SetWinEventHook(event, event, nullptr, eventHandler, pid, 0, WINEVENT_OUTOFCONTEXT);
    };
    auto changes = watch(EVENT_OBJECT_LIVEREGIONCHANGED);
    auto focus = watch(EVENT_SYSTEM_FOREGROUND);
    check(changes && focus, "hooks");
    IAccessible* cached = nullptr;
    hrcheck(AccessibleObjectFromWindow(h, static_cast<DWORD>(OBJID_CLIENT), IID_IAccessible,
        reinterpret_cast<void**>(&cached)), "cache client before first annotation");
    std::puts("listening");
    char line[40];
    while (std::fgets(line, sizeof line, stdin)) {
        if (line[0] == 'q') break;
        pump(160);
        // Read after delivery, like a consumer handling a backlog. The callback
        // records object IDs only. These events do not carry label strings.
        std::string names;
        for (LONG id : received) {
            check(id == OBJID_CLIENT || id == OBJID_WINDOW, "unexpected event");
            int index = nameAt(OBJID_CLIENT, true);
            check(index >= 0, "unknown name");
            names += static_cast<char>('0' + index);
        }
        std::printf("sample %zu %ld %d %d %d %d %u %d %s\n", received.size(),
            received.empty() ? 999L : received.back(),
            nameAt(OBJID_WINDOW, true), nameAt(OBJID_CLIENT, true),
            nameAt(OBJID_WINDOW, false), nameAt(OBJID_CLIENT, false), foregroundHits,
            nameAt(OBJID_CLIENT, false, cached), names.empty() ? "-" : names.c_str());
        received.clear();
    }
    cached->Release();
    check(UnhookWinEvent(changes) && UnhookWinEvent(focus), "unhook");
    return 0;
}
int wmain(int argc, wchar_t** argv) {
    std::setvbuf(stdout, nullptr, _IONBF, 0);
    hrcheck(CoInitializeEx(nullptr, COINIT_MULTITHREADED), "COM");
    int rc = 1;
    if (argc == 4 && std::wstring(argv[1]) == L"reader")
        rc = reader(std::wcstoul(argv[2], nullptr, 10),
            reinterpret_cast<HWND>(static_cast<uintptr_t>(std::wcstoull(argv[3], nullptr, 10))));
    CoUninitialize();
    return rc;
}
