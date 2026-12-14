// Copy only the icon, version and application manifest from a resource-only
// build template. No managed code or CLR header is linked into the Rust PE.
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class NativeResources {
    delegate bool Visit(IntPtr module,IntPtr type,IntPtr name,IntPtr data);
    [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr LoadLibraryEx(string path,IntPtr file,uint flags);
    [DllImport("kernel32",SetLastError=true)] static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool EnumResourceNames(IntPtr module,IntPtr type,Visit visit,IntPtr data);
    [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr FindResource(IntPtr module,IntPtr name,IntPtr type);
    [DllImport("kernel32",SetLastError=true)] static extern IntPtr LoadResource(IntPtr module,IntPtr resource);
    [DllImport("kernel32",SetLastError=true)] static extern uint SizeofResource(IntPtr module,IntPtr resource);
    [DllImport("kernel32",SetLastError=true)] static extern IntPtr LockResource(IntPtr resource);
    [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr BeginUpdateResource(string file,bool clear);
    [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool UpdateResource(IntPtr update,IntPtr type,IntPtr name,ushort lang,IntPtr data,uint size);
    [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool EndUpdateResource(IntPtr update,bool discard);

    static bool CopyEntry(IntPtr module,IntPtr type,IntPtr name,IntPtr update) {
        var item=FindResource(module,name,type);
        var size=SizeofResource(module,item);
        var ptr=LockResource(LoadResource(module,item));
        // RT_MANIFEST is ID 2 in a DLL and ID 1 in an application.
        if(type==(IntPtr)24)name=(IntPtr)1;
        return size!=0 && ptr!=IntPtr.Zero && UpdateResource(update,type,name,0,ptr,size);
    }
    public static void Copy(string template,string native) {
        var module=LoadLibraryEx(template,IntPtr.Zero,2);
        if(module==IntPtr.Zero)throw new Win32Exception();
        try {
            var update=BeginUpdateResource(native,false);
            if(update==IntPtr.Zero)throw new Win32Exception();
            bool discard=true;
            try {
                foreach(int type in new[]{3,14,16,24})
                    if(!EnumResourceNames(module,(IntPtr)type,CopyEntry,update))throw new Win32Exception();
                discard=false;
            } finally { if(!EndUpdateResource(update,discard))throw new Win32Exception(); }
        } finally {FreeLibrary(module);}
    }
}
