param([switch]$CheckWindow,[switch]$Packaged,[switch]$CheckRollback)
# Simulate the installed client's Stage/Launch flow with an ephemeral, in-memory
# test key. The helper is compiled to run only the offline screenshot mode.
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$work=Join-Path $PSScriptRoot ('fixture-migration-'+[Guid]::NewGuid().ToString('N'))
$native=Join-Path $root 'target\release\ByPass.exe'
$version=([version]([regex]::Match((Get-Content -LiteralPath "$root\src\Version.cs" -Raw),'Value = "([0-9.]+)"').Groups[1].Value)).ToString(3)
if($Packaged){$native=Join-Path $root "dist\ByPass-$version.exe"}
$compat=Join-Path $work 'Obhod'
$target=Join-Path $work 'ByPass.exe'
$helper=Join-Path $compat 'Obhod.exe'
$public=Join-Path $work 'test-public.xml'
$manifest=Join-Path $work 'update.json'
$archive=Join-Path $work "Obhod-$version-win-x64.zip"
$compiler=Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
. "$root\tools\signing.ps1"
function Get-FixtureDigest([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
$rsa=[Security.Cryptography.RSACryptoServiceProvider]::new(2048)
$rsa.PersistKeyInCsp=$false
try {
    New-Item -ItemType Directory -Path $compat,"$work\data\engines\2.0.0\utils" -Force | Out-Null
    if($CheckRollback){
        $engine="$root\downloads\zapret-discord-youtube-2.0.0.zip"
        if((Get-FixtureDigest $engine) -ne 'd684dd566ff286a4c4fc5615e06455058859f01e98142e2853468a9509ac3d70'){throw 'Unexpected engine fixture'}
        Expand-Archive -LiteralPath $engine -DestinationPath "$work\upstream"
        Get-ChildItem -LiteralPath "$work\upstream\zapret-discord-youtube-2.0.0" -Force |
            Copy-Item -Destination "$work\data\engines\2.0.0" -Recurse -Force
    }
    $settings="$work\data\settings.json"
    '{"Strategy":"general.bat","Engine":"2.0.0","Custom":17}' | Set-Content -LiteralPath $settings
    $scope="$work\data\engines\2.0.0\utils\service-scope.json"
    '{}' | Set-Content -LiteralPath $scope
    $before=Get-FixtureDigest $settings
    [IO.File]::WriteAllText($public,$rsa.ToXmlString($false))
    & "$root\tools\build-transition.ps1" -Native $native -Output $helper -TestPublicKey $public
    $files=@('ShellUpdates','Updates','Engine','ServiceScope','Trust','UpstreamTrust','OwnerIdentity','OwnedJob','GitHubMetadata') | ForEach-Object {Join-Path $root "src\$_.cs"}
    & $compiler /nologo /target:exe /define:MIGRATION_TEST /main:LegacyBridge /platform:x64 "/resource:$public,ZapretDesktop.UpdatePublicKey" "/out:$target" /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.ServiceProcess.dll /reference:System.Web.Extensions.dll /reference:System.Net.Http.dll /reference:System.IO.Compression.dll /reference:System.IO.Compression.FileSystem.dll $files "$PSScriptRoot\LegacyBridge.cs"
    if($LASTEXITCODE){throw 'Migration test parent compilation failed'}
    $old=Get-FixtureDigest $target
    $hashes=@{exe=(Get-FixtureDigest $helper);config=(Get-FixtureDigest "$helper.config");native=(Get-FixtureDigest $native)}
    $identity=@{schema=1;kind='ByPass-build';owner='xxXdemidXxx';version=$version;source_commit=('a'*40);shell_files=$hashes}
    [IO.File]::WriteAllText("$compat\build-proof.json",(Add-ByPassSignature -Json ($identity|ConvertTo-Json -Depth 8) -Key $rsa))
    Compress-Archive -LiteralPath $compat -DestinationPath $archive
    $name=Split-Path -Leaf $archive
    $asset=@{name=$name;browser_download_url="https://github.com/xxXdemidXxx/discord_obhod_app/releases/download/v$version/$name";size=(Get-Item -LiteralPath $archive).Length;digest="sha256:$(Get-FixtureDigest $archive)"}
    $release=@{schema=1;tag_name="v$version";source_commit=$identity.source_commit;shell_files=$hashes.Clone();draft=$false;prerelease=$false;assets=@($asset,@{name="ByPass-win-x64.zip"})}
    foreach($invalid in @($true,$false)) {
        $release.shell_files.native=if($invalid){'0'*64}else{$hashes.native}
        [IO.File]::WriteAllText($manifest,(Add-ByPassSignature -Json ($release | ConvertTo-Json -Depth 10) -Key $rsa -LegacyFields))
        $result=& $target $work $manifest $archive
        if($invalid){
            if($LASTEXITCODE -eq 0 -or (Get-FixtureDigest $target) -ne $old -or (Test-Path -LiteralPath "$work\legacy-parent-ready.txt")){throw 'Wrong native receipt accepted'}
        }elseif($LASTEXITCODE -ne 0){throw "Valid migration refused $result"}
    }
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while(-not (Test-Path -LiteralPath "$work\ByPass-preview-6.png") -and $timer.Elapsed.TotalSeconds -lt 35) {
        Start-Sleep -Milliseconds 150
        if(-not $CheckWindow -and (Test-Path -LiteralPath "$work\data\app-update-result.json") -and $timer.Elapsed.TotalSeconds -gt 6){break}
    }
    if(-not (Get-Content -LiteralPath "$work\data\app-update-result.json" -Raw|ConvertFrom-Json).Success){throw 'Update helper failed'}
    if((Get-FixtureDigest $target) -ne $hashes.native -or (Get-FixtureDigest "$target.previous") -ne $old){throw 'Native target or previous version damaged'}
    if((Get-FixtureDigest $settings) -ne $before -or -not (Test-Path -LiteralPath $scope)){throw 'Settings or scope damaged'}
    $snapshots=@(Get-ChildItem -LiteralPath "$work\data\app-updates" -Filter 'settings-before-migration.json' -Recurse -File)
    if($snapshots.Count -ne 1 -or (Get-FixtureDigest $snapshots[0].FullName) -ne $before){throw 'Missing original .NET settings snapshot'}
    if($CheckWindow -and -not (Test-Path -LiteralPath "$work\ByPass-preview-6.png")){throw 'Native window did not appear'}
    Write-Output "Migration 0.7.1 -> $version OK. Bad receipt rejected, native EXE and old backup verified, settings and scope preserved."
    if($CheckRollback){
        # Wait until the offline preview process releases its executable.
        for($i=0;;$i++){
            try{
                $handle=[IO.File]::Open($target,'Open','ReadWrite','None')
                $handle.Dispose()
                break
            }catch{if($i -ge 60){throw}; Start-Sleep -Milliseconds 150}
        }
        $previous=$env:BYPASS_MIGRATION_FIXTURE
        $checkParent=$env:BYPASS_MIGRATION_WINDOW_HASH
        Push-Location $root
        try {
            $env:BYPASS_MIGRATION_FIXTURE=Split-Path -Leaf $work
            $env:BYPASS_MIGRATION_WINDOW_HASH=if($CheckWindow){$hashes.native}else{$null}
            & cargo test --release --locked --offline --features bundled-core legacy::tests::migrated_installation -- --exact --ignored
            if($LASTEXITCODE){throw 'Return to .NET failed'}
        } finally {
            $env:BYPASS_MIGRATION_FIXTURE=$previous
            $env:BYPASS_MIGRATION_WINDOW_HASH=$checkParent
            Pop-Location
        }
        if($CheckWindow -and !(Test-Path -LiteralPath "$work\data\app-updates\legacy-fixture\ready")){throw 'Parent handoff did not complete'}
        & "$root\tools\verify-build.ps1" -Executable $target
        if([Reflection.AssemblyName]::GetAssemblyName($target).Version.ToString(3) -ne '0.7.1'){throw 'Incorrect rollback version'}
        if((Get-FixtureDigest "$work\data\app-updates\legacy-fixture\backup\ByPass.exe") -ne $hashes.native){throw 'Native backup damaged'}
        if(-not (Test-Path -LiteralPath $scope)){throw 'Rollback lost scope'}
        $probe=Join-Path $work 'LegacyReturn.exe'
        & $compiler /nologo /target:exe /platform:x64 "/out:$probe" "/reference:$target" /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Net.Http.dll "$PSScriptRoot\LegacyReturn.cs"
        if($LASTEXITCODE){throw 'Return probe compilation failed'}
        & $probe
        if($LASTEXITCODE){throw 'Legacy client initialization failed'}
        Write-Output "Return $version -> signed 0.7.1 verified. No legacy event loop or driver started."
    }
}finally{
    $rsa.Dispose()
    if([IO.Path]::GetFullPath($work).StartsWith("$PSScriptRoot\fixture-migration-",[StringComparison]::OrdinalIgnoreCase)){
        for($i=0;$i -lt 30 -and (Test-Path -LiteralPath $work);$i++){
            Start-Sleep -Milliseconds 250
            try{Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Stop}catch{if($i -eq 29){throw}}
        }
    }
}
