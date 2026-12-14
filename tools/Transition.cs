// Only the compatibility ZIP uses this entry point. Older clients validate a
// managed assembly and hand it a signed release receipt before exiting.
using System;
using System.IO;
using System.Diagnostics;
using System.Collections.Generic;
using System.Reflection;
using System.Security.Cryptography;

namespace ZapretDesktop {
    internal static class Transition {
        public static void Main(string[] args) {
            if(args.Length<3 || args[0]!="--apply-update") { Environment.ExitCode=2;return; }
            try { ShellUpdates.Apply(args); }
            catch { Environment.ExitCode=1; }
        }
        static string Hash(byte[] bytes) {
            using(var sha=SHA256.Create())return Trust.Hex(sha.ComputeHash(bytes));
        }
        public static byte[] Verify(string source,string target,int pid) {
            var stage=Path.GetDirectoryName(source);
            var expected=Path.Combine(Path.GetDirectoryName(target),"data","app-updates");
            if(!String.Equals(Path.GetDirectoryName(stage),expected,StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException("Unexpected staging path.");
            foreach(var file in new[]{source,target,target+".previous",Path.Combine(stage,OwnerIdentity.ProofName),
                    Path.Combine(Path.GetDirectoryName(target),OwnerIdentity.ProofName)})Trust.NoLinks(file);
            using(var parent=Process.GetProcessById(pid))
                if(!String.Equals(parent.MainModule.FileName,target,StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException("Unexpected update parent.");
            var receipt=Trust.Verify(File.ReadAllText(Path.Combine(stage,OwnerIdentity.ProofName)));
            var release=Trust.Verify(File.ReadAllText(Path.Combine(stage,"release-proof.json")));
            if(Convert.ToString(receipt["source_commit"])!=Convert.ToString(release["source_commit"]))
                throw new InvalidDataException("Build source mismatch.");
            using(var stream=Assembly.GetExecutingAssembly().GetManifestResourceStream("ByPass.Native")) {
                if(stream==null || stream.Length<1024 || stream.Length>(128<<20))throw new InvalidDataException();
                using(var reader=new BinaryReader(stream)) {
                    var bytes=reader.ReadBytes((int)stream.Length);
                    var hash=Hash(bytes);
                    foreach(var signed in new[]{receipt,release})
                        if(Convert.ToString(((Dictionary<string,object>)signed["shell_files"])["native"])!=hash)
                            throw new InvalidDataException("Native hash mismatch.");
                    return bytes;
                }
            }
        }
        public static void CheckInstalled(string target,byte[] payload) {
            Trust.NoLinks(target);
            if(Trust.Hash(target)!=Hash(payload))throw new InvalidDataException("Installed executable changed.");
        }
        public static void BackupSettings(string source,string root) {
            var file=Path.Combine(root,"data","settings.json");
            if(!File.Exists(file))return;
            var snapshot=Path.Combine(Path.GetDirectoryName(source),"settings-before-migration.json");
            Trust.NoLinks(file);
            Trust.NoLinks(snapshot);
            File.Copy(file,snapshot,false);
        }
        public static void Start(string target,string root,bool reconnect,bool tray,byte[] payload) {
            using(var locked=new FileStream(target,FileMode.Open,FileAccess.Read,FileShare.Read)) {
                CheckInstalled(target,payload);
#if MIGRATION_TEST
                var args="--smoke";
#else
                var args=(reconnect?"--connect":"")+(tray?" --tray":"");
#endif
                using(var child=Process.Start(new ProcessStartInfo(target,args){UseShellExecute=false,WorkingDirectory=root})) {
                    if(child==null)throw new IOException("ByPass failed to start.");
                }
            }
        }
    }
}
