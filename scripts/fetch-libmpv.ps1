# Descarga libmpv con version y hash fijados y la deja en third_party/libmpv.
$ErrorActionPreference = 'Stop'
$tag  = '2026-12-26-b7b815eabe'
$file = 'mpv-dev-x86_64-20261226-git-b7b815eabe.7z'
$hash = '1b10409b464f18941b60ed43c64ad0c688e0637cb9b8ac01cc29212db3c35640'
$dest = Join-Path $PSScriptRoot '..\third_party\libmpv'
$tmp  = Join-Path ([IO.Path]::GetTempPath()) $file
Invoke-WebRequest -UseBasicParsing "https://github.com/zhongfly/mpv-winbuild/releases/download/$tag/$file" -OutFile $tmp
if ((Get-FileHash $tmp -Algorithm SHA256).Hash -ne $hash) { Remove-Item $tmp; throw 'El hash de libmpv no coincide' }
New-Item -ItemType Directory -Force $dest | Out-Null
& "$env:SystemRoot\System32\tar.exe" -xf $tmp -C $dest libmpv-2.dll
if ($LASTEXITCODE -ne 0) { throw 'No se pudo extraer libmpv-2.dll' }
Remove-Item $tmp
Write-Output "libmpv lista en $dest"
