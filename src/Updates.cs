using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

namespace ZapretDesktop {
    public sealed class Release {
        public string Version, Url, Digest, Notes, Proof;
        public long Size;
    }
    public sealed class PreparedCore : IDisposable {
        internal string Staging, Engine, Version;
        public void Dispose(){try{Directory.Delete(Staging,true);}catch{}}
    }
    public sealed class Updater : IDisposable {
        private readonly HttpClient client;
        private readonly Store store;
        public Updater(Store store,HttpMessageHandler handler=null) {
            this.store = store;
            ServicePointManager.SecurityProtocol = SecurityProtocolType.Tls12;
            client = handler==null?new HttpClient():new HttpClient(handler);client.Timeout=TimeSpan.FromMinutes(3);
            client.DefaultRequestHeaders.UserAgent.ParseAdd("ByPass/"+ShellUpdates.Current);
            client.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
        }
        public static bool IsNewer(string candidate,string current) {
            System.Version next,installed;
            return System.Version.TryParse(candidate,out next) && (!System.Version.TryParse(current,out installed) || next>installed);
        }
        static void ValidateRelease(Release release) {
            if(release==null || !Regex.IsMatch(release.Version??"",@"^\d+\.\d+\.\d+$") || release.Url!=UpstreamTrust.ArchiveUrl(release.Version))throw new InvalidDataException("Неверные данные обновления ядра.");
            if(!Regex.IsMatch(release.Digest??"",@"^sha256:[a-fA-F0-9]{64}$"))throw new InvalidDataException("Для релиза нет проверенного SHA-256.");
            if(release.Size<1 || release.Size>64*1024*1024)throw new InvalidDataException("Неожиданный размер архива.");
        }
        public async Task<Release> Check() {
            var json=await GitHubMetadata.Get(client,"https://api.github.com/repos/Flowseal/zapret-discord-youtube/releases/latest");
            var entry=UpstreamTrust.ParseRelease(json);
            string version=(string)entry["version"];
            return new Release{Version=version,Url=UpstreamTrust.ArchiveUrl(version),Digest="sha256:"+(string)entry["archive_sha256"],Size=Convert.ToInt64(entry["archive_size"])};
        }
        public static void Extract(string zip, string destination) {
            Directory.CreateDirectory(destination);
            var prefix = Path.GetFullPath(destination).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            long expanded = 0;
            using (var archive = ZipFile.OpenRead(zip)) {
                if (archive.Entries.Count > 2000) throw new InvalidDataException("Слишком много файлов в архиве.");
                foreach (var entry in archive.Entries) {
                    var relative = entry.FullName.Replace('/', Path.DirectorySeparatorChar);
                    if (relative.Contains(":") || Path.IsPathRooted(relative)) throw new InvalidDataException("Недопустимый путь в архиве.");
                    var path = Path.GetFullPath(Path.Combine(destination, relative));
                    if (!path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("Путь выходит за пределы архива.");
                    if (((entry.ExternalAttributes >> 16) & 0xF000) == 0xA000) throw new InvalidDataException("Символьные ссылки в архиве не поддерживаются.");
                    expanded += entry.Length;
                    if (expanded > 200 * 1024 * 1024) throw new InvalidDataException("Слишком большой распакованный архив.");
                    if (entry.Name.Length == 0) { Directory.CreateDirectory(path); continue; }
                    Directory.CreateDirectory(Path.GetDirectoryName(path));
                    using (var input = entry.Open()) using (var output = new FileStream(path, FileMode.CreateNew)) input.CopyTo(output);
                }
            }
        }
        public static string FindEngine(string folder) {
            var found = new[] { folder }.Concat(Directory.GetDirectories(folder)).Where(EngineBinary.ExistsIn).ToArray();
            if (found.Length == 0) throw new InvalidDataException("В архиве отсутствует исполняемый файл ядра.");
            if (found.Length > 1) throw new InvalidDataException("Неоднозначная структура архива ядра.");
            return found[0];
        }
        public static void Preserve(string oldEngine, string newEngine) {
            var oldLists = Path.Combine(oldEngine, "lists");
            if (Directory.Exists(oldLists)) {
                foreach (var file in Directory.GetFiles(oldLists, "*-user.txt"))
                    File.Copy(file, Path.Combine(newEngine, "lists", Path.GetFileName(file)), true);
            }
            // Preserve locally edited IP sets; use fresh upstream list if unchanged.
            var manifest = Path.Combine(oldEngine, ".upstream-ipset.sha256");
            var ipset = Path.Combine(oldEngine, "lists", "ipset-all.txt");
            var isCustom = File.Exists(ipset) && (!File.Exists(manifest) || Hash(ipset) != File.ReadAllText(manifest).Trim());
            if (isCustom) File.Copy(ipset, Path.Combine(newEngine, "lists", "ipset-all.txt"), true);
            foreach (var relative in new[] { "lists/ipset-all.txt.backup", "utils/game_filter.enabled", ServiceScope.RelativePath, TelegramFilter.RelativePath, TelegramRelay.RelativePath, DiscordFilter.RelativePath, Strategy.YoutubeWsSettings, "bin/ACTIVE_GAME_UDP.bin", "bin/ACTIVE_DISCORD_UDP.bin" }) {
                var source = Path.Combine(oldEngine, relative); var target = Path.Combine(newEngine, relative);
                if (File.Exists(source)) { Directory.CreateDirectory(Path.GetDirectoryName(target)); File.Copy(source, target, true); }
                else if ((relative == "utils/game_filter.enabled" || relative==ServiceScope.RelativePath || relative == TelegramFilter.RelativePath || relative == TelegramRelay.RelativePath || relative == DiscordFilter.RelativePath) && File.Exists(target)) File.Delete(target);
            }
        }
        public static string Hash(string path) {
            using (var sha = SHA256.Create()) using (var file = File.OpenRead(path))
                return BitConverter.ToString(sha.ComputeHash(file)).Replace("-", "").ToLowerInvariant();
        }
        internal TimeSpan DownloadLimit=TimeSpan.FromMinutes(3);
        public async Task<PreparedCore> Prepare(Release release, Action<string> progress, CancellationToken cancel=default(CancellationToken)) {
            using(var limit=CancellationTokenSource.CreateLinkedTokenSource(cancel)) {
                limit.CancelAfter(DownloadLimit);
                try {return await PrepareCore(release,progress,limit.Token);}
                catch(Exception) {
                    if(!limit.IsCancellationRequested)throw;
                    cancel.ThrowIfCancellationRequested();
                    throw new TimeoutException("Время загрузки ядра истекло. Повторите попытку.");
                }
            }
        }
        async Task<PreparedCore> PrepareCore(Release release, Action<string> progress, CancellationToken token) {
            token.ThrowIfCancellationRequested();
            ValidateRelease(release);
            var staging = Path.Combine(store.Root, "data", "staging-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(staging);
            try {
                var zip = Path.Combine(staging, "release.zip");
                progress("Загрузка " + release.Version + "…");
                using (var response = await client.GetAsync(release.Url, HttpCompletionOption.ResponseHeadersRead,token)) {
                    response.EnsureSuccessStatusCode();
                    using (var input = await response.Content.ReadAsStreamAsync())
                    using (token.Register(input.Dispose))
                    using (var output = File.Create(zip)) {
                        var buffer = new byte[81920]; long received = 0; int count;
                        int last=-1;
                        while ((count = await input.ReadAsync(buffer, 0, buffer.Length,token).ConfigureAwait(false)) > 0) {
                            received += count;
                            if (received > release.Size) throw new InvalidDataException("Архив больше заявленного размера.");
                            await output.WriteAsync(buffer, 0, count,token).ConfigureAwait(false);
                            int percent=(int)(received*100/release.Size);
                            if(percent!=last){last=percent;progress("Загрузка "+release.Version+" · "+percent+"%");}
                        }
                        if (received != release.Size) throw new InvalidDataException("Архив загружен не полностью.");
                    }
                }
                token.ThrowIfCancellationRequested();
                if (!String.Equals("sha256:" + Hash(zip), release.Digest, StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("SHA-256 архива не совпадает. Обновление отменено.");
                progress("Проверка файлов и сохранение ваших настроек…");
                var extracted = Path.Combine(staging, "unpacked");
                await Task.Run(() => Extract(zip, extracted),token).ConfigureAwait(false);
                token.ThrowIfCancellationRequested();
                var engine = FindEngine(extracted);
                File.Copy(zip,Path.Combine(engine,UpstreamTrust.ArchiveName));
                File.WriteAllText(Path.Combine(engine,UpstreamTrust.ReceiptName),UpstreamTrust.Serialize(new{version=release.Version,archive_sha256=release.Digest.Substring(7).ToLowerInvariant(),archive_size=release.Size}));
                Trust.VerifyEngine(engine);Strategy.ValidateEngine(engine);
                if(Version(engine)!=release.Version)throw new InvalidDataException("Версия ядра внутри архива не совпадает с выпуском.");
                File.WriteAllText(Path.Combine(engine, ".upstream-ipset.sha256"), Hash(Path.Combine(engine, "lists", "ipset-all.txt")));
                token.ThrowIfCancellationRequested();
                return new PreparedCore{Staging=staging,Engine=engine,Version=release.Version};
            } catch {try{Directory.Delete(staging,true);}catch{}throw;}
        }
        public void Activate(PreparedCore prepared) {
            var oldEngine = store.Current;
            Preserve(oldEngine, prepared.Engine);Trust.VerifyEngine(prepared.Engine); Strategy.ValidateEngine(prepared.Engine);
            string nextStrategy = AvailableStrategy(prepared.Engine);
            var versionFolder = prepared.Version + "-" + Guid.NewGuid().ToString("N").Substring(0, 8);
            var destination = store.EnginePath(versionFolder);
            var old = store.Settings.Engine; var previous = store.Settings.PreviousEngine; var strategy = store.Settings.Strategy;
            bool hadEngine = EngineBinary.ExistsIn(oldEngine) && File.Exists(Path.Combine(oldEngine, "service.bat"));
            Directory.CreateDirectory(Path.GetDirectoryName(destination));
            Directory.Move(prepared.Engine, destination);
            store.Settings.PreviousEngine = hadEngine ? old : previous;
            store.Settings.Engine = versionFolder;
            store.Settings.Strategy = nextStrategy;
            try { store.Save(); }
            catch { store.Settings.Engine = old; store.Settings.PreviousEngine = previous; store.Settings.Strategy = strategy; try{Directory.Delete(destination,true);}catch{}throw; }
        }
        public async Task Install(Release release, Action<string> progress) {
            using(var prepared=await Prepare(release,progress)) {
                Activate(prepared);
                progress("Установлено ядро " + release.Version + ". Можно включать обход.");
            }
        }
        public void Rollback() {
            var previous = store.Settings.PreviousEngine;
            if (String.IsNullOrEmpty(previous)) throw new InvalidOperationException("Нет предыдущей версии.");
            Trust.VerifyEngine(store.EnginePath(previous));
            Strategy.ValidateEngine(store.EnginePath(previous));
            var current = store.Settings.Engine;
            // Stage the rollback so a failed copy cannot damage the saved previous engine.
            if(String.Equals(previous,current,StringComparison.OrdinalIgnoreCase))throw new InvalidDataException("Неверная история версий ядра.");
            var destination = store.EnginePath("rollback-" + Guid.NewGuid().ToString("N"));
            string original=store.EnginePath(previous),backup=destination+".old";
            var strategy = store.Settings.Strategy;
            bool autoInstall = store.Settings.AutoInstallCore;
            try {
                CopyTree(original, destination);
                Preserve(store.Current, destination);Trust.VerifyEngine(destination); Strategy.ValidateEngine(destination);
                string nextStrategy = AvailableStrategy(destination);
                Directory.Move(original,backup);
                try {
                    Directory.Move(destination,original);
                    store.Settings.Engine=previous;store.Settings.PreviousEngine=current;
                    store.Settings.Strategy=nextStrategy;store.Settings.AutoInstallCore=false;
                    store.Save();
                } catch {
                    store.Settings.Engine=current;store.Settings.PreviousEngine=previous;
                    store.Settings.Strategy=strategy;store.Settings.AutoInstallCore=autoInstall;
                    if(Directory.Exists(original))Directory.Move(original,destination);
                    Directory.Move(backup,original);
                    throw;
                }
                try{Directory.Delete(backup,true);}catch(IOException){}
            } finally {if(Directory.Exists(destination))Directory.Delete(destination,true);}
        }
        string AvailableStrategy(string engine) {
            var profiles = Store.Strategies(engine);
            return profiles.FirstOrDefault(x => String.Equals(x,store.Settings.Strategy,StringComparison.OrdinalIgnoreCase)) ?? profiles[0];
        }
        static void CopyTree(string source, string target) {
            Directory.CreateDirectory(target);
            foreach (var file in Directory.GetFiles(source)) File.Copy(file, Path.Combine(target, Path.GetFileName(file)), true);
            foreach (var folder in Directory.GetDirectories(source)) CopyTree(folder, Path.Combine(target, Path.GetFileName(folder)));
        }
        public static string Version(string engine) {
            var file = Path.Combine(engine, "service.bat");
            if (!File.Exists(file)) return "не установлено";
            var m = Regex.Match(File.ReadAllText(file), "LOCAL_VERSION=([^\"\\r\\n]+)");
            return m.Success ? m.Groups[1].Value : "неизвестно";
        }
        public void Dispose() { client.Dispose(); }
    }
}
