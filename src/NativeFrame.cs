using System;
using System.Runtime.InteropServices;
namespace ZapretDesktop {
    public static class NativeFrame {
        public const int Caption=0x00C00000;
        [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr window,int index);
        [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr window,int attribute,ref int value,int size);
        public static void Apply(IntPtr window) {
            int dark=1;
            DwmSetWindowAttribute(window,20,ref dark,sizeof(int));
        }
    }
}
