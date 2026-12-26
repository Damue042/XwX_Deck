// Installer presentation only. NSIS owns installation, navigation and transactions.
// No application backend or additional desktop runtime is embedded here.
#define UNICODE
#define _UNICODE
#define NOMINMAX
#include <windows.h>
#include <windowsx.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <dwmapi.h>
#include <gdiplus.h>
#include <shobjidl.h>
#include <shlobj.h>
#include <cmath>
#include <cstdint>
#include <algorithm>
#include <string>
#include <vector>
#include <memory>
#include <process.h>
using namespace Gdiplus;

struct Palette {
  COLORREF bg;
  COLORREF ink;
  COLORREF graphite;
  COLORREF border;
  COLORREF winBorder;
  COLORREF borderFocus;
  COLORREF hover;
  COLORREF pressed;
  COLORREF btnBg;
  COLORREF btnHover;
  COLORREF btnActive;
  COLORREF btnDisabled;
  COLORREF btnInk;
  COLORREF danger;
  COLORREF dangerHover;
  COLORREF dangerActive;
  COLORREF closeNormal;
  COLORREF closeInactive;
  BYTE dotR, dotG, dotB;
  double dotBaseAlpha;
};

struct Ripple {
  double x, y;
  ULONGLONG start;
  bool soft;
};

static const Palette LIGHT_PALETTE = {
  RGB(255, 255, 255), // bg #FFFFFF
  RGB(36, 36, 36),    // ink #242424
  RGB(98, 98, 98),    // graphite #626262
  RGB(222, 222, 222), // border #DEDEDE
  RGB(217, 217, 215), // winBorder #D9D9D7
  RGB(58, 81, 105),   // borderFocus #3A5169
  RGB(240, 240, 240), // hover #F0F0F0
  RGB(230, 230, 230), // pressed #E6E6E6
  RGB(36, 36, 36),    // btnBg #242424
  RGB(54, 56, 60),    // btnHover #36383C
  RGB(20, 21, 23),    // btnActive #141517
  RGB(168, 169, 172), // btnDisabled #A8A9AC
  RGB(255, 255, 255), // btnInk #FFFFFF
  RGB(178, 58, 46),   // danger #B23A2E
  RGB(156, 48, 37),   // dangerHover #9C3025
  RGB(134, 38, 28),   // dangerActive #86261C
  RGB(90, 93, 98),    // closeNormal #5A5D62
  RGB(160, 162, 165), // closeInactive #A0A2A5
  16, 17, 18, 0.46
};

static const Palette DARK_PALETTE = {
  RGB(31, 31, 31),    // bg #1F1F1F
  RGB(230, 230, 230), // ink #E6E6E6
  RGB(177, 177, 177), // graphite #B1B1B1
  RGB(66, 66, 69),    // border #424245
  RGB(53, 53, 56),    // winBorder #353538
  RGB(143, 169, 196), // borderFocus #8FA9C4
  RGB(44, 44, 47),    // hover #2C2C2F
  RGB(54, 54, 58),    // pressed #36363A
  RGB(230, 230, 230), // btnBg #E6E6E6
  RGB(245, 245, 245), // btnHover #F5F5F5
  RGB(210, 210, 210), // btnActive #D2D2D2
  RGB(88, 88, 92),    // btnDisabled #58585C
  RGB(24, 24, 26),    // btnInk #18181A
  RGB(224, 104, 92),  // danger #E0685C
  RGB(235, 121, 109), // dangerHover #EB796D
  RGB(204, 86, 74),   // dangerActive #CC564A
  RGB(166, 166, 170), // closeNormal #A6A6AA
  RGB(108, 108, 112), // closeInactive #6C6C70
  245, 245, 245, 0.42
};

static HWND mainWindow;
static HWND activePage;
static HWND pathField;
static HWND purgeCheck;
static HWND tipWindow;
static HWND modalOverlay;
static HWND modalCancelBtn;
static HWND modalConfirmBtn;
static int dpi = 96, fontDpi;
static HBRUSH bgBrush;
static HFONT regular, regular13, buttonFont, modalTextFont, mono, monoPct, closeFont;
static bool darkMode, fallbackBorder, layingOut, compactMode, hasCascadiaMono;
static Palette pal = LIGHT_PALETTE;
static int pageMode, W = 520, H = 334, artHeight = 194, gutter = 36, errorHeight = 34, failureMsgHeight = 22, reservedExtra;
static double fieldTime = 83.0, liveLevel = 0.0;
static ULONGLONG lastFrame;
static std::vector<Ripple> ripples;
static std::wstring failureSummary, failureLogPath;
static bool hasFailureLog;
static HINSTANCE skinModule;
static HBITMAP field;
static HBITMAP modalBackdrop;
static HBITMAP modalSurface;
static bool modalActive, modalBusy, modalDone, modalClassRegistered;
static int modalResult;
static std::wstring modalMessage, modalCloseCmd, modalErrFile, modalError;
static RECT modalCardLogical;
static HANDLE modalWorker;
static ULONG_PTR graphicsToken;
static const int TITLE = 32;
static const int DOT_COUNT = 25;

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID) {
  if (reason == DLL_PROCESS_ATTACH) skinModule = module;
  return TRUE;
}

static int px(int n);
extern "C" void __stdcall Skin(HWND parent, HWND page, const wchar_t* message, int mode);
static void layoutModal();
static void rebuildModalBackdrop();
static int confirmCloseRunningOnUiThread(HWND parent, const wchar_t* message, const wchar_t* closeCommand, const wchar_t* errorFilePath);
static void onModalCloseFinished(DWORD exitCode);

static ULONGLONG folderStarted;
static int folderOpenMs = -1;
static void CALLBACK folderShown(HWINEVENTHOOK, DWORD, HWND window, LONG object, LONG, DWORD, DWORD) {
  wchar_t name[32];
  if (folderOpenMs < 0 && object == OBJID_WINDOW && GetClassName(window, name, 32) && wcscmp(name, L"#32770") == 0)
    folderOpenMs = int(GetTickCount64() - folderStarted);
}
struct FolderRequest { HWND owner; const wchar_t* initial; wchar_t* output; int capacity; int result = -1; };
// A dedicated STA keeps slow shell extensions and unavailable paths off the installer UI thread.
static unsigned __stdcall chooseFolder(void* context) {
  auto& request = *static_cast<FolderRequest*>(context);
  SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(request.owner));
  HRESULT init = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
  if (FAILED(init)) return 0;
  IFileOpenDialog* dialog = nullptr;
  HRESULT result = CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&dialog));
  if (SUCCEEDED(result)) {
    DWORD options = 0; dialog->GetOptions(&options);
    dialog->SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT | FOS_NOCHANGEDIR);
    // Keep this picker's saved shell state separate from other applications' remote/recent folders.
    const GUID client = {0xb8bb170a, 0x5604, 0x4a87, {0x9f, 0x55, 0x1e, 0x53, 0xaf, 0x80, 0xc3, 0x91}};
    dialog->SetClientGuid(client);
    dialog->SetTitle(L"选择安装位置");
    IShellItem* start = nullptr;
    wchar_t folder[32768] = {};
    if (request.initial && wcslen(request.initial) < 32768) wcscpy_s(folder, request.initial);
    wchar_t root[4] = {folder[0], L':', L'\\', 0};
    // Probing an offline UNC or mapped drive can block for Windows' network timeout.
    if (folder[1] != L':' || GetDriveType(root) != DRIVE_FIXED) folder[0] = 0;
    // A first install's final folder does not exist yet. Start at its nearest
    // existing parent instead of loading the user's potentially remote Home view.
    while (folder[0]) {
      DWORD attributes = GetFileAttributes(folder);
      if (attributes != INVALID_FILE_ATTRIBUTES && (attributes & FILE_ATTRIBUTE_DIRECTORY)) break;
      wchar_t* slash = wcsrchr(folder, L'\\'); if (!slash) slash = wcsrchr(folder, L'/');
      if (!slash) { folder[0] = 0; break; }
      if (slash == folder + 2 && folder[1] == L':') { slash[1] = 0; break; }
      *slash = 0;
    }
    if (!folder[0]) { GetWindowsDirectory(folder, 32768); folder[3] = 0; }
    if (SUCCEEDED(SHCreateItemFromParsingName(folder, nullptr, IID_PPV_ARGS(&start)))) { dialog->SetFolder(start); start->Release(); }
    auto hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, nullptr, folderShown, GetCurrentProcessId(), GetCurrentThreadId(), WINEVENT_OUTOFCONTEXT);
    result = dialog->Show(request.owner);
    if (hook) UnhookWinEvent(hook);
    if (SUCCEEDED(result)) {
      IShellItem* item = nullptr;
      result = dialog->GetResult(&item);
      if (SUCCEEDED(result)) {
        PWSTR path = nullptr; result = item->GetDisplayName(SIGDN_FILESYSPATH, &path);
        if (SUCCEEDED(result)) {
          if (wcslen(path) < size_t(request.capacity)) wcscpy_s(request.output, request.capacity, path);
          else result = E_INVALIDARG;
          CoTaskMemFree(path);
        }
        item->Release();
      }
    }
    dialog->Release();
  }
  CoUninitialize();
  request.result = SUCCEEDED(result) ? 1 : result == HRESULT_FROM_WIN32(ERROR_CANCELLED) ? 0 : -1;
  return 0;
}
// Use the same modern shell dialog family as the application's image picker.
extern "C" int __stdcall ChooseFolder(HWND owner, const wchar_t* initial, wchar_t* output, int capacity) {
  if (!output || capacity < 1) return -1;
  output[0] = 0; folderOpenMs = -1; folderStarted = GetTickCount64();
  FolderRequest request{owner, initial, output, capacity};
  bool enabled = owner && IsWindowEnabled(owner);
  if (enabled) EnableWindow(owner, FALSE);
  HANDLE thread = reinterpret_cast<HANDLE>(_beginthreadex(nullptr, 0, chooseFolder, &request, 0, nullptr));
  if (thread) {
    MSG message; bool quit = false; int quitCode = 0;
    while (MsgWaitForMultipleObjects(1, &thread, FALSE, INFINITE, QS_ALLINPUT) != WAIT_OBJECT_0) {
      while (PeekMessage(&message, nullptr, 0, 0, PM_REMOVE)) {
        if (message.message == WM_QUIT) { quit = true; quitCode = int(message.wParam); }
        else { TranslateMessage(&message); DispatchMessage(&message); }
      }
    }
    CloseHandle(thread);
    if (quit) PostQuitMessage(quitCode);
  }
  if (enabled) { EnableWindow(owner, TRUE); SetForegroundWindow(owner); }
  return request.result;
}
extern "C" int __stdcall FolderOpenMilliseconds() { return folderOpenMs; }

static int px(int n) { return MulDiv(n, dpi, 96); }
static Color col(COLORREF c, BYTE a = 255) { return Color(a, GetRValue(c), GetGValue(c), GetBValue(c)); }
static bool progressing() { return pageMode == 2 || pageMode == 5; }
static bool visibleStyle(HWND window) { return window && (GetWindowLongPtr(window, GWL_STYLE) & WS_VISIBLE); }
static bool purgeChecked() { return pageMode == 3 && purgeCheck && SendMessage(purgeCheck, BM_GETCHECK, 0, 0) == BST_CHECKED; }
static double smooth(double a, double b, double v) { double x = std::clamp((v - a) / (b - a), 0., 1.); return x * x * (3 - 2 * x); }
static double mix(double a, double b, double t) { return a + (b - a) * t; }
static double hash2(int x, int y) { uint32_t n = uint32_t(x) * 374761393u + uint32_t(y) * 668265263u; n = (n ^ (n >> 13)) * 1274126177u; return double(n ^ (n >> 16)) / 4294967295.; }
static double noise2(double x, double y) { int ix = int(floor(x)), iy = int(floor(y)); double fx = x - ix, fy = y - iy, ux = fx * fx * (3 - 2 * fx), uy = fy * fy * (3 - 2 * fy); return mix(mix(hash2(ix, iy), hash2(ix + 1, iy), ux), mix(hash2(ix, iy + 1), hash2(ix + 1, iy + 1), ux), uy); }
static double fbm(double x, double y) { double v = 0, w = .5, total = 0; for (int i = 0; i < 4; i++) { v += noise2(x, y) * w; total += w; x = x * 2.03 + 17.1; y = y * 2.03 + 9.2; w *= .5; } return v / total; }
static void move(HWND control, int x, int y, int w, int h) { if (control) SetWindowPos(control, nullptr, px(x), px(y), px(w), px(h), SWP_NOZORDER | SWP_NOACTIVATE); }

static bool detectFontFamily(const wchar_t* family) {
  struct Finder { bool found = false; };
  Finder finder;
  LOGFONTW lf = {};
  lf.lfCharSet = DEFAULT_CHARSET;
  wcscpy_s(lf.lfFaceName, family);
  HDC dc = GetDC(nullptr);
  if (dc) {
    EnumFontFamiliesExW(dc, &lf, [](const LOGFONTW*, const TEXTMETRICW*, DWORD, LPARAM lp) -> int {
      reinterpret_cast<Finder*>(lp)->found = true;
      return 0;
    }, reinterpret_cast<LPARAM>(&finder), 0);
    ReleaseDC(nullptr, dc);
  }
  return finder.found;
}

static bool readSystemDarkMode() {
  if (mainWindow) {
    INT_PTR forced = INT_PTR(GetProp(mainWindow, L"forceTheme"));
    if (forced == 1) return false;
    if (forced == 2) return true;
  }
  DWORD value = 1, size = sizeof(value);
  LONG status = RegGetValueW(
    HKEY_CURRENT_USER,
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
    L"AppsUseLightTheme",
    RRF_RT_REG_DWORD,
    nullptr,
    &value,
    &size
  );
  return status == ERROR_SUCCESS && value == 0;
}

static void refreshTheme() {
  bool nextDark = readSystemDarkMode();
  darkMode = nextDark;
  pal = darkMode ? DARK_PALETTE : LIGHT_PALETTE;
  if (bgBrush) DeleteObject(bgBrush);
  bgBrush = CreateSolidBrush(pal.bg);
  if (mainWindow) {
    BOOL darkAttr = darkMode ? TRUE : FALSE;
    DwmSetWindowAttribute(mainWindow, 20, &darkAttr, sizeof(darkAttr));
    COLORREF border = pal.winBorder;
    fallbackBorder = FAILED(DwmSetWindowAttribute(mainWindow, 34, &border, sizeof(border)));
  }
}

static void attachTooltip(HWND target, const wchar_t* text) {
  if (!tipWindow || !target || !text || !text[0]) return;
  TOOLINFOW ti = {};
  ti.cbSize = sizeof(ti);
  ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
  ti.hwnd = GetParent(target);
  ti.uId = reinterpret_cast<UINT_PTR>(target);
  ti.lpszText = const_cast<wchar_t*>(text);
  SendMessageW(tipWindow, TTM_DELTOOLW, 0, reinterpret_cast<LPARAM>(&ti));
  SendMessageW(tipWindow, TTM_ADDTOOLW, 0, reinterpret_cast<LPARAM>(&ti));
}

static bool isErrorMessageActive() {
  if (!activePage) return false;
  bool active = false;
  EnumChildWindows(activePage, [](HWND child, LPARAM lp) -> BOOL {
    if (int(INT_PTR(GetProp(child, L"fieldKind"))) - 1 == 3 && visibleStyle(child)) {
      wchar_t text[128] = {};
      GetWindowTextW(child, text, 128);
      if (text[0] && wcsncmp(text, L"正在打开", 4) != 0) *reinterpret_cast<bool*>(lp) = true;
    }
    return TRUE;
  }, reinterpret_cast<LPARAM>(&active));
  return active;
}

static double heroCenterY() {
  return compactMode ? double(artHeight) * 0.50 : std::max(double(artHeight) * 0.58, 56.0);
}

static void emitRipple(bool soft) {
  BOOL animate = TRUE;
  SystemParametersInfo(SPI_GETCLIENTAREAANIMATION, 0, &animate, 0);
  if (!animate) return;
  ripples.push_back({W * 0.5, heroCenterY(), GetTickCount64(), soft});
  if (ripples.size() > 3) ripples.erase(ripples.begin());
}

static void roundRect(HDC dc, RECT r, int radius, Color fill, Color edge, float edgeWidth = 1.0f) {
  Graphics g(dc);
  g.SetSmoothingMode(SmoothingModeAntiAlias);
  GraphicsPath path;
  REAL x = REAL(r.left) + .5f, y = REAL(r.top) + .5f;
  REAL w = std::max(1.0f, REAL(r.right - r.left) - 1.0f);
  REAL h = std::max(1.0f, REAL(r.bottom - r.top) - 1.0f);
  REAL d = std::min({REAL(radius * 2), w, h});
  if (d <= 1.0f) {
    path.AddRectangle(RectF(x, y, w, h));
  } else {
    path.AddArc(x, y, d, d, 180, 90);
    path.AddArc(x + w - d, y, d, d, 270, 90);
    path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
    path.AddArc(x, y + h - d, d, d, 90, 90);
    path.CloseFigure();
  }
  if (fill.GetA()) { SolidBrush brush(fill); g.FillPath(&brush, &path); }
  if (edge.GetA()) { Pen pen(edge, edgeWidth); g.DrawPath(&pen, &path); }
}

static void makeField() {
  int pw = std::max(1, px(W)), ph = std::max(1, px(H));
  Bitmap bitmap(pw, ph, PixelFormat32bppARGB);
  Graphics g(&bitmap);
  g.Clear(col(pal.bg));
  g.SetSmoothingMode(SmoothingModeAntiAlias);
  g.ScaleTransform(float(dpi) / 96.0f, float(dpi) / 96.0f);

  ULONGLONG now = GetTickCount64();
  ripples.erase(std::remove_if(ripples.begin(), ripples.end(), [now](const Ripple& rp) {
    return (now - rp.start) > (rp.soft ? 2400ULL : 1750ULL);
  }), ripples.end());

  const double diag = hypot(double(W), double(H));
  const double step = 6.0;
  const double t = fieldTime * 0.4;
  const double flow = 0.42;
  const double dx = t * flow * 3.0;
  const double dy = t * flow * 0.9;
  const double scaleX = std::min(1.0, double(W) / 520.0);
  const double scaleY = std::min(1.0, double(artHeight) / 194.0);
  const double hCy = heroCenterY();
  const double heroRx = 122.0 * scaleX;
  const double heroRy = std::max(26.0, 68.0 * scaleY);
  const double lowerSpan = double(H - artHeight);
  const double lowerCy = double(artHeight) + lowerSpan * 0.50;
  const double lowerRx = 248.0 * scaleX;
  const double lowerRy = std::max(110.0 * scaleY, lowerSpan * 0.76);

  for (double y = -step; y < H + step; y += step) {
    for (double x = -step; x < W + step; x += step) {
      double heroSafe = hypot((x - W * 0.5) / heroRx, (y - hCy) / heroRy);
      double lowerSafe = hypot((x - W * 0.5) / lowerRx, (y - lowerCy) / lowerRy);
      double closeSafe = hypot((x - (W - 22.0)) / 38.0, (y - 16.0) / 30.0);
      double mask = smooth(0.76, 1.48, heroSafe) * smooth(0.82, 1.28, lowerSafe) * smooth(0.75, 1.45, closeSafe);
      if (mask < 0.008) continue;

      double ripple = 0.0;
      double rx = x, ry = y;
      for (const auto& rp : ripples) {
        double ms = double(now - rp.start);
        double lifeMs = rp.soft ? 2400.0 : 1750.0;
        double life = std::max(0.0, 1.0 - ms / lifeMs);
        double age, amp;
        if (rp.soft) {
          double rise = std::min(1.0, ms / 380.0);
          double swell = rise * rise * (3.0 - 2.0 * rise);
          age = (ms / 1000.0) * 0.56;
          amp = swell * life * life * life * 0.48;
        } else {
          age = ms / 1000.0;
          amp = life * life * 0.78;
        }
        double dvx = x - rp.x, dvy = y - rp.y;
        double d = hypot(dvx, dvy);
        double k = (d - age * 0.58 * diag) / (0.055 * diag);
        double w = amp * exp(-k * k * 0.6) * cos(k * 2.3);
        ripple += w;
        if (d > 0.5) {
          rx -= (dvx / d) * w * 2.2;
          ry -= (dvy / d) * w * 2.2;
        }
      }

      double gx = rx / step + dx, gy = ry / step + dy;
      double wx = fbm(gx * 0.038 + t * 0.22, gy * 0.038 + 4.1) - 0.5;
      double wy = fbm(gx * 0.038 + 8.2, gy * 0.038 - t * 0.17) - 0.5;
      double n1 = fbm(gx * 0.058 + wx * 0.92 + t * 0.52, gy * 0.058 + wy * 0.92 + t * 0.13);
      double n2 = fbm(gx * 0.030 - t * 0.10, gy * 0.030 + t * 0.18);
      double fine = fbm(gx * 0.115 - t * 0.14, gy * 0.115 + t * 0.10);
      double val = std::clamp(((n1 * 0.76 + n2 * 0.18 - 0.008) - 0.5) * 1.04 + 0.5, 0.0, 1.0);
      double speckles = smooth(0.50, 0.82, fine) * 0.12 * (1.0 - smooth(0.42, 0.82, val));
      double growth = pow(smooth(0.31, 0.81, std::min(1.0, val + speckles)), 1.08);
      double r = 0.7 * step * ((0.028 + growth * 0.338) * (1.0 + liveLevel * 0.12) * (1.0 + std::max(ripple, -0.65) * 0.55) + std::max(ripple, 0.0) * 0.085);
      double alpha = pal.dotBaseAlpha * mask * (1.0 + liveLevel * 0.20 + std::max(0.0, ripple) * 0.45);
      if (r <= 0.08 || alpha < 0.006) continue;
      SolidBrush dot(Color(BYTE(round(255.0 * std::min(0.90, alpha))), pal.dotR, pal.dotG, pal.dotB));
      g.FillEllipse(&dot, REAL(x - r), REAL(y - r), REAL(r * 2.0), REAL(r * 2.0));
    }
  }

  HBITMAP next = nullptr;
  bitmap.GetHBITMAP(col(pal.bg), &next);
  if (next) {
    if (field) DeleteObject(field);
    field = next;
  }
  if (fallbackBorder && field) {
    HDC dc = CreateCompatibleDC(nullptr);
    auto old = SelectObject(dc, field);
    RECT all = {0, 0, pw, ph};
    HBRUSH edge = CreateSolidBrush(pal.winBorder);
    FrameRect(dc, &all, edge);
    DeleteObject(edge);
    SelectObject(dc, old);
    DeleteDC(dc);
  }
}

static RECT pathBoxLogicalRect() {
  int boxY = compactMode ? artHeight + 6 : artHeight + 14;
  int boxH = compactMode ? 34 : 38;
  return {gutter, boxY, W - gutter, boxY + boxH};
}

static RECT failureLogBoxLogicalRect() {
  int msgY = compactMode ? artHeight + 4 : artHeight - 6;
  int boxY = msgY + failureMsgHeight + 10;
  return {gutter, boxY, W - gutter, boxY + 36};
}

static void paintField(HWND window, HDC dc) {
  RECT r; GetClientRect(window, &r);
  if (r.right <= 0 || r.bottom <= 0) return;
  HBITMAP source = (modalActive && modalBackdrop && GetDlgCtrlID(window) == 60001) ? modalBackdrop : field;
  if (!source) { FillRect(dc, &r, bgBrush); return; }
  POINT p = {0, 0}; MapWindowPoints(window, mainWindow, &p, 1);

  bool drawInputFrame = (!modalActive && window == activePage && pageMode == 0);
  bool drawLogFrame = (!modalActive && window == activePage && pageMode == 6 && hasFailureLog);
  if (drawInputFrame || drawLogFrame) {
    HDC bufDc = CreateCompatibleDC(dc);
    HBITMAP bufBmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
    auto oldBuf = SelectObject(bufDc, bufBmp);
    HDC srcDc = CreateCompatibleDC(dc);
    auto oldSrc = SelectObject(srcDc, source);
    BitBlt(bufDc, 0, 0, r.right, r.bottom, srcDc, p.x, p.y, SRCCOPY);
    SelectObject(srcDc, oldSrc); DeleteDC(srcDc);

    if (drawInputFrame) {
      RECT b = pathBoxLogicalRect();
      RECT boxPx = {px(b.left), px(b.top), px(b.right), px(b.bottom)};
      COLORREF edgeColor = isErrorMessageActive() ? pal.danger : (GetFocus() == pathField ? pal.borderFocus : pal.border);
      roundRect(bufDc, boxPx, px(9), col(pal.bg), col(edgeColor));
    } else if (drawLogFrame) {
      RECT b = failureLogBoxLogicalRect();
      RECT boxPx = {px(b.left), px(b.top), px(b.right), px(b.bottom)};
      roundRect(bufDc, boxPx, px(9), col(pal.bg), col(pal.border));
    }

    BitBlt(dc, 0, 0, r.right, r.bottom, bufDc, 0, 0, SRCCOPY);
    SelectObject(bufDc, oldBuf); DeleteObject(bufBmp); DeleteDC(bufDc);
    return;
  }

  HDC memory = CreateCompatibleDC(dc);
  auto old = SelectObject(memory, source);
  BitBlt(dc, 0, 0, r.right, r.bottom, memory, p.x, p.y, SRCCOPY);
  SelectObject(memory, old); DeleteDC(memory);
}

static void drawGeometricEmblemOn(Graphics& g, RECT r, BYTE alpha) {
  g.SetSmoothingMode(SmoothingModeAntiAlias);
  g.SetPixelOffsetMode(PixelOffsetModeHighQuality);

  // Pure stroke-only XwX geometric emblem from assets/icon.svg (viewBox 140 390 744 260)
  const float vbX = 140.0f, vbY = 390.0f, vbW = 744.0f, vbH = 260.0f;
  const float padX = float(px(4)), padY = float(px(3));
  const float availW = std::max(1.0f, float(r.right - r.left) - padX * 2.0f);
  const float availH = std::max(1.0f, float(r.bottom - r.top) - padY * 2.0f);
  const float s = std::min(availW / vbW, availH / vbH);
  const float ox = float(r.left) + (float(r.right - r.left) - vbW * s) * 0.5f;
  const float oy = float(r.top) + (float(r.bottom - r.top) - vbH * s) * 0.5f;

  auto pt = [&](float vx, float vy) -> PointF {
    return PointF(ox + (vx - vbX) * s, oy + (vy - vbY) * s);
  };

  Pen penX(col(pal.ink, alpha), std::max(1.5f, 23.0f * s));
  penX.SetStartCap(LineCapRound);
  penX.SetEndCap(LineCapRound);
  penX.SetLineJoin(LineJoinRound);

  g.DrawLine(&penX, pt(178, 420), pt(372, 610));
  g.DrawLine(&penX, pt(372, 420), pt(178, 610));
  g.DrawLine(&penX, pt(654, 420), pt(850, 610));
  g.DrawLine(&penX, pt(850, 420), pt(654, 610));

  Pen penW(col(pal.ink, alpha), std::max(1.35f, 21.0f * s));
  penW.SetStartCap(LineCapRound);
  penW.SetEndCap(LineCapRound);
  penW.SetLineJoin(LineJoinRound);

  PointF wPts[] = {pt(439, 548), pt(472, 607), pt(512, 554), pt(552, 607), pt(585, 548)};
  g.DrawLines(&penW, wPts, 5);
}

static void drawGeometricEmblem(HDC dc, RECT r) {
  Graphics g(dc);
  drawGeometricEmblemOn(g, r, 255);
}

static void makeFonts() {
  HFONT old[] = {regular, regular13, buttonFont, modalTextFont, mono, monoPct, closeFont};
  const wchar_t* monoFace = hasCascadiaMono ? L"Cascadia Mono" : L"Consolas";
  regular = CreateFontW(-px(12), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Microsoft YaHei UI");
  regular13 = CreateFontW(-px(13), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Microsoft YaHei UI");
  buttonFont = CreateFontW(-px(13), 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Microsoft YaHei UI");
  modalTextFont = CreateFontW(-px(14), 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Microsoft YaHei UI");
  mono = CreateFontW(-px(12), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FIXED_PITCH, monoFace);
  monoPct = CreateFontW(-px(14), 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, FIXED_PITCH, monoFace);
  closeFont = CreateFontW(-px(10), 0, 0, 0, FW_NORMAL, FALSE, FALSE, FALSE, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe MDL2 Assets");

  EnumChildWindows(mainWindow, [](HWND child, LPARAM) -> BOOL {
    int id = GetDlgCtrlID(child);
    int kind = int(INT_PTR(GetProp(child, L"fieldKind"))) - 1;
    HFONT font = regular;
    if (id == IDOK || id == IDCANCEL || id == 60022) font = buttonFont;
    else if (id == 60021) font = regular13;
    else if (id == 60005) font = monoPct;
    else if (id == 60007 || child == pathField) font = mono;
    else if (id == 60004 || id == 60006 || kind == 9 || kind == 10 || kind == 12) font = regular13;
    else if (id == 60001) font = closeFont;
    SendMessage(child, WM_SETFONT, (WPARAM)font, FALSE);
    return TRUE;
  }, 0);

  for (auto font : old) if (font) DeleteObject(font);
  fontDpi = dpi;
}

static int measureTextLogicalWidth(HWND window, HFONT font, const wchar_t* text) {
  HDC dc = GetDC(window ? window : mainWindow);
  SIZE size = {};
  if (dc) {
    auto old = SelectObject(dc, font ? font : regular);
    GetTextExtentPoint32W(dc, text, int(wcslen(text)), &size);
    SelectObject(dc, old);
    ReleaseDC(window ? window : mainWindow, dc);
  }
  return MulDiv(size.cx, 96, dpi);
}

static int measurePrimaryButtonWidth(HWND button) {
  int maxW = std::max(100, W - 2 * gutter);
  if (!button) return std::min(144, maxW);
  wchar_t text[64] = {};
  GetWindowTextW(button, text, 64);
  for (unsigned i = 0; text[i] && text[i + 1]; ++i) if (text[i] == L'(' && text[i + 1] == L'&') { text[i] = 0; break; }
  int needed = measureTextLogicalWidth(button, buttonFont, text) + 44;
  return std::min(maxW, std::max(144, needed));
}

static void positionPrimaryButtons() {
  int btnH = compactMode ? 34 : 36;
  int btnY = compactMode ? H - 50 : H - 68;
  HWND ok = GetDlgItem(mainWindow, IDOK);
  HWND cancel = GetDlgItem(mainWindow, IDCANCEL);
  int okW = measurePrimaryButtonWidth(ok);
  int cancelW = measurePrimaryButtonWidth(cancel);
  move(ok, (W - okW) / 2, btnY, okW, btnH);
  move(cancel, (W - cancelW) / 2, btnY, cancelW, btnH);
}

static void syncPurgeAction() {
  if (pageMode != 3 || !mainWindow) return;
  HWND ok = GetDlgItem(mainWindow, IDOK);
  if (!ok) return;
  const wchar_t* wanted = purgeChecked() ? L"卸载并删除全部" : L"卸载";
  wchar_t current[64] = {};
  GetWindowTextW(ok, current, 64);
  if (wcscmp(current, wanted) != 0) {
    SetWindowTextW(ok, wanted);
    positionPrimaryButtons();
  }
  InvalidateRect(ok, nullptr, TRUE);
  if (purgeCheck) InvalidateRect(purgeCheck, nullptr, TRUE);
}

static void arrangeField(HWND window, int kind) {
  const int width = W - 2 * gutter;
  if (kind == 0) {
    RECT box = pathBoxLogicalRect();
    int editH = 18;
    int editY = box.top + (box.bottom - box.top - editH) / 2;
    move(window, box.left + 12, editY, std::max(40, width - 78), editH);
  } else if (kind == 1) {
    RECT box = pathBoxLogicalRect();
    int btnH = compactMode ? 26 : 30;
    int btnY = box.top + (box.bottom - box.top - btnH) / 2;
    move(window, box.right - 58, btnY, 54, btnH);
  } else if (kind == 2) {
    ShowWindow(window, SW_HIDE);
  } else if (kind == 3) {
    int y;
    if (pageMode == 0) {
      RECT box = pathBoxLogicalRect();
      y = box.bottom + (compactMode ? 4 : 8);
    } else {
      y = compactMode ? artHeight + 40 : artHeight + 56;
    }
    move(window, gutter, y, width, errorHeight);
  } else if (kind == 4 || kind == 6) {
    ShowWindow(window, SW_HIDE);
  } else if (kind == 8) {
    RECT box = pathBoxLogicalRect();
    move(window, gutter, box.bottom + 10 + errorHeight, width, 20);
  } else if (kind == 9 || kind == 10) {
    int sizes[] = {148, 148};
    EnumChildWindows(activePage, [](HWND child, LPARAM parameter) -> BOOL {
      int option = int(INT_PTR(GetProp(child, L"fieldKind"))) - 10;
      if (option == 0 || option == 1) {
        wchar_t text[128] = {}; GetWindowTextW(child, text, 128);
        reinterpret_cast<int*>(parameter)[option] = measureTextLogicalWidth(child, regular13, text) + 30;
      }
      return TRUE;
    }, reinterpret_cast<LPARAM>(sizes));
    int gap = W < 380 ? 14 : 28;
    if (sizes[0] + sizes[1] + gap > width) sizes[0] = sizes[1] = std::max(60, (width - gap) / 2);
    int left = (W - sizes[0] - sizes[1] - gap) / 2;
    int checkY = compactMode ? artHeight + 10 : artHeight + 26;
    move(window, left + (kind == 10 ? sizes[0] + gap : 0), checkY, kind == 9 ? sizes[0] : sizes[1], 26);
  } else if (kind == 11) {
    int y = compactMode ? artHeight + 38 : artHeight + 56;
    move(window, gutter, y, width, 40);
  } else if (kind == 12) {
    wchar_t text[128] = {}; GetWindowTextW(window, text, 128);
    int w = std::min(width, measureTextLogicalWidth(window, regular13, text) + 32);
    int checkY = compactMode ? artHeight + 10 : artHeight + 26;
    move(window, (W - w) / 2, checkY, w, 26);
  }
}

static int extraSpace() {
  int extra = 0;
  EnumChildWindows(activePage, [](HWND child, LPARAM parameter) -> BOOL {
    int kind = int(INT_PTR(GetProp(child, L"fieldKind"))) - 1;
    if (visibleStyle(child) && kind == 3) {
      HDC dc = GetDC(child);
      auto old = SelectObject(dc, regular);
      RECT r = {0, 0, px(W - 2 * gutter), 0};
      wchar_t text[2048] = {}; GetWindowTextW(child, text, 2048);
      if (text[0]) {
        DrawTextW(dc, text, -1, &r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        errorHeight = std::max(24, MulDiv(r.bottom, 96, dpi) + 2);
        *reinterpret_cast<int*>(parameter) = std::max(*reinterpret_cast<int*>(parameter), errorHeight + (compactMode ? 8 : 12));
      }
      SelectObject(dc, old); ReleaseDC(child, dc);
    }
    if (visibleStyle(child) && kind == 8) *reinterpret_cast<int*>(parameter) += 24;
    if (visibleStyle(child) && kind == 11) *reinterpret_cast<int*>(parameter) += 44;
    return TRUE;
  }, reinterpret_cast<LPARAM>(&extra));

  if (pageMode == 6 && !failureSummary.empty()) {
    HDC dc = GetDC(activePage);
    if (dc) {
      auto old = SelectObject(dc, regular13);
      RECT r = {0, 0, px(W - 2 * gutter), 0};
      DrawTextW(dc, failureSummary.c_str(), -1, &r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
      failureMsgHeight = std::max(22, MulDiv(r.bottom, 96, dpi) + 2);
      SelectObject(dc, old); ReleaseDC(activePage, dc);
    }
    if (hasFailureLog && failureMsgHeight > 24) extra = std::max(extra, failureMsgHeight - 22);
    if (!hasFailureLog && failureMsgHeight > 36) extra = std::max(extra, failureMsgHeight - 30);
  }
  return extra;
}

static void layout(const RECT* suggested = nullptr) {
  if (layingOut || !mainWindow || !activePage) return;
  layingOut = true;
  refreshTheme();
  MONITORINFO monitor = {sizeof(monitor)};
  GetMonitorInfo(suggested ? MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST) : MonitorFromWindow(mainWindow, MONITOR_DEFAULTTONEAREST), &monitor);
  RECT work = monitor.rcWork, current;
  GetWindowRect(mainWindow, &current);

  int workLogicalW = MulDiv(work.right - work.left, 96, dpi);
  int workLogicalH = MulDiv(work.bottom - work.top, 96, dpi);
  W = std::max(240, std::min(520, workLogicalW - 32));
  int available = workLogicalH - 32;
  compactMode = available < 280;
  gutter = (W < 380 || compactMode) ? 20 : 36;
  if (fontDpi != dpi) makeFonts();

  int extra = extraSpace();
  reservedExtra = extra;
  int baseControls = compactMode ? 114 : 140;
  int minArt = compactMode ? 28 : 44;
  int maxArt = W < 380 ? 156 : 194;
  artHeight = std::max(minArt, std::min(maxArt, available - baseControls - extra));
  H = artHeight + baseControls + extra;
  if (H > workLogicalH) {
    artHeight = std::max(20, workLogicalH - baseControls - extra);
    H = artHeight + baseControls + extra;
  }

  bool firstLayout = !field;
  makeFonts();
  makeField();

  int left = suggested ? suggested->left : firstLayout ? (current.left + current.right - px(W)) / 2 : current.left;
  int top = suggested ? suggested->top : firstLayout ? (current.top + current.bottom - px(H)) / 2 : current.top;
  left = std::max(int(work.left), std::min(left, int(work.right) - px(W)));
  top = std::max(int(work.top), std::min(top, int(work.bottom) - px(H)));
  SetWindowPos(mainWindow, nullptr, left, top, px(W), px(H), SWP_NOZORDER | SWP_NOACTIVATE);

  move(activePage, 0, 0, W, H);
  move(GetDlgItem(mainWindow, 60001), W - 46, 0, 46, TITLE);

  float emblemScale = std::min(1.0f, std::min(float(std::max(24, artHeight - (compactMode ? 6 : 26))) / 68.0f, float(W - 2 * gutter) / 180.0f));
  emblemScale = std::max(0.32f, emblemScale);
  int emblemW = int(round(172.0f * emblemScale));
  int emblemH = int(round(68.0f * emblemScale));
  int hCy = int(round(heroCenterY()));
  move(GetDlgItem(activePage, 60002), (W - emblemW) / 2, std::max(4, hCy - emblemH / 2), emblemW, emblemH);

  positionPrimaryButtons();
  EnumChildWindows(activePage, [](HWND child, LPARAM) -> BOOL {
    auto kind = GetProp(child, L"fieldKind");
    if (kind) arrangeField(child, int(INT_PTR(kind)) - 1);
    return TRUE;
  }, 0);

  if (progressing()) {
    int railW = std::min(328, W - 2 * gutter);
    int railX = (W - railW) / 2;
    int headY = compactMode ? H - 72 : H - 102;
    int railY = compactMode ? H - 42 : H - 68;
    move(GetDlgItem(activePage, 60004), railX, headY, std::max(40, railW - 72), 20);
    move(GetDlgItem(activePage, 60005), railX + railW - 68, headY - 1, 68, 22);
    move(GetDlgItem(activePage, 1004), railX, railY, railW, 14);
  }

  if (pageMode == 6) {
    int width = W - 2 * gutter;
    if (hasFailureLog) {
      int msgY = compactMode ? artHeight + 4 : artHeight - 6;
      move(GetDlgItem(activePage, 60006), gutter, msgY, width, failureMsgHeight);
      RECT logBox = failureLogBoxLogicalRect();
      move(GetDlgItem(activePage, 60007), logBox.left + 12, logBox.top + 9, std::max(40, width - 82), 18);
      move(GetDlgItem(activePage, 60008), logBox.right - 62, logBox.top + 4, 58, 28);
    } else {
      int msgY = compactMode ? artHeight + 14 : artHeight + 22;
      move(GetDlgItem(activePage, 60006), gutter, msgY, width, failureMsgHeight);
    }
  }

  if (modalActive && modalOverlay) {
    rebuildModalBackdrop();
    layoutModal();
  }

  layingOut = false;
  syncPurgeAction();
  RedrawWindow(mainWindow, nullptr, nullptr, RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE);
}

static void paintLabel(HWND window, HDC dc) {
  RECT r; GetClientRect(window, &r);
  if (r.right <= 0 || r.bottom <= 0) return;

  HDC bufDc = CreateCompatibleDC(dc);
  HBITMAP bufBmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
  auto oldBuf = SelectObject(bufDc, bufBmp);
  paintField(window, bufDc);

  int id = GetDlgCtrlID(window);
  if (id == 60002) {
    drawGeometricEmblem(bufDc, r);
  } else {
    SetBkMode(bufDc, TRANSPARENT);
    wchar_t text[2048] = {};
    GetWindowTextW(window, text, 2048);
    bool isNeutralBusy = GetProp(window, L"error") && wcsncmp(text, L"正在打开", 4) == 0;
    COLORREF textColor = pal.graphite;
    if (GetProp(window, L"error") && !isNeutralBusy) textColor = pal.danger;
    else if (id == 60005) textColor = pal.ink;
    else if (id == 60007) textColor = pal.graphite;
    SetTextColor(bufDc, textColor);

    HFONT font = (HFONT)SendMessage(window, WM_GETFONT, 0, 0);
    auto oldFont = SelectObject(bufDc, font ? font : regular);
    UINT flags = DT_NOPREFIX;
    if (id == 60005) flags |= DT_RIGHT | DT_SINGLELINE | DT_VCENTER;
    else if (id == 60004) flags |= DT_LEFT | DT_SINGLELINE | DT_VCENTER;
    else if (id == 60006) flags |= DT_CENTER | DT_WORDBREAK;
    else if (id == 60007) flags |= DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS;
    else if (int(INT_PTR(GetProp(window, L"fieldKind"))) - 1 == 11) flags |= DT_CENTER | DT_WORDBREAK;
    else flags |= DT_WORDBREAK;
    DrawTextW(bufDc, text, -1, &r, flags);
    SelectObject(bufDc, oldFont);
  }

  BitBlt(dc, 0, 0, r.right, r.bottom, bufDc, 0, 0, SRCCOPY);
  SelectObject(bufDc, oldBuf); DeleteObject(bufBmp); DeleteDC(bufDc);
}

static LRESULT CALLBACK labelProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (msg == WM_ERASEBKGND) return 1;
  if (msg == WM_SETTEXT) {
    // Only toggle WM_SETREDRAW on visible labels: WM_SETREDRAW(TRUE) unhides hidden controls on Windows.
    bool wasVisible = visibleStyle(window);
    if (wasVisible) SendMessage(window, WM_SETREDRAW, FALSE, 0);
    auto result = DefSubclassProc(window, msg, wp, lp);
    if (wasVisible) SendMessage(window, WM_SETREDRAW, TRUE, 0);
    if (GetProp(window, L"fieldKind") && !layingOut) layout();
    if (wasVisible) InvalidateRect(window, nullptr, FALSE);
    return result;
  }
  if (msg == WM_WINDOWPOSCHANGED && GetProp(window, L"fieldKind") && !layingOut) {
    auto result = DefSubclassProc(window, msg, wp, lp);
    layout();
    return result;
  }
  if (msg == WM_PAINT) {
    PAINTSTRUCT paint; HDC dc = BeginPaint(window, &paint);
    paintLabel(window, dc);
    EndPaint(window, &paint);
    return 0;
  }
  if (msg == WM_PRINTCLIENT) {
    paintLabel(window, (HDC)wp);
    return 0;
  }
  return DefSubclassProc(window, msg, wp, lp);
}

static LRESULT CALLBACK editProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (msg == WM_GETDLGCODE && lp && (((MSG*)lp)->wParam == VK_RETURN || ((MSG*)lp)->wParam == VK_ESCAPE)) return DLGC_WANTMESSAGE;
  if (msg == WM_KEYDOWN && wp == VK_RETURN) {
    if (IsWindowEnabled(GetDlgItem(mainWindow, IDOK))) PostMessage(mainWindow, WM_COMMAND, IDOK, 0);
    return 0;
  }
  if (msg == WM_KEYDOWN && wp == VK_ESCAPE) {
    PostMessage(mainWindow, WM_COMMAND, IDCANCEL, 0);
    return 0;
  }
  if (msg == WM_ERASEBKGND) {
    RECT r; GetClientRect(window, &r);
    FillRect((HDC)wp, &r, bgBrush);
    return 1;
  }
  if (msg == WM_SETFOCUS || msg == WM_KILLFOCUS) {
    auto result = DefSubclassProc(window, msg, wp, lp);
    InvalidateRect(activePage, nullptr, TRUE);
    return result;
  }
  return DefSubclassProc(window, msg, wp, lp);
}

static void paintCheckbox(HWND window, HDC dc) {
  RECT r; GetClientRect(window, &r);
  if (r.right <= 0 || r.bottom <= 0) return;

  HDC bufDc = CreateCompatibleDC(dc);
  HBITMAP bufBmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
  auto oldBuf = SelectObject(bufDc, bufBmp);
  paintField(window, bufDc);

  bool checked = SendMessage(window, BM_GETCHECK, 0, 0) == BST_CHECKED;
  bool hover = GetProp(window, L"hover") != nullptr;
  bool dangerOpt = int(INT_PTR(GetProp(window, L"fieldKind"))) - 1 == 12;

  int boxSize = px(16);
  int boxLeft = px(2);
  RECT box = {boxLeft, (r.bottom - boxSize) / 2, boxLeft + boxSize, (r.bottom + boxSize) / 2};
  Color boxFill = checked ? col(dangerOpt ? pal.danger : pal.btnBg) : col(pal.bg);
  Color boxEdge = checked ? col(dangerOpt ? pal.danger : pal.btnBg) : col(hover ? pal.graphite : pal.border);
  roundRect(bufDc, box, px(4), boxFill, boxEdge, std::max(1.0f, float(dpi) / 96.0f * 1.15f));

  if (checked) {
    Graphics graphics(bufDc);
    graphics.SetSmoothingMode(SmoothingModeAntiAlias);
    Color checkColor = dangerOpt ? Color(255, 255, 255) : col(pal.btnInk);
    Pen pen(checkColor, std::max(1.6f, float(dpi) / 96.0f * 1.75f));
    pen.SetStartCap(LineCapRound);
    pen.SetEndCap(LineCapRound);
    pen.SetLineJoin(LineJoinRound);
    float bx = float(box.left), by = float(box.top), bs = float(boxSize);
    PointF points[] = {
      PointF(bx + bs * 0.23f, by + bs * 0.53f),
      PointF(bx + bs * 0.43f, by + bs * 0.72f),
      PointF(bx + bs * 0.78f, by + bs * 0.30f)
    };
    graphics.DrawLines(&pen, points, 3);
  }

  RECT textRect = r;
  textRect.left = px(26);
  wchar_t text[128] = {}; GetWindowTextW(window, text, 128);
  SetBkMode(bufDc, TRANSPARENT);
  SetTextColor(bufDc, (dangerOpt && checked) ? pal.danger : pal.ink);
  auto oldFont = SelectObject(bufDc, regular13);
  RECT measured = textRect;
  DrawTextW(bufDc, text, -1, &measured, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
  textRect.top = std::max(0, int(r.bottom - measured.bottom) / 2);
  DrawTextW(bufDc, text, -1, &textRect, DT_WORDBREAK | DT_NOPREFIX);
  SelectObject(bufDc, oldFont);

  if (GetFocus() == window && !(SendMessage(window, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS)) {
    RECT focusBox = box;
    InflateRect(&focusBox, px(1), px(1));
    roundRect(bufDc, focusBox, px(5), Color(0, 0, 0, 0), col(pal.borderFocus), std::max(1.25f, float(dpi) / 96.0f * 1.35f));
  }

  BitBlt(dc, 0, 0, r.right, r.bottom, bufDc, 0, 0, SRCCOPY);
  SelectObject(bufDc, oldBuf); DeleteObject(bufBmp); DeleteDC(bufDc);
}

static LRESULT CALLBACK checkboxProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (msg == WM_ERASEBKGND) return 1;
  if (msg == WM_MOUSEMOVE && !GetProp(window, L"hover")) {
    SetProp(window, L"hover", (HANDLE)1);
    TRACKMOUSEEVENT event = {sizeof(event), TME_LEAVE, window, 0};
    TrackMouseEvent(&event);
    InvalidateRect(window, nullptr, FALSE);
  }
  if (msg == WM_MOUSELEAVE) {
    RemoveProp(window, L"hover");
    InvalidateRect(window, nullptr, FALSE);
  }
  if (msg == WM_PAINT) {
    PAINTSTRUCT paint; HDC dc = BeginPaint(window, &paint);
    paintCheckbox(window, dc);
    EndPaint(window, &paint);
    return 0;
  }
  if (msg == WM_PRINTCLIENT) {
    paintCheckbox(window, (HDC)wp);
    return 0;
  }
  auto result = DefSubclassProc(window, msg, wp, lp);
  if (msg == BM_SETCHECK || msg == BM_CLICK || msg == WM_LBUTTONUP || msg == WM_LBUTTONDBLCLK || msg == WM_KEYUP || msg == WM_SETFOCUS || msg == WM_KILLFOCUS || msg == WM_UPDATEUISTATE) {
    InvalidateRect(window, nullptr, FALSE);
    if (window == purgeCheck) syncPurgeAction();
  }
  return result;
}

static LRESULT CALLBACK buttonProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (msg == WM_ERASEBKGND) return 1;
  if (msg == WM_SETTEXT && pageMode == 6 && GetDlgCtrlID(window) == IDCANCEL)
    return DefSubclassProc(window, msg, wp, (LPARAM)L"关闭");
  if (msg == WM_WINDOWPOSCHANGING) {
    int id = GetDlgCtrlID(window);
    auto pos = (WINDOWPOS*)lp;
    if ((id == IDOK && (progressing() || pageMode == 6)) || (id == IDCANCEL && pageMode != 6))
      pos->flags = (pos->flags & ~SWP_SHOWWINDOW) | SWP_HIDEWINDOW;
    else if (id == IDCANCEL && pageMode == 6)
      pos->flags = (pos->flags & ~SWP_HIDEWINDOW) | SWP_SHOWWINDOW;
  }
  if (msg == BM_SETSTYLE) {
    auto result = DefSubclassProc(window, msg, (wp & ~BS_TYPEMASK) | BS_OWNERDRAW, lp);
    InvalidateRect(window, nullptr, FALSE);
    UpdateWindow(window);
    return result;
  }
  if (msg == BM_SETSTATE) {
    auto result = DefSubclassProc(window, msg, wp, lp);
    InvalidateRect(window, nullptr, FALSE);
    UpdateWindow(window);
    return result;
  }
  if (msg == WM_STYLECHANGING && wp == (WPARAM)GWL_STYLE) {
    auto style = (STYLESTRUCT*)lp;
    style->styleNew = (style->styleNew & ~BS_TYPEMASK) | BS_OWNERDRAW;
  }
  if (msg == WM_UPDATEUISTATE) {
    auto result = DefSubclassProc(window, msg, wp, lp);
    InvalidateRect(window, nullptr, FALSE);
    UpdateWindow(window);
    return result;
  }
  if (msg == WM_MOUSEMOVE && !GetProp(window, L"hover")) {
    SetProp(window, L"hover", (HANDLE)1);
    TRACKMOUSEEVENT event = {sizeof(event), TME_LEAVE, window, 0};
    TrackMouseEvent(&event);
    InvalidateRect(window, nullptr, TRUE);
  }
  if (msg == WM_MOUSELEAVE) {
    RemoveProp(window, L"hover");
    InvalidateRect(window, nullptr, TRUE);
  }
  if (msg == WM_GETDLGCODE) {
    int id = GetDlgCtrlID(window);
    if (id == 60021 || id == 60022) {
      WPARAM key = lp ? ((MSG*)lp)->wParam : 0;
      bool want = key == VK_RETURN || key == VK_ESCAPE || key == VK_TAB;
      return DLGC_BUTTON | (want ? DLGC_WANTMESSAGE : 0) | (id == 60022 ? DLGC_DEFPUSHBUTTON : DLGC_UNDEFPUSHBUTTON);
    }
    return DLGC_BUTTON | ((lp && (((MSG*)lp)->wParam == VK_RETURN || ((MSG*)lp)->wParam == VK_ESCAPE)) ? DLGC_WANTMESSAGE : 0) | (GetDlgCtrlID(window) == IDOK ? DLGC_DEFPUSHBUTTON : DLGC_UNDEFPUSHBUTTON);
  }
  if (msg == WM_KEYDOWN && wp == VK_TAB && modalActive && !modalBusy) {
    int id = GetDlgCtrlID(window);
    if (id == 60021 || id == 60022) {
      SendMessage(mainWindow, WM_CHANGEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
      HWND target = (id == 60021) ? modalConfirmBtn : modalCancelBtn;
      if (target && IsWindowVisible(target) && IsWindowEnabled(target)) SetFocus(target);
      return 0;
    }
  }
  if (msg == WM_KEYDOWN && wp == VK_RETURN) {
    if (modalActive && modalBusy) return 0;
    SendMessage(window, BM_CLICK, 0, 0);
    return 0;
  }
  if (msg == WM_KEYDOWN && wp == VK_ESCAPE) {
    if (modalActive) {
      if (!modalBusy) { modalResult = 0; modalDone = true; }
      return 0;
    }
    PostMessage(mainWindow, WM_COMMAND, IDCANCEL, 0);
    return 0;
  }
  return DefSubclassProc(window, msg, wp, lp);
}

static void ownerButton(HWND button) {
  if (!button) return;
  SetWindowTheme(button, L"", L"");
  SetWindowLongPtr(button, GWL_STYLE, (GetWindowLongPtr(button, GWL_STYLE) & ~(BS_TYPEMASK | WS_BORDER)) | BS_OWNERDRAW);
  SetWindowLongPtr(button, GWL_EXSTYLE, GetWindowLongPtr(button, GWL_EXSTYLE) & ~(WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_DLGMODALFRAME));
  int id = GetDlgCtrlID(button);
  SendMessage(button, WM_SETFONT, (WPARAM)((id == IDOK || id == IDCANCEL) ? buttonFont : regular), TRUE);
  SetWindowSubclass(button, buttonProc, 2, 0);
}

static void drawButton(DRAWITEMSTRUCT* item) {
  int id = GetDlgCtrlID(item->hwndItem);
  int kind = int(INT_PTR(GetProp(item->hwndItem, L"fieldKind"))) - 1;
  bool primary = id == IDOK || (id == IDCANCEL && pageMode == 6);
  bool modalPrimary = id == 60022;
  bool modalCancel = id == 60021;
  bool dangerPrimary = id == IDOK && purgeChecked();
  bool close = id == 60001;
  bool inlineGhost = (kind == 1) || (id == 60008);
  bool disabled = (item->itemState & ODS_DISABLED) != 0;
  bool pressed = (item->itemState & ODS_SELECTED) != 0;
  bool hover = GetProp(item->hwndItem, L"hover") != nullptr;
  bool focused = (item->itemState & ODS_FOCUS) && !(SendMessage(item->hwndItem, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS);
  RECT r = item->rcItem;

  HDC bufDc = CreateCompatibleDC(item->hDC);
  HBITMAP bufBmp = CreateCompatibleBitmap(item->hDC, std::max(1L, r.right - r.left), std::max(1L, r.bottom - r.top));
  auto oldBuf = SelectObject(bufDc, bufBmp);
  RECT lr = {0, 0, r.right - r.left, r.bottom - r.top};

  COLORREF modalSurface = darkMode ? RGB(39, 39, 39) : RGB(255, 255, 255);
  if (modalPrimary || modalCancel) {
    HBRUSH mb = CreateSolidBrush(modalSurface);
    FillRect(bufDc, &lr, mb);
    DeleteObject(mb);
  } else if (inlineGhost) {
    FillRect(bufDc, &lr, bgBrush);
  } else {
    paintField(item->hwndItem, bufDc);
  }
  SetBkMode(bufDc, TRANSPARENT);

  if (close) {
    bool active = (hover || pressed) && !disabled;
    if (active) {
      HBRUSH brush = CreateSolidBrush(pressed ? RGB(168, 36, 24) : RGB(196, 43, 28));
      FillRect(bufDc, &lr, brush);
      DeleteObject(brush);
    }
    SetTextColor(bufDc, active ? RGB(255, 255, 255) : (disabled || GetForegroundWindow() != mainWindow) ? pal.closeInactive : pal.closeNormal);
    auto font = SelectObject(bufDc, closeFont);
    DrawTextW(bufDc, L"\xe8bb", 1, &lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    SelectObject(bufDc, font);
    if (focused) {
      RECT fr = lr; InflateRect(&fr, -px(2), -px(2));
      roundRect(bufDc, fr, px(4), Color(0, 0, 0, 0), col(pal.borderFocus), std::max(1.25f, float(dpi) / 96.0f * 1.35f));
    }
  } else if (modalPrimary) {
    Color fill;
    if (disabled && modalBusy) {
      fill = darkMode ? Color(224, 230, 230, 230) : Color(224, 36, 36, 36);
    } else if (disabled) {
      fill = col(pal.btnDisabled);
    } else {
      fill = pressed ? col(pal.btnActive) : hover ? col(pal.btnHover) : col(pal.btnBg);
    }
    Color edge = focused ? col(pal.borderFocus) : Color(0, 0, 0, 0);
    roundRect(bufDc, lr, px(8), fill, edge, focused ? std::max(1.5f, float(dpi) / 96.0f * 1.8f) : 1.0f);
    SetTextColor(bufDc, pal.btnInk);
    wchar_t text[64] = {}; GetWindowTextW(item->hwndItem, text, 64);
    auto oldFont = SelectObject(bufDc, buttonFont);
    DrawTextW(bufDc, text, -1, &lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(bufDc, oldFont);
  } else if (modalCancel) {
    COLORREF hoverBg = darkMode ? RGB(46, 46, 50) : pal.hover;
    COLORREF pressBg = darkMode ? RGB(56, 56, 61) : pal.pressed;
    Color fill = pressed ? col(pressBg) : hover ? col(hoverBg) : col(modalSurface);
    Color edge = focused ? col(pal.borderFocus) : col(darkMode ? RGB(68, 68, 72) : pal.border);
    roundRect(bufDc, lr, px(8), fill, edge, focused ? std::max(1.5f, float(dpi) / 96.0f * 1.5f) : 1.0f);
    SetTextColor(bufDc, disabled ? pal.btnDisabled : pal.ink);
    wchar_t text[64] = {}; GetWindowTextW(item->hwndItem, text, 64);
    auto oldFont = SelectObject(bufDc, regular13);
    DrawTextW(bufDc, text, -1, &lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(bufDc, oldFont);
  } else if (inlineGhost) {
    Color fill = disabled ? Color(0, 0, 0, 0) : pressed ? col(pal.pressed) : hover ? col(pal.hover) : Color(0, 0, 0, 0);
    Color edge = focused ? col(pal.borderFocus) : Color(0, 0, 0, 0);
    roundRect(bufDc, lr, px(6), fill, edge, focused ? std::max(1.25f, float(dpi) / 96.0f * 1.35f) : 1.0f);
    SetTextColor(bufDc, disabled ? pal.btnDisabled : (hover || pressed) ? pal.ink : pal.graphite);
    wchar_t text[64] = {}; GetWindowTextW(item->hwndItem, text, 64);
    auto oldFont = SelectObject(bufDc, regular);
    DrawTextW(bufDc, text, -1, &lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(bufDc, oldFont);
  } else if (primary) {
    Color fill;
    if (disabled) fill = col(pal.btnDisabled);
    else if (dangerPrimary) fill = pressed ? col(pal.dangerActive) : hover ? col(pal.dangerHover) : col(pal.danger);
    else fill = pressed ? col(pal.btnActive) : hover ? col(pal.btnHover) : col(pal.btnBg);
    Color edge = focused ? col(pal.borderFocus) : Color(0, 0, 0, 0);
    roundRect(bufDc, lr, px(9), fill, edge, focused ? std::max(1.5f, float(dpi) / 96.0f * 1.8f) : 1.0f);
    SetTextColor(bufDc, dangerPrimary ? RGB(255, 255, 255) : pal.btnInk);
    wchar_t text[64] = {}; GetWindowTextW(item->hwndItem, text, 64);
    for (unsigned i = 0; text[i] && text[i + 1]; ++i) if (text[i] == L'(' && text[i + 1] == L'&') { text[i] = 0; break; }
    auto oldFont = SelectObject(bufDc, buttonFont);
    DrawTextW(bufDc, text, -1, &lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(bufDc, oldFont);
  } else {
    Color fill = pressed ? col(pal.pressed) : hover ? col(pal.hover) : col(pal.bg);
    Color edge = focused ? col(pal.borderFocus) : col(pal.border);
    roundRect(bufDc, lr, px(8), fill, edge, focused ? 1.5f : 1.0f);
    SetTextColor(bufDc, disabled ? pal.btnDisabled : pal.ink);
    wchar_t text[64] = {}; GetWindowTextW(item->hwndItem, text, 64);
    auto oldFont = SelectObject(bufDc, regular);
    DrawTextW(bufDc, text, -1, &lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(bufDc, oldFont);
  }

  BitBlt(item->hDC, r.left, r.top, r.right - r.left, r.bottom - r.top, bufDc, 0, 0, SRCCOPY);
  SelectObject(bufDc, oldBuf); DeleteObject(bufBmp); DeleteDC(bufDc);
}

static double exactPercent(HWND bar) {
  PBRANGE range = {};
  SendMessage(bar, PBM_GETRANGE, FALSE, (LPARAM)&range);
  int position = int(SendMessage(bar, PBM_GETPOS, 0, 0));
  if (range.iHigh <= range.iLow) return 0.0;
  return std::clamp(double(position - range.iLow) * 100.0 / double(range.iHigh - range.iLow), 0.0, 100.0);
}

static void paintDotRail(HWND window, HDC dc) {
  RECT r; GetClientRect(window, &r);
  if (r.right <= 0 || r.bottom <= 0) return;

  HDC bufDc = CreateCompatibleDC(dc);
  HBITMAP bufBmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
  auto oldBuf = SelectObject(bufDc, bufBmp);
  paintField(window, bufDc);

  Graphics g(bufDc);
  g.SetSmoothingMode(SmoothingModeAntiAlias);
  g.SetPixelOffsetMode(PixelOffsetModeHighQuality);

  const float maxD = 6.0f * (float(dpi) / 96.0f);
  const float maxR = maxD * 0.5f;
  const float span = std::max(1.0f, float(r.right) - maxD);
  const float cy = float(r.bottom) * 0.5f;
  const double pct = exactPercent(window);
  const double pos = (pct / 100.0) * double(DOT_COUNT);

  for (int i = 0; i < DOT_COUNT; ++i) {
    double fill = std::clamp(pos - double(i), 0.0, 1.0);
    double scale = 0.52 + fill * 0.48;
    double alpha = 0.16 + fill * 0.84;
    float cx = maxR + float(i) * (span / float(DOT_COUNT - 1));
    float rad = float(maxR * scale);
    SolidBrush dot(Color(BYTE(round(255.0 * alpha)), GetRValue(pal.ink), GetGValue(pal.ink), GetBValue(pal.ink)));
    g.FillEllipse(&dot, cx - rad, cy - rad, rad * 2.0f, rad * 2.0f);
  }

  BitBlt(dc, 0, 0, r.right, r.bottom, bufDc, 0, 0, SRCCOPY);
  SelectObject(bufDc, oldBuf); DeleteObject(bufBmp); DeleteDC(bufDc);
}

static LRESULT CALLBACK progressProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (msg == WM_ERASEBKGND) return 1;
  if (msg == WM_NCPAINT || msg == WM_NCCALCSIZE) return 0;
  if (msg == WM_PAINT) {
    PAINTSTRUCT paint; HDC dc = BeginPaint(window, &paint);
    paintDotRail(window, dc);
    EndPaint(window, &paint);
    return 0;
  }
  if (msg == WM_PRINTCLIENT) {
    paintDotRail(window, (HDC)wp);
    return 0;
  }
  auto result = DefSubclassProc(window, msg, wp, lp);
  if (progressing() && (msg == PBM_SETPOS || msg == PBM_DELTAPOS || msg == PBM_STEPIT || msg == PBM_SETRANGE || msg == PBM_SETRANGE32)) {
    wchar_t text[16];
    swprintf_s(text, L"%d%%", int(round(exactPercent(window))));
    HWND pctLabel = GetDlgItem(activePage, 60005);
    if (pctLabel && visibleStyle(pctLabel)) SetWindowTextW(pctLabel, text);
    InvalidateRect(window, nullptr, FALSE);
  }
  return result;
}

static LRESULT CALLBACK hiddenChromeProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (msg == WM_WINDOWPOSCHANGING && window != activePage) {
    auto pos = (WINDOWPOS*)lp;
    pos->flags = (pos->flags & ~SWP_SHOWWINDOW) | SWP_HIDEWINDOW;
  }
  return DefSubclassProc(window, msg, wp, lp);
}

static void copyFailureLogToClipboard() {
  if (failureLogPath.empty() || !OpenClipboard(mainWindow)) return;
  EmptyClipboard();
  size_t bytes = (failureLogPath.size() + 1) * sizeof(wchar_t);
  HGLOBAL mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
  if (mem) {
    void* dst = GlobalLock(mem);
    if (dst) {
      memcpy(dst, failureLogPath.c_str(), bytes);
      GlobalUnlock(mem);
      if (!SetClipboardData(CF_UNICODETEXT, mem)) GlobalFree(mem);
    } else {
      GlobalFree(mem);
    }
  }
  CloseClipboard();
  HWND copyBtn = GetDlgItem(activePage, 60008);
  if (copyBtn) {
    SetWindowTextW(copyBtn, L"已复制");
    InvalidateRect(copyBtn, nullptr, TRUE);
    SetTimer(mainWindow, 60011, 1800, nullptr);
  }
}

static LRESULT CALLBACK skinProc(HWND window, UINT msg, WPARAM wp, LPARAM lp, UINT_PTR, DWORD_PTR) {
  if (window == activePage && msg == WM_WINDOWPOSCHANGING) {
    auto pos = (WINDOWPOS*)lp;
    pos->x = 0; pos->y = 0; pos->cx = px(W); pos->cy = px(H);
    pos->hwndInsertAfter = HWND_BOTTOM;
    pos->flags &= ~(SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
  }
  if (msg == WM_ERASEBKGND) { paintField(window, (HDC)wp); return 1; }
  if (msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORDLG) {
    HDC dc = (HDC)wp;
    if (msg == WM_CTLCOLOREDIT) {
      SetBkMode(dc, OPAQUE);
      SetBkColor(dc, pal.bg);
      SetTextColor(dc, pal.ink);
    } else {
      SetBkMode(dc, TRANSPARENT);
      SetTextColor(dc, pal.graphite);
    }
    return (LRESULT)bgBrush;
  }
  if (msg == WM_DRAWITEM) { drawButton((DRAWITEMSTRUCT*)lp); return TRUE; }
  if (msg == WM_COMMAND && LOWORD(wp) == 60008 && HIWORD(wp) == BN_CLICKED) {
    copyFailureLogToClipboard();
    return 0;
  }
  if (msg == WM_COMMAND && HIWORD(wp) == BN_CLICKED && (HWND)lp == purgeCheck) {
    syncPurgeAction();
  }
  if (window == mainWindow) {
    if (msg == WM_APP + 20) { Skin(window, activePage, (const wchar_t*)lp, 6); return 0; }
    if (msg == WM_APP + 21) { onModalCloseFinished(DWORD(wp)); return 0; }
    if (msg == WM_APP + 22) {
      struct ModalRequest { HWND parent; const wchar_t* message; const wchar_t* closeCmd; const wchar_t* errFile; };
      auto* req = reinterpret_cast<const ModalRequest*>(lp);
      return req ? confirmCloseRunningOnUiThread(req->parent, req->message, req->closeCmd, req->errFile) : 0;
    }
    if (msg == WM_DPICHANGED) { dpi = HIWORD(wp); layout((RECT*)lp); return 0; }
    if (msg == WM_DISPLAYCHANGE || msg == WM_SETTINGCHANGE) { layout(); return 0; }
    if (msg == WM_TIMER && wp == 60011) {
      KillTimer(window, 60011);
      HWND copyBtn = activePage ? GetDlgItem(activePage, 60008) : nullptr;
      if (copyBtn) { SetWindowTextW(copyBtn, L"复制"); InvalidateRect(copyBtn, nullptr, TRUE); }
      return 0;
    }
    if (msg == WM_TIMER && wp == 60010) {
      if (modalActive) {
        lastFrame = GetTickCount64();
        return 0;
      }
      if (extraSpace() != reservedExtra) layout();
      BOOL animate = TRUE;
      SystemParametersInfo(SPI_GETCLIENTAREAANIMATION, 0, &animate, 0);
      ULONGLONG now = GetTickCount64();
      if (animate && IsWindowVisible(window) && !IsIconic(window)) {
        double dt = std::min<ULONGLONG>(100, now - lastFrame) * 0.001;
        double targetLive = progressing() ? 1.0 : 0.0;
        liveLevel += (targetLive - liveLevel) * 0.08;
        double speed = (pageMode == 6 || pageMode == 4) ? 0.20 : purgeChecked() ? 0.45 : (1.0 + liveLevel * 0.90);
        fieldTime += dt * speed;
        makeField();
        // Active page has WS_CLIPCHILDREN so invalidating activePage repaints the full perimeter without flickering Edit.
        if (activePage) {
          InvalidateRect(activePage, nullptr, TRUE);
          HWND emblem = GetDlgItem(activePage, 60002);
          if (emblem) InvalidateRect(emblem, nullptr, FALSE);
        }
      }
      lastFrame = now;
      return 0;
    }
    if (msg == WM_CLOSE) {
      if (modalActive) {
        if (!modalBusy) { modalResult = -1; modalDone = true; }
        return 0;
      }
      if (!progressing()) SendMessage(window, WM_COMMAND, IDCANCEL, 0);
      return 0;
    }
    if (msg == WM_COMMAND && LOWORD(wp) == 60001) {
      if (modalActive) {
        if (!modalBusy) { modalResult = -1; modalDone = true; }
        return 0;
      }
      if (!progressing()) SendMessage(window, WM_COMMAND, IDCANCEL, 0);
      return 0;
    }
    if (msg == WM_ACTIVATE) InvalidateRect(GetDlgItem(window, 60001), nullptr, TRUE);
    if (msg == WM_DESTROY) {
      KillTimer(window, 60010);
      KillTimer(window, 60011);
      if (modalWorker) { CloseHandle(modalWorker); modalWorker = nullptr; }
      if (modalSurface) { DeleteObject(modalSurface); modalSurface = nullptr; }
      if (modalBackdrop) { DeleteObject(modalBackdrop); modalBackdrop = nullptr; }
      if (field) { DeleteObject(field); field = nullptr; }
      for (auto font : {regular, regular13, buttonFont, modalTextFont, mono, monoPct, closeFont}) if (font) DeleteObject(font);
      regular = regular13 = buttonFont = modalTextFont = mono = monoPct = closeFont = nullptr;
      if (bgBrush) { DeleteObject(bgBrush); bgBrush = nullptr; }
      tipWindow = nullptr;
      if (graphicsToken) { GdiplusShutdown(graphicsToken); graphicsToken = 0; }
    }
  }
  if (msg == WM_NCHITTEST) {
    auto hit = DefSubclassProc(window, msg, wp, lp);
    if (hit == HTCLIENT) {
      POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
      RECT close; GetWindowRect(GetDlgItem(mainWindow, 60001), &close);
      if (PtInRect(&close, p)) return HTCLIENT;
      ScreenToClient(mainWindow, &p);
      if (p.y >= 0 && p.y < px(TITLE)) return window == mainWindow ? HTCAPTION : HTTRANSPARENT;
    }
    return hit;
  }
  return DefSubclassProc(window, msg, wp, lp);
}

static HWND label(HWND parent, int id, const wchar_t* text) {
  HWND control = CreateWindowW(L"STATIC", text, WS_CHILD | WS_VISIBLE | SS_NOPREFIX, 0, 0, 0, 0, parent, (HMENU)(INT_PTR)id, skinModule, nullptr);
  SendMessage(control, WM_SETFONT, (WPARAM)regular, TRUE);
  SetWindowSubclass(control, labelProc, 4, 0);
  return control;
}

static void parseFailureMessage(const wchar_t* raw) {
  failureSummary.clear();
  failureLogPath.clear();
  hasFailureLog = false;
  if (!raw || !raw[0]) {
    failureSummary = L"安装未完成，原有程序与数据保留。";
    return;
  }
  std::wstring text(raw);
  size_t pipe = text.find(L'|');
  if (pipe != std::wstring::npos) {
    failureSummary = text.substr(0, pipe);
    failureLogPath = text.substr(pipe + 1);
  } else {
    size_t colon = text.find(L'：');
    if (colon != std::wstring::npos && colon + 3 < text.size() &&
        ((iswalpha(text[colon + 1]) && text[colon + 2] == L':' && (text[colon + 3] == L'\\' || text[colon + 3] == L'/')) ||
         (text[colon + 1] == L'\\' && text[colon + 2] == L'\\'))) {
      failureSummary = text.substr(0, colon);
      if (!failureSummary.empty() && failureSummary.back() != L'。') failureSummary.push_back(L'。');
      failureLogPath = text.substr(colon + 1);
    } else {
      failureSummary = text;
    }
  }
  hasFailureLog = !failureLogPath.empty();
}

extern "C" void __stdcall Skin(HWND parent, HWND page, const wchar_t* message, int mode) {
  activePage = page;
  pageMode = mode;
  pathField = nullptr;
  purgeCheck = nullptr;
  hasFailureLog = false;
  if (progressing()) SetProp(parent, L"progress", (HANDLE)1);
  else RemoveProp(parent, L"progress");

  if (!mainWindow) {
    mainWindow = parent;
    dpi = GetDpiForWindow(parent);
    INITCOMMONCONTROLSEX icc = {sizeof(icc), ICC_WIN95_CLASSES};
    InitCommonControlsEx(&icc);
    hasCascadiaMono = detectFontFamily(L"Cascadia Mono");
    GdiplusStartupInput input; GdiplusStartup(&graphicsToken, &input, nullptr);
    SetWindowLongPtr(parent, GWL_STYLE, WS_POPUP | WS_SYSMENU | WS_CLIPCHILDREN);
    SetWindowLongPtr(parent, GWL_EXSTYLE, WS_EX_APPWINDOW);
    SetDialogDpiChangeBehavior(parent, DDC_DISABLE_ALL, DDC_DISABLE_ALL);
    SetWindowPos(parent, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
    int corner = 2; DWMNCRENDERINGPOLICY policy = DWMNCRP_ENABLED; MARGINS margins = {1, 1, 1, 1};
    DwmSetWindowAttribute(parent, DWMWA_NCRENDERING_POLICY, &policy, sizeof policy);
    DwmExtendFrameIntoClientArea(parent, &margins);
    DwmSetWindowAttribute(parent, 33, &corner, sizeof corner);
    refreshTheme();
    SetWindowSubclass(parent, skinProc, 1, 0);
    tipWindow = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, nullptr, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, parent, nullptr, skinModule, nullptr);
    if (tipWindow) SendMessageW(tipWindow, TTM_SETMAXTIPWIDTH, 0, 420);
    HWND close = CreateWindowW(L"BUTTON", L"关闭", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW, 0, 0, 0, 0, parent, (HMENU)60001, skinModule, nullptr);
    ownerButton(close);
    SendMessage(parent, WM_CHANGEUISTATE, MAKEWPARAM(UIS_SET, UISF_HIDEFOCUS), 0);
    lastFrame = GetTickCount64();
    SetTimer(parent, 60010, 33, nullptr);
  }

  HWND next = GetDlgItem(parent, IDOK), cancel = GetDlgItem(parent, IDCANCEL);
  ownerButton(next);
  ownerButton(cancel);
  ShowWindow(GetDlgItem(parent, 3), SW_HIDE);
  ShowWindow(next, progressing() || mode == 6 ? SW_HIDE : SW_SHOW);
  ShowWindow(cancel, mode == 6 ? SW_SHOW : SW_HIDE);
  EnableWindow(cancel, !progressing());
  SendMessage(parent, DM_SETDEFID, mode == 6 ? IDCANCEL : IDOK, 0);

  for (HWND child = GetWindow(parent, GW_CHILD); child; child = GetWindow(child, GW_HWNDNEXT)) {
    int id = GetDlgCtrlID(child);
    if (child != page && child != next && child != cancel && id != 60001 && id != 60020) {
      SetWindowSubclass(child, hiddenChromeProc, 6, 0);
      ShowWindow(child, SW_HIDE);
    }
  }
  SetDialogDpiChangeBehavior(page, DDC_DISABLE_ALL, DDC_DISABLE_ALL);
  SetWindowLongPtr(page, GWL_STYLE, GetWindowLongPtr(page, GWL_STYLE) | WS_CLIPSIBLINGS | WS_CLIPCHILDREN);
  SetWindowSubclass(page, skinProc, 1, 0);
  ShowWindow(page, SW_SHOW);

  if (!GetDlgItem(page, 60002)) label(page, 60002, L"XwX Deck");

  if (progressing()) {
    liveLevel = 1.0;
    emitRipple(true);
    HWND bar = GetDlgItem(page, 1004);
    for (HWND child = GetWindow(page, GW_CHILD); child; child = GetWindow(child, GW_HWNDNEXT)) {
      int id = GetDlgCtrlID(child);
      if (id != 1004 && id != 60002) {
        SetWindowSubclass(child, hiddenChromeProc, 6, 0);
        ShowWindow(child, SW_HIDE);
      }
    }
    label(page, 60004, mode == 5 ? L"卸载中" : L"安装中");
    label(page, 60005, L"0%");
    SetWindowTheme(bar, L"", L"");
    SetWindowLongPtr(bar, GWL_STYLE, GetWindowLongPtr(bar, GWL_STYLE) & ~(WS_BORDER | WS_DLGFRAME));
    SetWindowLongPtr(bar, GWL_EXSTYLE, GetWindowLongPtr(bar, GWL_EXSTYLE) & ~(WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME));
    SetWindowSubclass(bar, progressProc, 7, 0);
    SetWindowPos(bar, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
    ShowWindow(bar, SW_SHOW);
  } else if (mode == 1) {
    emitRipple(false);
  } else if (mode == 4) {
    emitRipple(true);
  }

  if (mode == 6) {
    ShowWindow(GetDlgItem(page, 1004), SW_HIDE);
    ShowWindow(GetDlgItem(page, 60004), SW_HIDE);
    ShowWindow(GetDlgItem(page, 60005), SW_HIDE);
    parseFailureMessage(message);
    HWND reason = label(page, 60006, failureSummary.c_str());
    SetProp(reason, L"error", (HANDLE)1);
    if (hasFailureLog) {
      HWND logCtl = label(page, 60007, failureLogPath.c_str());
      attachTooltip(logCtl, failureLogPath.c_str());
      HWND copyBtn = CreateWindowW(L"BUTTON", L"复制", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW, 0, 0, 0, 0, page, (HMENU)60008, skinModule, nullptr);
      ownerButton(copyBtn);
    }
    SetWindowTextW(cancel, L"关闭");
  }

  EnableMenuItem(GetSystemMenu(parent, FALSE), SC_CLOSE, MF_BYCOMMAND | (progressing() ? MF_GRAYED : MF_ENABLED));
  DrawMenuBar(parent);
  EnableWindow(GetDlgItem(parent, 60001), !progressing());
  layout();
}

extern "C" void __stdcall Field(HWND window, int kind) {
  SetProp(window, L"fieldKind", (HANDLE)INT_PTR(kind + 1));
  SendMessage(window, WM_SETFONT, (WPARAM)regular, TRUE);
  if (kind == 3) SetProp(window, L"error", (HANDLE)1);
  if (kind == 0) {
    pathField = window;
    SetWindowTheme(window, L"", L"");
    SetWindowLongPtr(window, GWL_STYLE, GetWindowLongPtr(window, GWL_STYLE) & ~WS_BORDER);
    SetWindowLongPtr(window, GWL_EXSTYLE, GetWindowLongPtr(window, GWL_EXSTYLE) & ~WS_EX_CLIENTEDGE);
    SendMessage(window, WM_SETFONT, (WPARAM)mono, TRUE);
    SendMessage(window, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, 0);
    SetWindowSubclass(window, editProc, 3, 0);
    attachTooltip(window, L"安装位置");
    SetWindowPos(window, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
  } else if (kind == 1) {
    ownerButton(window);
    attachTooltip(window, L"选择安装文件夹");
  } else if (kind == 9 || kind == 10 || kind == 12) {
    if (kind == 12) {
      purgeCheck = window;
      attachTooltip(window, L"同时清除配置、账号、日志与 Trace 数据");
    }
    SetWindowSubclass(window, checkboxProc, 8, 0);
  } else {
    // nsDialogs labels carry WS_EX_TRANSPARENT, which bypasses parent WS_CLIPCHILDREN during 30fps background paints.
    // Strip it so paintLabel's seamless background blit is never overwritten by activePage.
    SetWindowLongPtr(window, GWL_EXSTYLE, GetWindowLongPtr(window, GWL_EXSTYLE) & ~WS_EX_TRANSPARENT);
    SetWindowSubclass(window, labelProc, 4, 0);
    SetWindowPos(window, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
  }
  layout();
}

// NSIS executes sections on a worker. Create failure controls on their owner's UI thread.
extern "C" void __stdcall Failure(HWND parent, const wchar_t* message) {
  SendMessage(parent, WM_APP + 20, 0, (LPARAM)message);
}

// =========================================================================
// Centered Frosted Paper-Ink In-Window Confirmation Modal
// =========================================================================
static void blurBitmapBGRA(Bitmap& bitmap, int radius) {
  int w = int(bitmap.GetWidth()), h = int(bitmap.GetHeight());
  if (w < 2 || h < 2 || radius < 1) return;
  Rect lockRect(0, 0, w, h);
  BitmapData data = {};
  if (bitmap.LockBits(&lockRect, ImageLockModeRead | ImageLockModeWrite, PixelFormat32bppARGB, &data) != Ok) return;
  BYTE* base = static_cast<BYTE*>(data.Scan0);
  int stride = data.Stride;
  std::vector<uint32_t> buf(size_t(w) * size_t(h));
  std::vector<uint32_t> tmp(size_t(w) * size_t(h));
  for (int y = 0; y < h; ++y) {
    memcpy(&buf[size_t(y) * w], base + y * stride, size_t(w) * 4);
  }
  const int div = radius * 2 + 1;
  for (int pass = 0; pass < 2; ++pass) {
    // Horizontal sliding box blur
    for (int y = 0; y < h; ++y) {
      const uint32_t* src = &buf[size_t(y) * w];
      uint32_t* dst = &tmp[size_t(y) * w];
      int sb = 0, sg = 0, sr = 0;
      for (int i = -radius; i <= radius; ++i) {
        uint32_t c = src[std::clamp(i, 0, w - 1)];
        sb += int(c & 0xFF);
        sg += int((c >> 8) & 0xFF);
        sr += int((c >> 16) & 0xFF);
      }
      for (int x = 0; x < w; ++x) {
        dst[x] = 0xFF000000u | (uint32_t(sr / div) << 16) | (uint32_t(sg / div) << 8) | uint32_t(sb / div);
        uint32_t sub = src[std::clamp(x - radius, 0, w - 1)];
        uint32_t add = src[std::clamp(x + radius + 1, 0, w - 1)];
        sb += int(add & 0xFF) - int(sub & 0xFF);
        sg += int((add >> 8) & 0xFF) - int((sub >> 8) & 0xFF);
        sr += int((add >> 16) & 0xFF) - int((sub >> 16) & 0xFF);
      }
    }
    // Vertical sliding box blur
    for (int x = 0; x < w; ++x) {
      int sb = 0, sg = 0, sr = 0;
      for (int i = -radius; i <= radius; ++i) {
        uint32_t c = tmp[size_t(std::clamp(i, 0, h - 1)) * w + x];
        sb += int(c & 0xFF);
        sg += int((c >> 8) & 0xFF);
        sr += int((c >> 16) & 0xFF);
      }
      for (int y = 0; y < h; ++y) {
        buf[size_t(y) * w + x] = 0xFF000000u | (uint32_t(sr / div) << 16) | (uint32_t(sg / div) << 8) | uint32_t(sb / div);
        uint32_t sub = tmp[size_t(std::clamp(y - radius, 0, h - 1)) * w + x];
        uint32_t add = tmp[size_t(std::clamp(y + radius + 1, 0, h - 1)) * w + x];
        sb += int(add & 0xFF) - int(sub & 0xFF);
        sg += int((add >> 8) & 0xFF) - int((sub >> 8) & 0xFF);
        sr += int((add >> 16) & 0xFF) - int((sub >> 16) & 0xFF);
      }
    }
  }
  for (int y = 0; y < h; ++y) {
    memcpy(base + y * stride, &buf[size_t(y) * w], size_t(w) * 4);
  }
  bitmap.UnlockBits(&data);
}

static void addRoundRectPath(GraphicsPath& path, REAL x, REAL y, REAL w, REAL h, REAL radius) {
  REAL d = std::min({radius * 2.0f, w, h});
  if (d <= 1.0f) {
    path.AddRectangle(RectF(x, y, w, h));
    return;
  }
  path.AddArc(x, y, d, d, 180, 90);
  path.AddArc(x + w - d, y, d, d, 270, 90);
  path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
  path.AddArc(x, y + h - d, d, d, 90, 90);
  path.CloseFigure();
}

static void blurMask1Ch(std::vector<uint8_t>& mask, std::vector<uint8_t>& tmp, int w, int h, int radius) {
  if (w < 2 || h < 2 || radius < 1) return;
  const int div = radius * 2 + 1;
  for (int pass = 0; pass < 2; ++pass) {
    for (int y = 0; y < h; ++y) {
      const uint8_t* src = &mask[size_t(y) * w];
      uint8_t* dst = &tmp[size_t(y) * w];
      int sum = 0;
      for (int i = -radius; i <= radius; ++i) sum += src[std::clamp(i, 0, w - 1)];
      for (int x = 0; x < w; ++x) {
        dst[x] = uint8_t(sum / div);
        sum += int(src[std::clamp(x + radius + 1, 0, w - 1)]) - int(src[std::clamp(x - radius, 0, w - 1)]);
      }
    }
    for (int x = 0; x < w; ++x) {
      int sum = 0;
      for (int i = -radius; i <= radius; ++i) sum += tmp[size_t(std::clamp(i, 0, h - 1)) * w + x];
      for (int y = 0; y < h; ++y) {
        mask[size_t(y) * w + x] = uint8_t(sum / div);
        sum += int(tmp[size_t(std::clamp(y + radius + 1, 0, h - 1)) * w + x]) - int(tmp[size_t(std::clamp(y - radius, 0, h - 1)) * w + x]);
      }
    }
  }
}

static void addKeyShadowLayer(
  std::vector<uint32_t>& dst, int pw, int ph,
  RECT cardPx, int radPx, int offsetY, int spreadPx, int blurRadius,
  BYTE sr, BYTE sg, BYTE sb, double opacity
) {
  int x0 = cardPx.left - spreadPx;
  int y0 = cardPx.top - spreadPx + offsetY;
  int x1 = cardPx.right + spreadPx;
  int y1 = cardPx.bottom + spreadPx + offsetY;
  if (x1 <= x0 || y1 <= y0) return;
  int r = std::max(0, radPx + spreadPx);

  std::vector<uint8_t> mask(size_t(pw) * size_t(ph), 0);
  std::vector<uint8_t> tmp(size_t(pw) * size_t(ph), 0);
  int minY = std::max(0, y0), maxY = std::min(ph, y1);
  int minX = std::max(0, x0), maxX = std::min(pw, x1);
  for (int y = minY; y < maxY; ++y) {
    uint8_t* row = &mask[size_t(y) * pw];
    int dy = 0;
    if (y < y0 + r) dy = (y0 + r) - y;
    else if (y >= y1 - r) dy = y - (y1 - r - 1);
    int insetX = 0;
    if (dy > 0 && r > 0) {
      double inside = double(r) * double(r) - double(dy) * double(dy);
      insetX = inside > 0.0 ? int(ceil(double(r) - sqrt(inside))) : r;
    }
    int rx0 = std::max(minX, x0 + insetX);
    int rx1 = std::min(maxX, x1 - insetX);
    if (rx1 > rx0) memset(row + rx0, 255, size_t(rx1 - rx0));
  }

  blurMask1Ch(mask, tmp, pw, ph, std::clamp(blurRadius, 1, 64));

  for (size_t i = 0; i < dst.size(); ++i) {
    if (mask[i] == 0) continue;
    double a = (double(mask[i]) / 255.0) * opacity;
    if (a <= 0.001) continue;
    uint32_t bg = dst[i];
    double inv = 1.0 - a;
    uint32_t ob = uint32_t(round(double(bg & 0xFF) * inv + double(sb) * a));
    uint32_t og = uint32_t(round(double((bg >> 8) & 0xFF) * inv + double(sg) * a));
    uint32_t or_ = uint32_t(round(double((bg >> 16) & 0xFF) * inv + double(sr) * a));
    dst[i] = 0xFF000000u | (std::min(255u, or_) << 16) | (std::min(255u, og) << 8) | std::min(255u, ob);
  }
}

static void rebuildModalBackdrop() {
  int pw = std::max(1, px(W)), ph = std::max(1, px(H));
  Bitmap bmp(pw, ph, PixelFormat32bppARGB);
  Graphics g(&bmp);
  g.Clear(col(pal.bg));
  g.SetSmoothingMode(SmoothingModeAntiAlias);
  g.SetPixelOffsetMode(PixelOffsetModeHighQuality);
  g.SetTextRenderingHint(TextRenderingHintAntiAliasGridFit);

  if (field) {
    Bitmap* srcField = Bitmap::FromHBITMAP(field, nullptr);
    if (srcField) {
      g.DrawImage(srcField, 0, 0, pw, ph);
      delete srcField;
    }
  }

  // Draw the underlying Ready page at realistic presence before applying tight frosted-glass blur.
  float emblemScale = std::min(1.0f, std::min(float(std::max(24, artHeight - (compactMode ? 6 : 26))) / 68.0f, float(W - 2 * gutter) / 180.0f));
  emblemScale = std::max(0.32f, emblemScale);
  int emblemW = int(round(172.0f * emblemScale));
  int emblemH = int(round(68.0f * emblemScale));
  int hCy = int(round(heroCenterY()));
  RECT emblemPx = {px((W - emblemW) / 2), px(std::max(4, hCy - emblemH / 2)), px((W + emblemW) / 2), px(std::max(4, hCy - emblemH / 2) + emblemH)};
  drawGeometricEmblemOn(g, emblemPx, 255);

  if (pageMode == 0) {
    RECT box = pathBoxLogicalRect();
    REAL bx = REAL(px(box.left)) + 0.5f, by = REAL(px(box.top)) + 0.5f;
    REAL bw = std::max(1.0f, REAL(px(box.right - box.left)) - 1.0f);
    REAL bh = std::max(1.0f, REAL(px(box.bottom - box.top)) - 1.0f);
    GraphicsPath boxPath;
    addRoundRectPath(boxPath, bx, by, bw, bh, REAL(px(9)));
    SolidBrush boxFill(col(pal.bg));
    g.FillPath(&boxFill, &boxPath);
    Pen boxBorder(col(pal.border), 1.0f);
    g.DrawPath(&boxBorder, &boxPath);

    wchar_t pathText[512] = {};
    if (pathField) GetWindowTextW(pathField, pathText, 512);
    if (pathText[0]) {
      FontFamily monoFam(hasCascadiaMono ? L"Cascadia Mono" : L"Consolas");
      Font pathFont(&monoFam, REAL(px(12)), FontStyleRegular, UnitPixel);
      SolidBrush pathBrush(col(pal.ink));
      StringFormat pathFmt;
      pathFmt.SetLineAlignment(StringAlignmentCenter);
      pathFmt.SetTrimming(StringTrimmingEllipsisCharacter);
      pathFmt.SetFormatFlags(StringFormatFlagsNoWrap);
      RectF pathRc(REAL(px(box.left + 12)), REAL(px(box.top)), std::max(1.0f, REAL(px(box.right - box.left - 78))), REAL(px(box.bottom - box.top)));
      g.DrawString(pathText, -1, &pathFont, pathRc, &pathFmt, &pathBrush);
    }

    FontFamily uiFam(L"Microsoft YaHei UI");
    Font browseFont(&uiFam, REAL(px(12)), FontStyleRegular, UnitPixel);
    SolidBrush browseBrush(col(pal.graphite));
    StringFormat browseFmt;
    browseFmt.SetAlignment(StringAlignmentCenter);
    browseFmt.SetLineAlignment(StringAlignmentCenter);
    RectF browseRc(REAL(px(box.right - 58)), REAL(px(box.top)), REAL(px(54)), REAL(px(box.bottom - box.top)));
    g.DrawString(L"更改", -1, &browseFont, browseRc, &browseFmt, &browseBrush);

    // Soften the bottom primary button to 45% so it glows subtly through the frost without competing with 确认.
    HWND okBtn = GetDlgItem(mainWindow, IDOK);
    int btnH = compactMode ? 34 : 36;
    int btnY = compactMode ? H - 50 : H - 68;
    int okW = measurePrimaryButtonWidth(okBtn);
    int okX = (W - okW) / 2;
    GraphicsPath btnPath;
    addRoundRectPath(btnPath, REAL(px(okX)), REAL(px(btnY)), REAL(px(okW)), REAL(px(btnH)), REAL(px(9)));
    SolidBrush btnFill(col(pal.btnBg, 115));
    g.FillPath(&btnFill, &btnPath);

    wchar_t okText[64] = L"安装";
    if (okBtn) {
      GetWindowTextW(okBtn, okText, 64);
      for (unsigned i = 0; okText[i] && okText[i + 1]; ++i) {
        if (okText[i] == L'(' && okText[i + 1] == L'&') { okText[i] = 0; break; }
      }
    }
    Font okFont(&uiFam, REAL(px(13)), FontStyleRegular, UnitPixel);
    SolidBrush okBrush(col(pal.btnInk, 140));
    StringFormat okFmt;
    okFmt.SetAlignment(StringAlignmentCenter);
    okFmt.SetLineAlignment(StringAlignmentCenter);
    RectF okRc(REAL(px(okX)), REAL(px(btnY)), REAL(px(okW)), REAL(px(btnH)));
    g.DrawString(okText, -1, &okFont, okRc, &okFmt, &okBrush);
  }

  // Tight 2px frosted-glass blur (matches main app backdrop-blur-[2px]) + luminous translucent veil
  blurBitmapBGRA(bmp, std::clamp(px(2), 1, 10));

  SolidBrush veil(darkMode ? Color(143, 24, 24, 26) : Color(122, 255, 255, 255));
  g.FillRectangle(&veil, 0, 0, pw, ph);

  HBITMAP next = nullptr;
  bmp.GetHBITMAP(col(pal.bg), &next);
  if (next) {
    if (modalBackdrop) DeleteObject(modalBackdrop);
    modalBackdrop = next;
  }
  if (fallbackBorder && modalBackdrop) {
    HDC dc = CreateCompatibleDC(nullptr);
    auto old = SelectObject(dc, modalBackdrop);
    RECT all = {0, 0, pw, ph};
    HBRUSH edge = CreateSolidBrush(pal.winBorder);
    FrameRect(dc, &all, edge);
    DeleteObject(edge);
    SelectObject(dc, old);
    DeleteDC(dc);
  }
}

static void rebuildModalSurface() {
  int pw = std::max(1, px(W)), ph = std::max(1, px(H));
  Bitmap bmp(pw, ph, PixelFormat32bppARGB);
  {
    Graphics g(&bmp);
    g.Clear(col(pal.bg));
    if (modalBackdrop) {
      Bitmap* src = Bitmap::FromHBITMAP(modalBackdrop, nullptr);
      if (src) {
        g.DrawImage(src, 0, 0, pw, ph);
        delete src;
      }
    }
  }

  RECT cardPx = {px(modalCardLogical.left), px(modalCardLogical.top), px(modalCardLogical.right), px(modalCardLogical.bottom)};
  int radPx = px(12);

  // Exact 3-layer --shadow-key from src/renderer/styles.css (negative spreads -5px, -14px)
  Rect lockRect(0, 0, pw, ph);
  BitmapData data = {};
  if (bmp.LockBits(&lockRect, ImageLockModeRead | ImageLockModeWrite, PixelFormat32bppARGB, &data) == Ok) {
    BYTE* base = static_cast<BYTE*>(data.Scan0);
    int stride = data.Stride;
    std::vector<uint32_t> pixels(size_t(pw) * size_t(ph));
    for (int y = 0; y < ph; ++y) memcpy(&pixels[size_t(y) * pw], base + y * stride, size_t(pw) * 4);

    if (darkMode) {
      addKeyShadowLayer(pixels, pw, ph, cardPx, radPx, px(28), -px(14), px(24), 0, 0, 0, 0.48);
      addKeyShadowLayer(pixels, pw, ph, cardPx, radPx, px(12), -px(5), px(12), 0, 0, 0, 0.40);
      addKeyShadowLayer(pixels, pw, ph, cardPx, radPx, px(1), 0, std::max(1, px(2)), 0, 0, 0, 0.36);
    } else {
      addKeyShadowLayer(pixels, pw, ph, cardPx, radPx, px(26), -px(14), px(22), 36, 44, 54, 0.13);
      addKeyShadowLayer(pixels, pw, ph, cardPx, radPx, px(10), -px(5), px(10), 36, 44, 54, 0.09);
      addKeyShadowLayer(pixels, pw, ph, cardPx, radPx, px(1), 0, std::max(1, px(1)), 36, 44, 54, 0.06);
    }

    for (int y = 0; y < ph; ++y) memcpy(base + y * stride, &pixels[size_t(y) * pw], size_t(pw) * 4);
    bmp.UnlockBits(&data);
  }

  {
    Graphics g(&bmp);
    g.SetSmoothingMode(SmoothingModeAntiAlias);
    g.SetPixelOffsetMode(PixelOffsetModeHighQuality);
    REAL cx = REAL(cardPx.left), cy = REAL(cardPx.top);
    REAL cw = REAL(cardPx.right - cardPx.left), ch = REAL(cardPx.bottom - cardPx.top);
    REAL rad = REAL(radPx);

    GraphicsPath cardPath;
    addRoundRectPath(cardPath, cx + 0.5f, cy + 0.5f, std::max(1.0f, cw - 1.0f), std::max(1.0f, ch - 1.0f), rad);
    SolidBrush fillBrush(darkMode ? Color(255, 39, 39, 39) : Color(255, 255, 255, 255));
    g.FillPath(&fillBrush, &cardPath);

    Pen borderPen(darkMode ? Color(255, 69, 69, 69) : Color(255, 222, 222, 222), 1.0f);
    g.DrawPath(&borderPen, &cardPath);

    if (darkMode) {
      Pen topSpec(Color(18, 255, 255, 255), 1.0f);
      g.DrawLine(&topSpec, cx + rad, cy + 1.5f, cx + cw - rad, cy + 1.5f);
    }
  }

  HBITMAP next = nullptr;
  bmp.GetHBITMAP(col(pal.bg), &next);
  if (next) {
    if (modalSurface) DeleteObject(modalSurface);
    modalSurface = next;
  }
}

static int drawMultilineText(HDC dc, const std::wstring& text, RECT bounds, int lineGapPx, bool measureOnly) {
  int totalH = 0;
  size_t pos = 0;
  int lineIndex = 0;
  while (pos <= text.size()) {
    size_t nl = text.find(L'\n', pos);
    std::wstring line = (nl == std::wstring::npos) ? text.substr(pos) : text.substr(pos, nl - pos);
    if (!line.empty() && line.back() == L'\r') line.pop_back();
    if (lineIndex > 0) totalH += lineGapPx;
    RECT lineRc = {bounds.left, bounds.top + totalH, bounds.right, bounds.bottom};
    RECT calc = {bounds.left, 0, bounds.right, 0};
    DrawTextW(dc, line.c_str(), -1, &calc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
    int h = std::max(1, int(calc.bottom));
    if (!measureOnly) {
      lineRc.bottom = lineRc.top + h;
      DrawTextW(dc, line.c_str(), -1, &lineRc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
    }
    totalH += h;
    lineIndex++;
    if (nl == std::wstring::npos) break;
    pos = nl + 1;
  }
  return totalH;
}

static void layoutModal() {
  if (!modalActive || !modalOverlay) return;
  move(modalOverlay, 0, 0, W, H);
  HWND closeBtn = GetDlgItem(mainWindow, 60001);
  if (closeBtn) {
    SetWindowPos(closeBtn, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    SetWindowPos(modalOverlay, closeBtn, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    EnableWindow(closeBtn, !modalBusy);
    InvalidateRect(closeBtn, nullptr, TRUE);
  } else {
    SetWindowPos(modalOverlay, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
  }

  int cardW = std::min(416, std::max(216, W - 32));
  int padX = W < 360 ? 18 : 24;
  int padTop = compactMode ? 18 : 22;
  int padBottom = compactMode ? 16 : 20;
  int innerW = std::max(120, cardW - 2 * padX);
  int msgH = 22;
  int errH = 0;

  HDC dc = GetDC(modalOverlay);
  if (dc) {
    auto old = SelectObject(dc, modalTextFont ? modalTextFont : buttonFont);
    RECT rc = {0, 0, px(innerW), 0};
    int measuredMsgPx = drawMultilineText(dc, modalMessage, rc, px(4), true);
    msgH = std::max(22, MulDiv(measuredMsgPx, 96, dpi) + 2);
    if (!modalError.empty()) {
      SelectObject(dc, regular);
      RECT er = {0, 0, px(innerW), 0};
      DrawTextW(dc, modalError.c_str(), -1, &er, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
      errH = std::max(18, MulDiv(er.bottom, 96, dpi) + 2);
    }
    SelectObject(dc, old);
    ReleaseDC(modalOverlay, dc);
  }

  int footGap = compactMode ? 16 : 22;
  int btnH = 34;
  int btnGap = 8;
  int cardH = padTop + msgH + (errH > 0 ? 10 + errH : 0) + footGap + btnH + padBottom;
  int cardLeft = (W - cardW) / 2;
  int cardTop = (H + 8 - cardH) / 2;
  cardTop = std::max(TITLE + 6, std::min(cardTop, H - cardH - 8));
  modalCardLogical = {cardLeft, cardTop, cardLeft + cardW, cardTop + cardH};

  const wchar_t* confirmLabel = modalBusy ? L"正在关闭…" : L"确认";
  if (modalConfirmBtn) SetWindowTextW(modalConfirmBtn, confirmLabel);
  int confirmW = std::max(82, measureTextLogicalWidth(modalConfirmBtn, buttonFont, confirmLabel) + 34);
  confirmW = std::min(innerW, confirmW);
  int cancelW = std::min(82, std::max(64, innerW - confirmW - btnGap));
  int btnY = modalCardLogical.bottom - padBottom - btnH;
  int confirmX = modalCardLogical.right - padX - confirmW;
  int cancelX = confirmX - btnGap - cancelW;

  if (modalConfirmBtn) {
    move(modalConfirmBtn, confirmX, btnY, confirmW, btnH);
    EnableWindow(modalConfirmBtn, !modalBusy);
    InvalidateRect(modalConfirmBtn, nullptr, TRUE);
  }
  if (modalCancelBtn) {
    move(modalCancelBtn, cancelX, btnY, cancelW, btnH);
    ShowWindow(modalCancelBtn, modalBusy ? SW_HIDE : SW_SHOW);
    EnableWindow(modalCancelBtn, !modalBusy);
    InvalidateRect(modalCancelBtn, nullptr, TRUE);
  }
  rebuildModalSurface();
  InvalidateRect(modalOverlay, nullptr, FALSE);
}

static void paintModalOverlay(HWND window, HDC dc) {
  RECT r; GetClientRect(window, &r);
  if (r.right <= 0 || r.bottom <= 0) return;

  HDC bufDc = CreateCompatibleDC(dc);
  HBITMAP bufBmp = CreateCompatibleBitmap(dc, r.right, r.bottom);
  auto oldBuf = SelectObject(bufDc, bufBmp);

  HBITMAP bgBmp = modalSurface ? modalSurface : modalBackdrop;
  if (bgBmp) {
    HDC srcDc = CreateCompatibleDC(dc);
    auto oldSrc = SelectObject(srcDc, bgBmp);
    BitBlt(bufDc, 0, 0, r.right, r.bottom, srcDc, 0, 0, SRCCOPY);
    SelectObject(srcDc, oldSrc); DeleteDC(srcDc);
  } else {
    FillRect(bufDc, &r, bgBrush);
  }

  // Modal typography
  int padX = W < 360 ? 18 : 24;
  int padTop = compactMode ? 18 : 22;
  RECT textRc = {
    px(modalCardLogical.left + padX),
    px(modalCardLogical.top + padTop),
    px(modalCardLogical.right - padX),
    px(modalCardLogical.bottom - 52)
  };
  SetBkMode(bufDc, TRANSPARENT);
  SetTextColor(bufDc, pal.ink);
  auto oldFont = SelectObject(bufDc, modalTextFont ? modalTextFont : buttonFont);
  int drawnMsgH = drawMultilineText(bufDc, modalMessage, textRc, px(4), false);

  if (!modalError.empty()) {
    SelectObject(bufDc, regular);
    SetTextColor(bufDc, darkMode ? RGB(238, 132, 121) : pal.danger);
    RECT errRc = {
      textRc.left,
      textRc.top + drawnMsgH + px(10),
      textRc.right,
      px(modalCardLogical.bottom - 50)
    };
    DrawTextW(bufDc, modalError.c_str(), -1, &errRc, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
  }
  SelectObject(bufDc, oldFont);

  BitBlt(dc, 0, 0, r.right, r.bottom, bufDc, 0, 0, SRCCOPY);
  SelectObject(bufDc, oldBuf); DeleteObject(bufBmp); DeleteDC(bufDc);
}

static std::wstring readUtf16File(const std::wstring& path) {
  if (path.empty()) return L"";
  HANDLE file = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (file == INVALID_HANDLE_VALUE) return L"";
  LARGE_INTEGER size = {};
  std::wstring out;
  if (GetFileSizeEx(file, &size) && size.QuadPart > 0 && size.QuadPart < 65536) {
    size_t bytes = size_t(size.QuadPart);
    std::vector<wchar_t> chars(bytes / 2 + 1, 0);
    DWORD read = 0;
    if (ReadFile(file, chars.data(), DWORD(bytes & ~size_t(1)), &read, nullptr) && read >= 2) {
      size_t count = read / 2;
      size_t start = (count > 0 && chars[0] == 0xFEFF) ? 1 : 0;
      out.assign(chars.data() + start, count - start);
      while (!out.empty() && (out.back() == L'\r' || out.back() == L'\n' || out.back() == L'\0')) out.pop_back();
    }
  }
  CloseHandle(file);
  return out;
}

struct CloseWorkerArgs {
  HWND parent;
  std::wstring command;
  std::wstring errorFile;
};

static unsigned __stdcall runCloseWorker(void* ctx) {
  std::unique_ptr<CloseWorkerArgs> args(static_cast<CloseWorkerArgs*>(ctx));
  if (!args->errorFile.empty()) DeleteFileW(args->errorFile.c_str());
  DWORD code = 1;
  STARTUPINFOW si = {};
  si.cb = sizeof(si);
  PROCESS_INFORMATION pi = {};
  std::vector<wchar_t> cmd(args->command.begin(), args->command.end());
  cmd.push_back(0);
  if (CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
    WaitForSingleObject(pi.hProcess, INFINITE);
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
  }
  PostMessageW(args->parent, WM_APP + 21, WPARAM(code), 0);
  return 0;
}

static void startModalClose() {
  if (!modalActive || modalBusy) return;
  if (modalCloseCmd.empty()) {
    modalResult = 1;
    modalDone = true;
    return;
  }
  modalBusy = true;
  modalError.clear();
  EnableMenuItem(GetSystemMenu(mainWindow, FALSE), SC_CLOSE, MF_BYCOMMAND | MF_GRAYED);
  layoutModal();

  auto* args = new CloseWorkerArgs{mainWindow, modalCloseCmd, modalErrFile};
  if (modalWorker) { CloseHandle(modalWorker); modalWorker = nullptr; }
  modalWorker = reinterpret_cast<HANDLE>(_beginthreadex(nullptr, 0, runCloseWorker, args, 0, nullptr));
  if (!modalWorker) {
    delete args;
    onModalCloseFinished(1);
  }
}

static void onModalCloseFinished(DWORD exitCode) {
  if (modalWorker) {
    WaitForSingleObject(modalWorker, 2000);
    CloseHandle(modalWorker);
    modalWorker = nullptr;
  }
  if (!modalActive) return;
  if (exitCode == 0) {
    modalBusy = false;
    modalResult = 1;
    modalDone = true;
    return;
  }
  modalBusy = false;
  modalError = readUtf16File(modalErrFile);
  if (modalError.empty()) modalError = L"无法关闭旧版，请先从托盘退出后重试";
  EnableMenuItem(GetSystemMenu(mainWindow, FALSE), SC_CLOSE, MF_BYCOMMAND | MF_ENABLED);
  layoutModal();
  if (modalConfirmBtn) SetFocus(modalConfirmBtn);
}

static LRESULT CALLBACK modalOverlayProc(HWND window, UINT msg, WPARAM wp, LPARAM lp) {
  if (msg == WM_ERASEBKGND) return 1;
  if (msg == WM_PAINT) {
    PAINTSTRUCT paint; HDC dc = BeginPaint(window, &paint);
    paintModalOverlay(window, dc);
    EndPaint(window, &paint);
    return 0;
  }
  if (msg == WM_PRINTCLIENT) {
    paintModalOverlay(window, (HDC)wp);
    return 0;
  }
  if (msg == WM_DRAWITEM) {
    drawButton((DRAWITEMSTRUCT*)lp);
    return TRUE;
  }
  if (msg == WM_COMMAND && HIWORD(wp) == BN_CLICKED) {
    int id = LOWORD(wp);
    if (id == 60021 && !modalBusy) {
      modalResult = 0;
      modalDone = true;
      return 0;
    }
    if (id == 60022 && !modalBusy) {
      startModalClose();
      return 0;
    }
  }
  if (msg == WM_LBUTTONUP && !modalBusy) {
    POINT pt = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    RECT cardPx = {px(modalCardLogical.left), px(modalCardLogical.top), px(modalCardLogical.right), px(modalCardLogical.bottom)};
    if (pt.y >= px(TITLE) && !PtInRect(&cardPx, pt)) {
      modalResult = 0;
      modalDone = true;
      return 0;
    }
  }
  if (msg == WM_NCHITTEST) {
    POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    RECT close; GetWindowRect(GetDlgItem(mainWindow, 60001), &close);
    if (PtInRect(&close, p)) return HTTRANSPARENT;
    ScreenToClient(mainWindow, &p);
    if (p.y >= 0 && p.y < px(TITLE)) return HTTRANSPARENT;
    return HTCLIENT;
  }
  if (msg == WM_KEYDOWN) {
    if (wp == VK_ESCAPE && !modalBusy) {
      modalResult = 0;
      modalDone = true;
      return 0;
    }
    if (wp == VK_RETURN && !modalBusy) {
      startModalClose();
      return 0;
    }
    if (wp == VK_TAB && !modalBusy && modalConfirmBtn) {
      SendMessage(mainWindow, WM_CHANGEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
      SetFocus(modalConfirmBtn);
      return 0;
    }
  }
  return DefWindowProcW(window, msg, wp, lp);
}

static int confirmCloseRunningOnUiThread(HWND parent, const wchar_t* message, const wchar_t* closeCommand, const wchar_t* errorFilePath) {
  if (!parent || !IsWindow(parent)) return 0;
  if (!mainWindow) mainWindow = parent;
  if (modalActive) return 0;

  if (!modalClassRegistered) {
    WNDCLASSEXW wc = {};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = modalOverlayProc;
    wc.hInstance = skinModule;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = L"XwXSetupModalOverlay";
    RegisterClassExW(&wc);
    modalClassRegistered = true;
  }

  modalMessage = (message && message[0]) ? message : L"检测到旧版 XwX Deck 正在运行，\n继续安装将立即关闭旧版，是否确认？";
  modalCloseCmd = closeCommand ? closeCommand : L"";
  modalErrFile = errorFilePath ? errorFilePath : L"";
  modalError.clear();
  modalActive = true;
  modalBusy = false;
  modalDone = false;
  modalResult = 0;

  bool pageWasEnabled = activePage && IsWindowEnabled(activePage);
  HWND okBtn = GetDlgItem(parent, IDOK);
  bool okWasEnabled = okBtn && IsWindowEnabled(okBtn);
  bool okWasVisible = okBtn && IsWindowVisible(okBtn);
  HWND prevFocus = GetFocus();
  if (activePage) EnableWindow(activePage, FALSE);
  if (okBtn) {
    EnableWindow(okBtn, FALSE);
    ShowWindow(okBtn, SW_HIDE);
  }

  rebuildModalBackdrop();

  modalOverlay = CreateWindowExW(
    0, L"XwXSetupModalOverlay", nullptr,
    WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
    0, 0, px(W), px(H), parent, (HMENU)60020, skinModule, nullptr
  );
  modalCancelBtn = CreateWindowW(
    L"BUTTON", L"取消",
    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
    0, 0, 0, 0, modalOverlay, (HMENU)60021, skinModule, nullptr
  );
  modalConfirmBtn = CreateWindowW(
    L"BUTTON", L"确认",
    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
    0, 0, 0, 0, modalOverlay, (HMENU)60022, skinModule, nullptr
  );
  ownerButton(modalCancelBtn);
  ownerButton(modalConfirmBtn);
  SendMessage(modalCancelBtn, WM_SETFONT, (WPARAM)regular13, FALSE);
  SendMessage(modalConfirmBtn, WM_SETFONT, (WPARAM)buttonFont, FALSE);

  layoutModal();
  ShowWindow(modalOverlay, SW_SHOW);
  SendMessage(parent, WM_CHANGEUISTATE, MAKEWPARAM(UIS_SET, UISF_HIDEFOCUS), 0);
  if (modalConfirmBtn) SetFocus(modalConfirmBtn);
  RedrawWindow(parent, nullptr, nullptr, RDW_INVALIDATE | RDW_ALLCHILDREN);

  MSG msg;
  bool quit = false;
  int quitCode = 0;
  while (!modalDone && IsWindow(parent)) {
    BOOL got = GetMessageW(&msg, nullptr, 0, 0);
    if (got <= 0) {
      if (got == 0) { quit = true; quitCode = int(msg.wParam); }
      break;
    }
    TranslateMessage(&msg);
    DispatchMessageW(&msg);
  }

  if (modalWorker) {
    WaitForSingleObject(modalWorker, 15000);
    CloseHandle(modalWorker);
    modalWorker = nullptr;
  }

  int result = modalResult;
  modalActive = false;
  modalBusy = false;
  if (modalOverlay) {
    DestroyWindow(modalOverlay);
    modalOverlay = nullptr;
    modalCancelBtn = nullptr;
    modalConfirmBtn = nullptr;
  }
  if (modalSurface) {
    DeleteObject(modalSurface);
    modalSurface = nullptr;
  }
  if (modalBackdrop) {
    DeleteObject(modalBackdrop);
    modalBackdrop = nullptr;
  }
  if (IsWindow(parent)) {
    EnableMenuItem(GetSystemMenu(parent, FALSE), SC_CLOSE, MF_BYCOMMAND | (progressing() ? MF_GRAYED : MF_ENABLED));
    HWND closeBtn = GetDlgItem(parent, 60001);
    if (closeBtn) EnableWindow(closeBtn, !progressing());
    if (activePage && pageWasEnabled) EnableWindow(activePage, TRUE);
    if (okBtn && okWasVisible) ShowWindow(okBtn, SW_SHOW);
    if (okBtn && okWasEnabled) EnableWindow(okBtn, TRUE);
    if (result == 0 && prevFocus && IsWindow(prevFocus) && IsWindowVisible(prevFocus)) SetFocus(prevFocus);
    RedrawWindow(parent, nullptr, nullptr, RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE);
    if (result < 0) {
      PostMessageW(parent, WM_COMMAND, IDCANCEL, 0);
      result = 0;
    }
  }
  if (quit) PostQuitMessage(quitCode);
  return result;
}

extern "C" int __stdcall ConfirmCloseRunning(HWND parent, const wchar_t* message, const wchar_t* closeCommand, const wchar_t* errorFilePath) {
  if (!parent || !IsWindow(parent)) return 0;
  if (GetWindowThreadProcessId(parent, nullptr) != GetCurrentThreadId()) {
    struct ModalRequest { HWND parent; const wchar_t* message; const wchar_t* closeCmd; const wchar_t* errFile; };
    ModalRequest req{parent, message, closeCommand, errorFilePath};
    return int(SendMessageW(parent, WM_APP + 22, 0, reinterpret_cast<LPARAM>(&req)));
  }
  return confirmCloseRunningOnUiThread(parent, message, closeCommand, errorFilePath);
}
