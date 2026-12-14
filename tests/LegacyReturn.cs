// Load the verified, restored client in the fixture without entering its
// application loop, taking the user's mutex or starting any connections.
using System;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Windows.Forms;
using ZapretDesktop;

static class LegacyReturn {
    [STAThread]
    static int Main() {
        try {
            string root = AppDomain.CurrentDomain.BaseDirectory;
            if (!File.Exists(Path.Combine(root, "legacy-parent-ready.txt")))
                throw new InvalidOperationException("Missing migration fixture");
            string target = Path.Combine(root, "ByPass.exe");
            var client = Assembly.LoadFrom(target);
            AppDomain.CurrentDomain.AssemblyResolve += (sender, args) =>
                args.Name == client.FullName ? client : null;
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Check(root, target);
            return 0;
        } catch (Exception ex) {
            Console.Error.WriteLine(ex);
            return 1;
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    static void Check(string root, string target) {
        if (typeof(Store).Assembly.Location != target || !OwnerIdentity.Current(target))
            throw new InvalidDataException("Restored .NET client rejected its own proof");
        var store = new Store(root);
        var s = store.Settings;
        if (s.Engine != "2.0.0" || s.Strategy != "general (ALT2).bat" ||
            !s.ScopeVoice || s.AutoInstallShell || s.AutoInstallCore || s.StartWithWindows ||
            store.Strategies().Length != 24 || !store.Strategies().Contains(s.Strategy))
            throw new InvalidDataException("0.7.1 could not read the migrated settings");
        string result = Path.Combine(root, "data", "app-update-result.json");
        if (!File.Exists(result)) throw new InvalidDataException("Missing rollback outcome");
        using (var form = new MainForm(store, false)) {
            if (form.Controls.Count == 0 || File.Exists(result))
                throw new InvalidDataException("0.7.1 did not initialize its window");
        }
        Console.WriteLine("Signed 0.7.1 loaded settings, 24 strategies, proof and rollback outcome. Window constructed without showing it.");
    }
}
