# Cache only the signed .NET shell components required for an offline return.
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$dir=Join-Path $root 'downloads\legacy-0.7.1'
$base='https://github.com/xxXdemidXxx/bypass_app/releases/download/v0.7.1'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
function Get-PinnedLegacyFile([string]$Name,[string]$Digest) {
    $file=Join-Path $dir $Name
    if(-not (Test-Path -LiteralPath $file)){
        $part="$file.$([guid]::NewGuid().ToString('N')).tmp"
        try{
            Invoke-WebRequest -Uri "$base/$Name" -OutFile $part -TimeoutSec 120
            if((Get-FileHash -LiteralPath $part).Hash -ne $Digest){throw "Wrong legacy file hash: $Name"}
            Move-Item -LiteralPath $part -Destination $file
        }finally{if(Test-Path -LiteralPath $part){Remove-Item -LiteralPath $part -Force}}
    }
    if((Get-FileHash -LiteralPath $file).Hash -ne $Digest){throw "Invalid cached legacy file: $Name"}
    return $file
}
$null=Get-PinnedLegacyFile 'update.json' 'd430652fce7d9f5b369db36c90fbecbbcdf660f0b36694ae74adb10ef1258693'
$archive=Get-PinnedLegacyFile 'Obhod-0.7.1-win-x64.zip' '7753754fa488b07cb2fbcc9ec3b858d02feb70318ff0d39947c6607a488d4911'
$zip=[IO.Compression.ZipFile]::OpenRead($archive)
try{
    foreach($name in 'Obhod.exe','Obhod.exe.config','build-proof.json'){
        $entry=$zip.GetEntry("Obhod/$name")
        if(!$entry -or $entry.Length -gt 4MB){throw "Invalid legacy entry: $name"}
        $path=Join-Path $dir $name
        $stream=$entry.Open()
        try{$hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream))}finally{$stream.Dispose()}
        if(!(Test-Path -LiteralPath $path)){
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$path,$false)
        }
        if((Get-FileHash -LiteralPath $path).Hash -ne $hash){throw "Legacy component has changed: $name"}
    }
}finally{$zip.Dispose()}
& "$PSScriptRoot\verify-build.ps1" -Executable "$dir\Obhod.exe"
