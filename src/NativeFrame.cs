using System;
using System.Drawing;
using System.Runtime.InteropServices;
namespace ZapretDesktop {
    public static class NativeFrame {
        public const int Caption=0x00C00000;
        [StructLayout(LayoutKind.Sequential)]
        struct FrameRect {public int Left,Top,Right,Bottom;}
        [StructLayout(LayoutKind.Sequential)]
        struct MinMaxInfo {public Point Reserved,MaxSize,MaxPosition,MinTrackSize,MaxTrackSize;}
        [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr window,int index);
        [DllImport("user32.dll")] static extern bool AdjustWindowRectEx(ref FrameRect rect,int style,bool menu,int extendedStyle);
        [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr window,int attribute,ref int value,int size);
        public static void ConstrainMaximize(IntPtr window,IntPtr data,Rectangle monitor,Rectangle work) {
            var frame=new FrameRect{Right=work.Width,Bottom=work.Height};
            AdjustWindowRectEx(ref frame,GetWindowLong(window,-16),false,GetWindowLong(window,-20));
            var info=Marshal.PtrToStructure<MinMaxInfo>(data);
            info.MaxPosition=new Point(work.Left-monitor.Left+frame.Left,work.Top-monitor.Top+frame.Top);
            info.MaxSize=new Point(frame.Right-frame.Left,frame.Bottom-frame.Top);
            Marshal.StructureToPtr(info,data,false);
        }
        public static void Apply(IntPtr window) {
            int dark=1;
            DwmSetWindowAttribute(window,20,ref dark,sizeof(int));
        }
    }
}
