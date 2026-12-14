param([switch]$OwnerSignature)
$ErrorActionPreference = 'Stop'
$coreVersion = '2.0.0'
$coreHash = 'd684dd566ff286a4c4fc5615e06455058859f01e98142e2853468a9509ac3d70'
& (Join-Path $PSScriptRoot 'fetch-engine.ps1') -Version $coreVersion
& (Join-Path $PSScriptRoot 'fetch-alternatives.ps1')
$version = ([version]([regex]::Match((Get-Content -LiteralPath "$PSScriptRoot\src\Version.cs" -Raw), 'Value = "([0-9.]+)"').Groups[1].Value)).ToString(3)
& (Join-Path $PSScriptRoot 'build.ps1')
$archive = Join-Path $PSScriptRoot "downloads\zapret-discord-youtube-$coreVersion.zip"
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $coreHash) {throw 'Official archive SHA-256 mismatch'}
$releaseDir = Join-Path $PSScriptRoot 'releases'
$stage = Join-Path $releaseDir ('stage-' + [Guid]::NewGuid().ToString('N'))
$appDir = Join-Path $stage 'Obhod'
New-Item -ItemType Directory -Force -Path $appDir | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot "dist\Obhod-$version.exe") -Destination (Join-Path $appDir 'Obhod.exe')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot "dist\Obhod-$version.exe.config") -Destination (Join-Path $appDir 'Obhod.exe.config')
$native=Join-Path $PSScriptRoot "dist\ByPass-$version.exe"
$files=@{
    exe=(Get-FileHash -LiteralPath (Join-Path $appDir 'Obhod.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
    config=(Get-FileHash -LiteralPath (Join-Path $appDir 'Obhod.exe.config') -Algorithm SHA256).Hash.ToLowerInvariant()
    native=(Get-FileHash -LiteralPath $native -Algorithm SHA256).Hash.ToLowerInvariant()
}
if($OwnerSignature) {
    if(& git -C $PSScriptRoot status --porcelain){throw 'Owner signature requires a clean committed source tree'}
    . "$PSScriptRoot\tools\signing.ps1"
    $buildProof=@{schema=1;kind='ByPass-build';owner='xxXdemidXxx';version=$version;source_commit=(& git -C $PSScriptRoot rev-parse HEAD);shell_files=$files} | ConvertTo-Json -Depth 8 -Compress
    $key=Get-ByPassSigningKey
    try{[IO.File]::WriteAllText((Join-Path $appDir 'build-proof.json'),(Add-ByPassSignature -Json $buildProof -Key $key),[Text.UTF8Encoding]::new($false))}finally{$key.Dispose()}
    Copy-Item -LiteralPath (Join-Path $appDir 'build-proof.json') -Destination (Join-Path $releaseDir 'build-proof.json') -Force
}
# The managed bridge is only for installed .NET clients. They already have a
# core and only extract the three files in this archive.
$zip = Join-Path $releaseDir "Obhod-$version-win-x64.zip"
Compress-Archive -LiteralPath $appDir -DestinationPath $zip -Force
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath ($zip + '.sha256.txt') -Value "$hash  Obhod-$version-win-x64.zip" -Encoding ASCII
$appDir = Join-Path $stage 'ByPass'
New-Item -ItemType Directory -Path $appDir | Out-Null
Copy-Item -LiteralPath $native -Destination (Join-Path $appDir 'ByPass.exe')
if($OwnerSignature){Copy-Item -LiteralPath (Join-Path $releaseDir 'build-proof.json') -Destination $appDir}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'LICENSE') -Destination $appDir
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'licenses') -Destination (Join-Path $appDir 'licenses') -Recurse
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'TESTING-GUIDE.txt') -Destination (Join-Path $appDir 'GUIDE.txt')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'docs\DRIVER-SHUTDOWN.md') -Destination (Join-Path $appDir 'DRIVER-SHUTDOWN.txt')
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'docs\ENGINES.md') -Destination (Join-Path $appDir 'ENGINES.txt')
$alternative=Join-Path $appDir 'data/alternatives/byedpi-0.17.3'
New-Item -ItemType Directory -Path $alternative -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'downloads/alternatives/byedpi-0.17.3/ciadpi.exe') -Destination $alternative
$unpacked = Join-Path $stage 'official'
Expand-Archive -LiteralPath $archive -DestinationPath $unpacked
$engine = Join-Path $appDir "data\engines\$coreVersion"
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $engine) | Out-Null
Copy-Item -LiteralPath (Join-Path $unpacked "zapret-discord-youtube-$coreVersion") -Destination $engine -Recurse
Copy-Item -LiteralPath $archive -Destination (Join-Path $engine '.upstream-archive.zip')
@{version=$coreVersion;archive_sha256=$coreHash;archive_size=(Get-Item -LiteralPath $archive).Length} | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $engine '.upstream-release.json') -Encoding UTF8
$gameFilter = Join-Path $engine 'utils\game_filter.enabled'
if (Test-Path -LiteralPath $gameFilter) {Remove-Item -LiteralPath $gameFilter}
foreach ($file in @('list-general-user.txt','list-exclude-user.txt','ipset-exclude-user.txt')) {
    $value = if ($file.StartsWith('ipset')) {'203.0.113.113/32'} else {'domain.example.abc'}
    Set-Content -LiteralPath (Join-Path $engine "lists\$file") -Value $value -Encoding ASCII
}
$ipsetHash = (Get-FileHash -LiteralPath (Join-Path $engine 'lists\ipset-all.txt') -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath (Join-Path $engine '.upstream-ipset.sha256') -Value $ipsetHash -Encoding ASCII
@{Engine=$coreVersion;PreviousEngine='';Strategy='general.bat';CheckUpdates=$true;AutoAppUpdates=$true} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $appDir 'data\settings.json') -Encoding UTF8
$download = Join-Path $releaseDir 'ByPass-win-x64.zip'
Compress-Archive -LiteralPath $appDir -DestinationPath $download -Force
$downloadHash = (Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath ($download + '.sha256.txt') -Value "$downloadHash  ByPass-win-x64.zip" -Encoding ASCII
Write-Output "Download: $download"
Write-Output "Compatible update archive: $zip"
Write-Output "SHA-256: $hash"
$metadata = @{
    schema=1
    source_commit=(& git -C $PSScriptRoot rev-parse HEAD)
    source_dirty=([bool](& git -C $PSScriptRoot status --porcelain))
    shell_files=$files
    tag_name="v$version";draft=$false;prerelease=$false
    assets=@(
        @{name="Obhod-$version-win-x64.zip";browser_download_url="https://github.com/xxXdemidXxx/discord_obhod_app/releases/download/v$version/Obhod-$version-win-x64.zip";size=(Get-Item -LiteralPath $zip).Length;digest="sha256:$hash"}
        @{name="ByPass-win-x64.zip";browser_download_url="https://github.com/xxXdemidXxx/bypass_app/releases/download/v$version/ByPass-win-x64.zip";size=(Get-Item -LiteralPath $download).Length;digest="sha256:$downloadHash"}
    )
} | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText((Join-Path $releaseDir 'update-unsigned.json'),$metadata,(New-Object Text.UTF8Encoding($false)))
& "$PSScriptRoot\tests\PackageTests.ps1" -ReleaseDirectory $releaseDir
# Do not leave an older signed manifest beside a newly built archive.
if(Test-Path -LiteralPath (Join-Path $releaseDir 'update.json')){Remove-Item -LiteralPath (Join-Path $releaseDir 'update.json')}
$resolvedStage=[IO.Path]::GetFullPath($stage)
if(-not $resolvedStage.StartsWith([IO.Path]::GetFullPath($releaseDir)+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Invalid package staging path'}
Remove-Item -LiteralPath $resolvedStage -Recurse -Force
