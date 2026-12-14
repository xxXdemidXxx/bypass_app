param([Parameter(Mandatory)][string]$Native,[Parameter(Mandatory)][string]$Output,[string]$TestPublicKey)
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$compiler=Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$flags='/define:RUST_MIGRATION'
$key=Join-Path $root 'security\update-public.xml'
if($TestPublicKey) {
    if(-not [IO.Path]::GetFullPath($Output).StartsWith("$root\tests\fixture-",[StringComparison]::OrdinalIgnoreCase)){throw 'Mock migration outside tests'}
    $key=$TestPublicKey
    $flags='/define:RUST_MIGRATION,MIGRATION_TEST'
}
$source=@('Version','ShellUpdates','Updates','Engine','ServiceScope','Trust','UpstreamTrust','OwnerIdentity','OwnedJob','GitHubMetadata') | ForEach-Object {Join-Path $root "src\$_.cs"}
& $compiler /nologo /target:winexe /main:ZapretDesktop.Transition /optimize+ /platform:x64 $flags "/out:$Output" "/win32manifest:$root\app.manifest" "/win32icon:$root\assets\ByPass.ico" "/resource:$key,ZapretDesktop.UpdatePublicKey" "/resource:$Native,ByPass.Native" /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.ServiceProcess.dll /reference:System.Web.Extensions.dll /reference:System.Net.Http.dll /reference:System.IO.Compression.dll /reference:System.IO.Compression.FileSystem.dll $source "$PSScriptRoot\Transition.cs"
if ($LASTEXITCODE -ne 0) {throw 'Transition helper build failed'}
@'
<?xml version="1.0"?>
<configuration><startup><supportedRuntime version="v4.0" sku=".NETFramework,Version=v4.8" /></startup></configuration>
'@ | Set-Content -LiteralPath "$Output.config" -Encoding UTF8
