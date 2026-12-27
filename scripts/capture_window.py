import ctypes, ctypes.wintypes as w, subprocess, time, os, sys
from PIL import Image

user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32

class RECT(ctypes.Structure):
    _fields_ = [('left', w.LONG), ('top', w.LONG), ('right', w.LONG), ('bottom', w.LONG)]

class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [('biSize', w.DWORD), ('biWidth', w.LONG), ('biHeight', w.LONG), ('biPlanes', w.WORD),
                ('biBitCount', w.WORD), ('biCompression', w.DWORD), ('biSizeImage', w.DWORD),
                ('biXPelsPerMeter', w.LONG), ('biYPelsPerMeter', w.LONG), ('biClrUsed', w.DWORD),
                ('biClrImportant', w.DWORD)]

class BITMAPINFO(ctypes.Structure):
    _fields_ = [('bmiHeader', BITMAPINFOHEADER), ('bmiColors', w.DWORD * 3)]


def find_hwnd_for_pid(pid):
    found = []
    WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, w.HWND, w.LPARAM)
    def cb(hwnd, lparam):
        p = w.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value == pid and user32.IsWindowVisible(hwnd):
            length = user32.GetWindowTextLengthW(hwnd)
            if length > 0:
                buf = ctypes.create_unicode_buffer(length + 1)
                user32.GetWindowTextW(hwnd, buf, length + 1)
                if 'JavDB' in buf.value:
                    found.append(hwnd)
        return True
    user32.EnumWindows(WNDENUMPROC(cb), 0)
    return found[0] if found else 0


def grab(hwnd, outpath):
    rc = RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rc))
    W, H = rc.right - rc.left, rc.bottom - rc.top
    hdc_win = user32.GetWindowDC(hwnd)
    hdc_mem = gdi32.CreateCompatibleDC(hdc_win)
    hbmp = gdi32.CreateCompatibleBitmap(hdc_win, W, H)
    gdi32.SelectObject(hdc_mem, hbmp)
    user32.PrintWindow(hwnd, hdc_mem, 2)
    bi = BITMAPINFO()
    bi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bi.bmiHeader.biWidth = W
    bi.bmiHeader.biHeight = -H
    bi.bmiHeader.biPlanes = 1
    bi.bmiHeader.biBitCount = 32
    buf = (ctypes.c_ubyte * (W * H * 4))()
    gdi32.GetDIBits(hdc_mem, hbmp, 0, H, buf, ctypes.byref(bi), 0)
    im = Image.frombuffer('RGBA', (W, H), bytes(buf), 'raw', 'BGRA', 0, 1).convert('RGB')
    im.save(outpath)
    gdi32.DeleteObject(hbmp)
    gdi32.DeleteDC(hdc_mem)
    user32.ReleaseDC(hwnd, hdc_win)
    print('saved', outpath, os.path.getsize(outpath), flush=True)


if __name__ == '__main__':
    out = sys.argv[1]
    wait_sec = float(sys.argv[2])
    args = sys.argv[3:]
    exe = os.path.join(os.environ['LOCALAPPDATA'], 'javdb-target', 'release', 'javdb-desktop.exe')
    p = subprocess.Popen([exe] + args)
    print('started pid', p.pid, 'args', args, flush=True)
    time.sleep(wait_sec)
    hwnd = 0
    for _ in range(30):
        hwnd = find_hwnd_for_pid(p.pid)
        if hwnd:
            break
        time.sleep(0.5)
    print('hwnd =', hwnd, flush=True)
    if hwnd:
        grab(hwnd, out)
        user32.PostMessageW(hwnd, 0x0010, 0, 0)
    try:
        p.wait(timeout=10)
    except Exception:
        p.kill()
    # close-to-tray 可能拦截 WM_CLOSE 把窗口藏进托盘，确保测试进程退出
    if p.poll() is None:
        try:
            p.kill()
            p.wait(timeout=3)
        except Exception:
            pass
    print('exit =', p.poll(), flush=True)
