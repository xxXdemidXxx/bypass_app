$ErrorActionPreference = 'Stop'
$projectDir = $PSScriptRoot
$version = ([version]([regex]::Match((Get-Content -LiteralPath "$projectDir\src\Version.cs" -Raw), 'Value = "([0-9.]+)"').Groups[1].Value)).ToString(3)
$exe = "Obhod-$version.exe"
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$dist = Join-Path $projectDir 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$icon = Join-Path $projectDir 'assets\ByPass.ico'
# An icon is a versioned resource. Checkout timestamps and local GDI+ versions
# must never decide which bytes go into a signed package.
if (-not (Test-Path -LiteralPath $icon -PathType Leaf)) { throw 'Restore assets/ByPass.ico from Git before building.' }
$native=Join-Path $dist "ByPass-$version.exe"
$cargoVersion=[regex]::Match((Get-Content -LiteralPath "$projectDir\Cargo.toml" -Raw),'(?m)^version = "([0-9.]+)"').Groups[1].Value
if($version -ne $cargoVersion){throw 'Cargo and updater versions must match'}
Push-Location $projectDir
try {
    & "$projectDir\fetch-engine.ps1" -Version '2.0.0'
    & "$projectDir\tools\fetch-legacy.ps1"
    & cargo build --release --locked --features bundled-core --bin ByPass
    if($LASTEXITCODE){throw 'Rust build failed'}
    Copy-Item -LiteralPath "$projectDir\target\release\ByPass.exe" -Destination $native -Force
}finally{Pop-Location}
$template=Join-Path $dist 'ByPass.resources.dll'
& $compiler /nologo /target:library /platform:x64 "/out:$template" "/win32icon:$icon" "/win32manifest:$projectDir\app.manifest" "$projectDir\src\Version.cs"
if ($LASTEXITCODE -ne 0) {throw 'Windows resource build failed'}
if(-not ('NativeResources' -as [type])){Add-Type -Path "$projectDir\tools\NativeResources.cs"}
[NativeResources]::Copy($template,$native)
if([Diagnostics.FileVersionInfo]::GetVersionInfo($native).FileVersion -ne "$version.0"){throw 'Native resource mismatch'}
& "$projectDir\tools\sign-executable.ps1" -Path $native
& "$projectDir\tools\build-transition.ps1" -Native $native -Output "$dist\$exe"
& "$projectDir\tools\sign-executable.ps1" -Path "$dist\$exe"
Write-Output "Built: $dist\ByPass-$version.exe"
