param([Parameter(Mandatory)][string]$ReleaseDirectory)
$ErrorActionPreference='Stop'
$metadata=Get-Content -LiteralPath (Join-Path $ReleaseDirectory 'update-unsigned.json') -Raw | ConvertFrom-Json
function Get-PackageFileHash($Zip,[string]$Name){
    $entry=$Zip.GetEntry($Name)
    if(-not $entry){throw "Missing package entry $Name"}
    $stream=$entry.Open()
    try{[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()}finally{$stream.Dispose()}
}
if($metadata.assets.Count -ne 2){throw 'Expected two release archives'}
foreach($asset in $metadata.assets){
    $path=Join-Path $ReleaseDirectory $asset.name
    if($asset.size -ne (Get-Item -LiteralPath $path).Length -or $asset.size -gt 64MB -or $asset.digest -ne ('sha256:'+(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash)){throw 'Package metadata mismatch'}
    $zip=[IO.Compression.ZipFile]::OpenRead($path)
    try{
        $names=$zip.Entries.FullName
        if($asset.name -eq 'ByPass-win-x64.zip'){
            if($names -match '(?i)(\.rs$|\.cs$|\.pfx$|\.key$|\.exe.config$|/Obhod.exe$|/ByPass.EngineHost.exe$|^ByPass/(tests|tools)/)' -or $names -notcontains 'ByPass/GUIDE.txt'){throw 'Unexpected contents in native ZIP'}
            if((Get-PackageFileHash $zip 'ByPass/ByPass.exe') -ne $metadata.shell_files.native){throw 'Unexpected native executable'}
            $profiles=@($names | Where-Object {$_ -match '^ByPass/data/engines/2\.0\.0/general[^/]*\.bat$'} | Sort-Object -Unique)
            if($profiles.Count -ne 24 -or $profiles -notcontains 'ByPass/data/engines/2.0.0/general.bat'){throw 'Expected all 24 zapret profiles'}
            if($zip.GetEntry('ByPass/data/engines/2.0.0/bin/winws2.exe').Length -le 0){throw 'Missing winws2.exe'}
            if((Get-PackageFileHash $zip 'ByPass/data/engines/2.0.0/.upstream-archive.zip') -ne 'd684dd566ff286a4c4fc5615e06455058859f01e98142e2853468a9509ac3d70'){throw 'Unexpected upstream archive'}
            if((Get-PackageFileHash $zip 'ByPass/data/alternatives/byedpi-0.17.3/ciadpi.exe') -ne 'eb53ceeeb981cc6735ac24bb1e51e725280b86630e80fdf19ddc4ee4a5b54ef4'){throw 'Unexpected alternate engine'}
        }else{
            if((Get-PackageFileHash $zip 'Obhod/Obhod.exe') -ne $metadata.shell_files.exe -or (Get-PackageFileHash $zip 'Obhod/Obhod.exe.config') -ne $metadata.shell_files.config){throw 'Unexpected migration executable or config'}
        }
    }finally{$zip.Dispose()}
}
Write-Output 'Package layouts, metadata, native EXE, bridge and original upstream hashes verified.'
