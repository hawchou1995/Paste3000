// Native Win32 helper for the Slint desktop acceptance script.
// Compiles under Windows PowerShell 5.1 (C# 5). No UIA or System.Drawing here.
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public sealed class SlintWindowInfo
{
    public long Hwnd;
    public int Pid;
    public bool Visible;
    public string Title;
    public string ClassName;
    public string ProcessName;
    public int Left;
    public int Top;
    public int Right;
    public int Bottom;
}

public static class SlintDesktopProbe
{
    private const uint GcsCompStr = 0x0008;
    private const uint KeyEventfKeyUp = 0x0002;
    private const uint KeyEventfScanCode = 0x0008;
    private const uint MouseEventfLeftDown = 0x0002;
    private const uint MouseEventfLeftUp = 0x0004;
    private const uint WmClose = 0x0010;
    private const uint WmInputLangChangeRequest = 0x0050;
    private const uint WmImeControl = 0x0283;
    private const uint SmtoAbortIfHung = 0x0002;

    [StructLayout(LayoutKind.Sequential)]
    private struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct GUITHREADINFO
    {
        public int cbSize;
        public int flags;
        public IntPtr hwndActive;
        public IntPtr hwndFocus;
        public IntPtr hwndCapture;
        public IntPtr hwndMenuOwner;
        public IntPtr hwndMoveSize;
        public IntPtr hwndCaret;
        public RECT rcCaret;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MOUSEINPUT
    {
        public int dx;
        public int dy;
        public uint mouseData;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct KEYBDINPUT
    {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct INPUTUNION
    {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct INPUT
    {
        public uint type;
        public INPUTUNION u;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MSG
    {
        public IntPtr hwnd;
        public uint message;
        public IntPtr wParam;
        public IntPtr lParam;
        public uint time;
        public int ptX;
        public int ptY;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct WNDCLASSW
    {
        public uint style;
        public IntPtr lpfnWndProc;
        public int cbClsExtra;
        public int cbWndExtra;
        public IntPtr hInstance;
        public IntPtr hIcon;
        public IntPtr hCursor;
        public IntPtr hbrBackground;
        public string lpszMenuName;
        public string lpszClassName;
    }

    private delegate IntPtr EnumWindowsProc(IntPtr hwnd, IntPtr lParam);
    private delegate IntPtr WndProcDelegate(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out int lpdwProcessId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int GetWindowTextW(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool GetGUIThreadInfo(uint idThread, ref GUITHREADINFO lpgui);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam, uint fuFlags, uint uTimeout, out IntPtr lpdwResult);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint MapVirtualKeyW(uint uCode, uint uMapType);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern int GetSystemMetrics(int nIndex);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool DestroyWindow(IntPtr hWnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern IntPtr CreateWindowExW(uint dwExStyle, string lpClassName, string lpWindowName, uint dwStyle, int x, int y, int nWidth, int nHeight, IntPtr hWndParent, IntPtr hMenu, IntPtr hInstance, IntPtr lpParam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern ushort RegisterClassW(ref WNDCLASSW lpWndClass);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern IntPtr DefWindowProcW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern int PeekMessageW(out MSG lpMsg, IntPtr hWnd, uint wMsgFilterMin, uint wMsgFilterMax, uint wRemoveMsg);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool TranslateMessage(ref MSG lpMsg);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern IntPtr DispatchMessageW(ref MSG lpMsg);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool SetProcessDPIAware();
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern int GetKeyboardLayoutList(int nItems, [Out] IntPtr[] lpList);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern IntPtr GetKeyboardLayout(uint idThread);

    [DllImport("imm32.dll", ExactSpelling = true)]
    private static extern bool ImmIsIME(IntPtr hkl);
    [DllImport("imm32.dll", ExactSpelling = true)]
    private static extern IntPtr ImmGetContext(IntPtr hWnd);
    [DllImport("imm32.dll", ExactSpelling = true)]
    private static extern bool ImmReleaseContext(IntPtr hWnd, IntPtr hIMC);
    [DllImport("imm32.dll", ExactSpelling = true)]
    private static extern IntPtr ImmGetDefaultIMEWnd(IntPtr hWnd);
    [DllImport("imm32.dll", EntryPoint = "ImmGetCompositionStringW", ExactSpelling = true)]
    private static extern int ImmGetCompositionStringW(IntPtr hIMC, uint dwIndex, IntPtr lpBuf, uint dwBufLen);
    [DllImport("imm32.dll", EntryPoint = "ImmGetCandidateListW", ExactSpelling = true)]
    private static extern uint ImmGetCandidateListW(IntPtr hIMC, uint dwIndex, IntPtr lpCandList, uint dwBufLen);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern IntPtr GetModuleHandleW(string lpModuleName);
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, int dwProcessId);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern bool QueryFullProcessImageNameW(IntPtr hProcess, uint dwFlags, StringBuilder lpExeName, ref int lpdwSize);
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    private static WndProcDelegate sinkProc = new WndProcDelegate(DefWindowProcW);

    public static void EnableDpiAwareness()
    {
        try { SetProcessDpiAwarenessContext(new IntPtr(-4)); } catch { }
        try { SetProcessDPIAware(); } catch { }
    }

    public static int GetScreenWidth() { return GetSystemMetrics(0); }
    public static int GetScreenHeight() { return GetSystemMetrics(1); }

    private static string ProcessNameForPid(int pid, Dictionary<int, string> cache)
    {
        if (pid <= 0) return "";
        string name;
        if (cache.TryGetValue(pid, out name)) return name;
        name = "";
        IntPtr handle = OpenProcess(0x1000, false, pid);
        if (handle != IntPtr.Zero)
        {
            try
            {
                StringBuilder builder = new StringBuilder(1024);
                int size = builder.Capacity;
                if (QueryFullProcessImageNameW(handle, 0, builder, ref size))
                {
                    name = Path.GetFileName(builder.ToString());
                }
            }
            finally
            {
                CloseHandle(handle);
            }
        }
        cache[pid] = name;
        return name;
    }

    private static SlintWindowInfo BuildInfo(IntPtr hwnd, Dictionary<int, string> names)
    {
        int pid;
        GetWindowThreadProcessId(hwnd, out pid);
        StringBuilder title = new StringBuilder(512);
        int titleLen = GetWindowTextW(hwnd, title, title.Capacity);
        StringBuilder cls = new StringBuilder(256);
        int classLen = GetClassNameW(hwnd, cls, cls.Capacity);
        RECT rect;
        GetWindowRect(hwnd, out rect);
        SlintWindowInfo info = new SlintWindowInfo();
        info.Hwnd = hwnd.ToInt64();
        info.Pid = pid;
        info.Visible = IsWindowVisible(hwnd);
        info.Title = titleLen > 0 ? title.ToString(0, Math.Min(titleLen, title.Capacity)) : "";
        info.ClassName = classLen > 0 ? cls.ToString(0, Math.Min(classLen, cls.Capacity)) : "";
        info.ProcessName = ProcessNameForPid(pid, names);
        info.Left = rect.Left;
        info.Top = rect.Top;
        info.Right = rect.Right;
        info.Bottom = rect.Bottom;
        return info;
    }

    public static SlintWindowInfo[] GetTopLevelWindows()
    {
        List<SlintWindowInfo> list = new List<SlintWindowInfo>();
        Dictionary<int, string> names = new Dictionary<int, string>();
        EnumWindowsProc callback = delegate(IntPtr hwnd, IntPtr lParam)
        {
            if (list.Count >= 600) return IntPtr.Zero;
            list.Add(BuildInfo(hwnd, names));
            return new IntPtr(1);
        };
        EnumWindows(callback, IntPtr.Zero);
        GC.KeepAlive(callback);
        return list.ToArray();
    }

    public static SlintWindowInfo FindVisibleWindow(int pid, string title)
    {
        SlintWindowInfo[] windows = GetTopLevelWindows();
        for (int i = 0; i < windows.Length; i++)
        {
            SlintWindowInfo info = windows[i];
            if (info.Visible && info.Pid == pid && string.Equals(info.Title, title, StringComparison.Ordinal))
            {
                return info;
            }
        }
        return null;
    }

    public static SlintWindowInfo GetWindowInfo(long hwnd)
    {
        IntPtr handle = new IntPtr(hwnd);
        if (!IsWindow(handle)) return null;
        return BuildInfo(handle, new Dictionary<int, string>());
    }

    public static bool IsAlive(long hwnd) { return IsWindow(new IntPtr(hwnd)); }
    public static bool IsVisible(long hwnd) { return IsWindowVisible(new IntPtr(hwnd)); }
    public static long GetForegroundWindowHandle() { return GetForegroundWindow().ToInt64(); }

    public static int GetForegroundPid()
    {
        IntPtr fg = GetForegroundWindow();
        if (fg == IntPtr.Zero) return 0;
        int pid;
        GetWindowThreadProcessId(fg, out pid);
        return pid;
    }

    public static int GetWindowPid(long hwnd)
    {
        int pid;
        GetWindowThreadProcessId(new IntPtr(hwnd), out pid);
        return pid;
    }

    public static int GetWindowThread(long hwnd)
    {
        int pid;
        return (int)GetWindowThreadProcessId(new IntPtr(hwnd), out pid);
    }

    public static bool FocusWindow(long hwnd)
    {
        IntPtr target = new IntPtr(hwnd);
        if (!IsWindow(target)) return false;
        if (IsIconic(target)) ShowWindow(target, 9);
        IntPtr fg = GetForegroundWindow();
        int fgPid;
        uint fgThread = fg == IntPtr.Zero ? 0u : GetWindowThreadProcessId(fg, out fgPid);
        uint current = GetCurrentThreadId();
        bool attached = fgThread != 0 && fgThread != current && AttachThreadInput(current, fgThread, true);
        try
        {
            BringWindowToTop(target);
            SetForegroundWindow(target);
        }
        finally
        {
            if (attached) AttachThreadInput(current, fgThread, false);
        }
        return GetForegroundWindow() == target;
    }

    public static long GetGuiThreadFocus(int threadId)
    {
        if (threadId == 0) return 0;
        GUITHREADINFO info = new GUITHREADINFO();
        info.cbSize = Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo((uint)threadId, ref info)) return 0;
        return info.hwndFocus.ToInt64();
    }

    public static long[] GetKeyboardLayouts()
    {
        int count = GetKeyboardLayoutList(0, null);
        if (count <= 0) return new long[0];
        IntPtr[] list = new IntPtr[count];
        int actual = GetKeyboardLayoutList(count, list);
        if (actual <= 0) return new long[0];
        long[] result = new long[actual];
        for (int i = 0; i < actual; i++) result[i] = list[i].ToInt64();
        return result;
    }

    public static int LayoutLangId(long hkl) { return (int)(hkl & 0xFFFFL); }
    public static bool IsImeLayout(long hkl)
    {
        int language = LayoutLangId(hkl);
        return (language & 0x3ff) == 4 && ImmIsIME(new IntPtr(hkl));
    }
    public static long GetThreadKeyboardLayout(int threadId) { return GetKeyboardLayout((uint)threadId).ToInt64(); }

    public static bool RequestInputLanguage(long hwnd, long hkl)
    {
        return PostMessageW(new IntPtr(hwnd), WmInputLangChangeRequest, IntPtr.Zero, new IntPtr(hkl));
    }

    public static long GetDefaultImeWindow(long hwnd)
    {
        return ImmGetDefaultIMEWnd(new IntPtr(hwnd)).ToInt64();
    }

    public static int ImeControl(long hwnd, int command, int value, out bool ok)
    {
        ok = false;
        IntPtr ime = ImmGetDefaultIMEWnd(new IntPtr(hwnd));
        if (ime == IntPtr.Zero) return 0;
        IntPtr result;
        IntPtr ret = SendMessageTimeoutW(ime, WmImeControl, new IntPtr(command), new IntPtr(value), SmtoAbortIfHung, 2000, out result);
        if (ret == IntPtr.Zero) return 0;
        ok = true;
        return result.ToInt32();
    }

    public static bool TryGetImeComposition(long hwnd, out string text, out int length)
    {
        text = "";
        length = 0;
        IntPtr himc = ImmGetContext(new IntPtr(hwnd));
        if (himc == IntPtr.Zero) return false;
        try
        {
            int bytes = ImmGetCompositionStringW(himc, GcsCompStr, IntPtr.Zero, 0);
            if (bytes == -1) return true;
            if (bytes < 0) return false;
            if (bytes == 0) return true;
            if (bytes > 65536) return false;
            IntPtr buffer = Marshal.AllocHGlobal(bytes + 2);
            try
            {
                Marshal.WriteInt16(buffer, bytes, 0);
                int read = ImmGetCompositionStringW(himc, GcsCompStr, buffer, (uint)bytes);
                if (read < 0) return false;
                length = read / 2;
                if (length > 0) text = Marshal.PtrToStringUni(buffer, length);
                return true;
            }
            finally
            {
                Marshal.FreeHGlobal(buffer);
            }
        }
        finally
        {
            ImmReleaseContext(new IntPtr(hwnd), himc);
        }
    }

    public static bool TryGetImeCandidates(long hwnd, out int count, out int nonAsciiCount)
    {
        count = 0;
        nonAsciiCount = 0;
        IntPtr himc = ImmGetContext(new IntPtr(hwnd));
        if (himc == IntPtr.Zero) return false;
        try
        {
            uint bytes = ImmGetCandidateListW(himc, 0, IntPtr.Zero, 0);
            if (bytes == 0) return true;
            if (bytes < 28 || bytes > 1048576) return false;
            IntPtr buffer = Marshal.AllocHGlobal((int)bytes + 4);
            try
            {
                for (int i = 0; i < (int)bytes; i += 4) Marshal.WriteInt32(buffer, i, 0);
                uint got = ImmGetCandidateListW(himc, 0, buffer, bytes);
                if (got == 0) return true;
                if (got < 28) return false;
                int itemCount = Marshal.ReadInt32(buffer, 8);
                if (itemCount < 0 || itemCount > 1024 || 24 + itemCount * 4 > (int)got) return false;
                for (int i = 0; i < itemCount; i++)
                {
                    int offset = Marshal.ReadInt32(buffer, 24 + i * 4);
                    if (offset <= 0 || offset >= (int)got) continue;
                    bool any = false;
                    bool nonAscii = false;
                    for (int pos = offset; pos + 1 < (int)got; pos += 2)
                    {
                        ushort ch = (ushort)Marshal.ReadInt16(buffer, pos);
                        if (ch == 0) break;
                        any = true;
                        if (ch > 127) nonAscii = true;
                    }
                    if (any)
                    {
                        count++;
                        if (nonAscii) nonAsciiCount++;
                    }
                }
                return true;
            }
            finally
            {
                Marshal.FreeHGlobal(buffer);
            }
        }
        finally
        {
            ImmReleaseContext(new IntPtr(hwnd), himc);
        }
    }

    private static INPUT KeyInput(ushort scan, bool up)
    {
        INPUT input = new INPUT();
        input.type = 1;
        input.u.ki.wVk = 0;
        input.u.ki.wScan = scan;
        input.u.ki.dwFlags = KeyEventfScanCode | (up ? KeyEventfKeyUp : 0u);
        return input;
    }

    private static bool SendInputs(INPUT[] inputs)
    {
        int size = Marshal.SizeOf(typeof(INPUT));
        return SendInput((uint)inputs.Length, inputs, size) == (uint)inputs.Length;
    }

    public static bool SendScanKey(ushort vk)
    {
        uint scan = MapVirtualKeyW(vk, 0);
        if (scan == 0) return false;
        INPUT[] inputs = new INPUT[2];
        inputs[0] = KeyInput((ushort)(scan & 0xFFFF), false);
        inputs[1] = KeyInput((ushort)(scan & 0xFFFF), true);
        return SendInputs(inputs);
    }

    public static bool SendHotkey(ushort[] modifiers, ushort key)
    {
        List<INPUT> list = new List<INPUT>();
        for (int i = 0; i < modifiers.Length; i++)
        {
            uint scan = MapVirtualKeyW(modifiers[i], 0);
            if (scan == 0) return false;
            list.Add(KeyInput((ushort)(scan & 0xFFFF), false));
            System.Threading.Thread.Sleep(25);
        }
        uint keyScan = MapVirtualKeyW(key, 0);
        if (keyScan == 0) return false;
        list.Add(KeyInput((ushort)(keyScan & 0xFFFF), false));
        System.Threading.Thread.Sleep(25);
        list.Add(KeyInput((ushort)(keyScan & 0xFFFF), true));
        System.Threading.Thread.Sleep(25);
        for (int i = modifiers.Length - 1; i >= 0; i--)
        {
            uint scan = MapVirtualKeyW(modifiers[i], 0);
            list.Add(KeyInput((ushort)(scan & 0xFFFF), true));
        }
        return SendInputs(list.ToArray());
    }

    public static bool SendMouseClick(int x, int y)
    {
        if (!SetCursorPos(x, y)) return false;
        System.Threading.Thread.Sleep(40);
        INPUT[] inputs = new INPUT[2];
        inputs[0].type = 0;
        inputs[0].u.mi.dx = 0;
        inputs[0].u.mi.dy = 0;
        inputs[0].u.mi.mouseData = 0;
        inputs[0].u.mi.dwFlags = MouseEventfLeftDown;
        inputs[0].u.mi.time = 0;
        inputs[0].u.mi.dwExtraInfo = IntPtr.Zero;
        inputs[1] = inputs[0];
        inputs[1].u.mi.dwFlags = MouseEventfLeftUp;
        return SendInputs(inputs);
    }

    public static bool PostClose(long hwnd)
    {
        return PostMessageW(new IntPtr(hwnd), WmClose, IntPtr.Zero, IntPtr.Zero);
    }

    public static long CreateSinkWindow(string title, int x, int y, int width, int height)
    {
        IntPtr instance = GetModuleHandleW(null);
        string className = "SlintAcceptanceFocusSink";
        WNDCLASSW wc = new WNDCLASSW();
        wc.style = 0;
        wc.lpfnWndProc = Marshal.GetFunctionPointerForDelegate(sinkProc);
        wc.cbClsExtra = 0;
        wc.cbWndExtra = 0;
        wc.hInstance = instance;
        wc.hIcon = IntPtr.Zero;
        wc.hCursor = IntPtr.Zero;
        wc.hbrBackground = new IntPtr(6);
        wc.lpszMenuName = null;
        wc.lpszClassName = className;
        RegisterClassW(ref wc);
        IntPtr hwnd = CreateWindowExW(0, className, title, 0x10CF0000u, x, y, width, height, IntPtr.Zero, IntPtr.Zero, instance, IntPtr.Zero);
        if (hwnd == IntPtr.Zero) return 0;
        ShowWindow(hwnd, 5);
        return hwnd.ToInt64();
    }

    public static bool DestroyWindowHandle(long hwnd)
    {
        return DestroyWindow(new IntPtr(hwnd));
    }

    public static void PumpMessages()
    {
        MSG msg;
        while (PeekMessageW(out msg, IntPtr.Zero, 0, 0, 1) != 0)
        {
            TranslateMessage(ref msg);
            DispatchMessageW(ref msg);
        }
    }

    public static int CountChangedPixels(byte[] a, byte[] b, int width, int height, int strideA, int strideB, int threshold)
    {
        if (a == null || b == null || width <= 0 || height <= 0) return -1;
        if (a.Length < strideA * height || b.Length < strideB * height) return -1;
        int changed = 0;
        for (int y = 0; y < height; y++)
        {
            int rowA = y * strideA;
            int rowB = y * strideB;
            for (int x = 0; x < width; x++)
            {
                int ia = rowA + x * 4;
                int ib = rowB + x * 4;
                int diff = Math.Abs((int)a[ia] - (int)b[ib]) + Math.Abs((int)a[ia + 1] - (int)b[ib + 1]) + Math.Abs((int)a[ia + 2] - (int)b[ib + 2]);
                if (diff > threshold) changed++;
            }
        }
        return changed;
    }

    public static int CountNonUniformPixels(byte[] pixels, int width, int height, int stride)
    {
        if (pixels == null || width <= 0 || height <= 0) return -1;
        if (pixels.Length < stride * height) return -1;
        int b0 = pixels[0];
        int g0 = pixels[1];
        int r0 = pixels[2];
        int different = 0;
        for (int y = 0; y < height; y++)
        {
            int row = y * stride;
            for (int x = 0; x < width; x++)
            {
                int i = row + x * 4;
                int diff = Math.Abs((int)pixels[i] - b0) + Math.Abs((int)pixels[i + 1] - g0) + Math.Abs((int)pixels[i + 2] - r0);
                if (diff > 12) different++;
            }
        }
        return different;
    }
}
