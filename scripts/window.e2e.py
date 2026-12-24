"""The real window of a test copy: hidden by another program and opened again it shows, and its place survives an end without asking.
   python Security/fast/desk.py python scripts/window.e2e.py <katsudo.exe> <an empty folder>
Only on a desktop nobody sees (desk.py). Data in the folder given; KATSUDO_DEMO=1, so nothing done on this PC is recorded."""
import ctypes, ctypes.wintypes as w, os, pathlib, sqlite3, subprocess, sys, time
exe, S = sys.argv[1], pathlib.Path(sys.argv[2]); data = S/'data'; data.mkdir(parents=True, exist_ok=True)
u = ctypes.WinDLL('user32', use_last_error=True); u.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
EACH = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
u.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]; u.SetWindowPos.argtypes = [w.HWND, w.HWND, *[ctypes.c_int] * 4, w.UINT]
u.CreateWindowExW.restype = w.HWND; u.CreateWindowExW.argtypes = [w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD, *[ctypes.c_int] * 4, w.HWND, w.HANDLE, w.HANDLE, ctypes.c_void_p]
failed = 0
def ok(what, good, more=''):
    global failed; failed += not good; print('ok  ' if good else 'FAIL', what, '' if good else more, flush=True)
def until(seconds, f):
    end = time.monotonic() + seconds
    while True:
        x = f()
        if x or time.monotonic() > end: return x
        time.sleep(.05)
def windows(pid, name):
    out = []
    def one(h, _):
        p, c = w.DWORD(), ctypes.create_unicode_buffer(60); u.GetWindowThreadProcessId(h, ctypes.byref(p)); u.GetClassNameW(h, c, 60)
        if p.value == pid and c.value == name: out.append(h)
        return True
    u.EnumWindows(EACH(one), 0); return out
def start():
    p = subprocess.Popen([exe], env={**os.environ, 'KATSUDO_DATA_DIR': str(data), 'KATSUDO_DEMO': '1', 'KATSUDO_LANG': 'en'})
    h = until(40, lambda: next((h for h in windows(p.pid, 'Tauri Window') if u.IsWindowVisible(h)), None))
    if not h: p.kill(); sys.exit('FAIL no window came')
    return p, h
def place(h): r = w.RECT(); u.GetWindowRect(h, ctypes.byref(r)); return r.left, r.top, r.right - r.left, r.bottom - r.top
class Gui(ctypes.Structure): _fields_ = [('size', w.DWORD), ('flags', w.DWORD), *[(n, w.HWND) for n in ('active', 'focus', 'capture', 'menu', 'moving', 'caret')], ('r', w.RECT)]
def focus(thread): g = Gui(); g.size = ctypes.sizeof(g); u.GetGUIThreadInfo(thread, ctypes.byref(g)); return g.focus
def kept():
    try:
        c = sqlite3.connect(f'file:{(data/"katsudo.db").as_posix()}?mode=ro', uri=True); v = c.execute("SELECT value FROM meta WHERE key = 'setting.window'").fetchone(); c.close()
        return v and tuple(map(int, v[0].split()[:4]))
    except sqlite3.Error: return None

p, h = start()
try:
    # Moved, then left for another window. After that it is ended as a shutdown ends it: without a word.
    its = u.GetWindowThreadProcessId(w.HWND(h), None); ok('it has the keyboard', until(20, lambda: focus(its)))
    x, y, a, b = place(h); u.SetWindowPos(h, None, x + 37, y + 23, a - 40, b - 30, 0x14); want = place(h)
    ok('the window moved', want[:2] == (x + 37, y + 23), f'{want}')
    other = u.CreateWindowExW(0, 'STATIC', 'Another window', 0x10CF0000, 0, 0, 300, 200, None, None, None, None)
    # Windows lets a program take the front from another one only when they share their input.
    me = ctypes.WinDLL('kernel32').GetCurrentThreadId()
    u.AttachThreadInput(me, its, True); u.SetForegroundWindow(w.HWND(other)); u.SetFocus(w.HWND(other)); u.AttachThreadInput(me, its, False)
    ok('its place is kept when it is left', until(10, lambda: kept() == want), f'{kept()} instead of {want}')
finally: p.kill(); p.wait(10)
p, h = start()
try:
    ok('and it opens there again', until(10, lambda: place(h) == want), f'{place(h)} instead of {want}')
    u.ShowWindow(h, 0); ok('another program hides it', not u.IsWindowVisible(h))
    time.sleep(.3)                                                      # what the window library notes about this, it has noted by now
    # "Open Katsudō" beside the clock, the first word of its menu: the same way a second start goes.
    tray = windows(p.pid, 'tray_icon_app'); ok('there is an icon beside the clock', len(tray) == 1)
    for t in tray: u.PostMessageW(t, 0x111, 1000, 0)
    ok('opened again, it shows', until(10, lambda: u.IsWindowVisible(h)))
finally: p.kill(); p.wait(10)
print('FAILED' if failed else 'all passed'); sys.exit(bool(failed))
