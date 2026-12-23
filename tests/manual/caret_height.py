"""Measure caret geometry using hidden controls on Windows 11.

Run with python tests/manual/caret_height.py. Each JSON line includes a client
rectangle as [x, y, width, height]. No real application receives input.
For the separate synthetic frame test, run
cargo test --test control_suite review_caret_height_in_frame_pixels_149 -- --nocapture
"""

import ctypes as ct
from ctypes import wintypes as win
import json
import sys

if sys.platform != "win32":
    raise SystemExit("This probe needs Windows.")

user = ct.WinDLL("user32", use_last_error=True)
gdi = ct.WinDLL("gdi32", use_last_error=True)
kernel = ct.WinDLL("kernel32", use_last_error=True)
rich_edit = ct.WinDLL("msftedit.dll")  # Registers RICHEDIT50W.
WM_SETFOCUS, WM_KILLFOCUS, WM_SETFONT = 7, 8, 0x30
EM_GETZOOM, EM_SETZOOM = 0x400 + 224, 0x400 + 225
WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW = 0x08000000, 0x80
WS_POPUP, ES_MULTILINE = 0x80000000, 4


class GuiThreadInfo(ct.Structure):
    _fields_ = [
        ("size", win.DWORD), ("flags", win.DWORD),
        ("active", win.HWND), ("focus", win.HWND), ("capture", win.HWND),
        ("menu", win.HWND), ("move", win.HWND), ("caret", win.HWND),
        ("rect", win.RECT),
    ]


def api(lib, name, result, *args):
    func = getattr(lib, name)
    func.argtypes = args
    func.restype = result
    return func


set_dpi = api(user, "SetThreadDpiAwarenessContext", win.HANDLE, win.HANDLE)
create = api(
    user, "CreateWindowExW", win.HWND, win.DWORD, win.LPCWSTR, win.LPCWSTR,
    win.DWORD, ct.c_int, ct.c_int, ct.c_int, ct.c_int, win.HWND, win.HMENU,
    win.HINSTANCE, ct.c_void_p,
)
destroy = api(user, "DestroyWindow", win.BOOL, win.HWND)
visible = api(user, "IsWindowVisible", win.BOOL, win.HWND)
send = api(user, "SendMessageW", ct.c_ssize_t, win.HWND, win.UINT, ct.c_size_t, ct.c_ssize_t)
font = api(gdi, "CreateFontW", win.HANDLE, *([ct.c_int] * 5), *([win.DWORD] * 8), win.LPCWSTR)
delete = api(gdi, "DeleteObject", win.BOOL, win.HANDLE)
info = api(user, "GetGUIThreadInfo", win.BOOL, win.DWORD, ct.POINTER(GuiThreadInfo))
thread_id = api(kernel, "GetCurrentThreadId", win.DWORD)


def sample(hwnd):
    obj = GuiThreadInfo()
    obj.size = ct.sizeof(obj)
    if not info(thread_id(), ct.byref(obj)):
        raise ct.WinError(ct.get_last_error())
    if obj.caret != hwnd:
        return None
    r = obj.rect
    return [r.left, r.top, r.right - r.left, r.bottom - r.top]


def set_zoom(hwnd, percent):
    num, den = ct.c_int(), ct.c_int()
    if not send(hwnd, EM_SETZOOM, percent, 100):
        raise RuntimeError("RichEdit rejected the zoom level")
    if not send(hwnd, EM_GETZOOM, ct.addressof(num), ct.addressof(den)):
        raise RuntimeError("Cannot read back RichEdit zoom")
    if not den.value or num.value * 100 != percent * den.value:
        raise RuntimeError("RichEdit zoom did not match the requested value")


def measure(kind, px, zoom=None):
    hwnd = create(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, kind, "", WS_POPUP | ES_MULTILINE,
        20, 20, 700, 320, None, None, None, None,
    )
    if not hwnd:
        raise ct.WinError(ct.get_last_error())
    face = None
    try:
        face = font(px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, "Consolas")
        if not face:
            raise RuntimeError("Cannot create test font")
        send(hwnd, WM_SETFONT, face, 0)
        if zoom is not None:
            set_zoom(hwnd, zoom)
        # Ask only our hidden control to create its caret, without SetFocus.
        send(hwnd, WM_SETFOCUS, 0, 0)
        try:
            rect = sample(hwnd)
            if visible(hwnd) or not rect or rect != sample(hwnd):
                raise RuntimeError(f"Missing or unstable hidden caret in {kind}")
        finally:
            send(hwnd, WM_KILLFOCUS, 0, 0)
        return dict(kind=kind, zoom_pct=zoom, requested_px=px, caret=rect,
                    released=sample(hwnd) is None)
    finally:
        destroy(hwnd)
        if face:
            delete(face)


def main():
    previous = set_dpi(-4)  # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
    if not previous:
        raise ct.WinError(ct.get_last_error())
    try:
        for kind in ["EDIT", "RICHEDIT50W"]:
            for px in [32, 45, 47, 48, 49, 50, 52, 56, 64]:
                print(json.dumps(measure(kind, px)))
        for px in [49, 50]:
            for zoom in [90, 95, 100, 125, 150, 200]:
                print(json.dumps(measure("RICHEDIT50W", px, zoom)))
    finally:
        set_dpi(previous)


if __name__ == "__main__":
    main()
