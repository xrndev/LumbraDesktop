# Crea target\instalador\Lumbra-<version>-x64.exe. Descarga NSIS y libmpv, con hash fijado, si faltan.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$nsis = Join-Path $root 'target\nsis\nsis-3.13\makensis.exe'
if (-not (Test-Path $nsis)) {
    $zip = Join-Path ([IO.Path]::GetTempPath()) 'nsis-3.13.zip'
    Invoke-WebRequest -UseBasicParsing 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip' -OutFile $zip
    if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8') { Remove-Item $zip; throw 'El hash de NSIS no coincide' }
    Expand-Archive $zip (Join-Path $root 'target\nsis') -Force
    Remove-Item $zip
}
if (-not (Test-Path (Join-Path $root 'third_party\libmpv\libmpv-2.dll'))) { & (Join-Path $PSScriptRoot 'fetch-libmpv.ps1') }
# Donde la aplicación busca versiones nuevas.
if (-not $env:LUMBRA_REPO) { $env:LUMBRA_REPO = 'xrndev/LumbraDesktop' }
# Sin esto, el programa lleva escrita la carpeta personal de quien lo compila.
$env:RUSTFLAGS = $null
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
$env:CFLAGS_x86_64_pc_windows_msvc = "/d1trimfile:$env:USERPROFILE\"
& cargo build --release -p lumbra-desktop --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'No compila' }
$version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
$dir = Join-Path $root 'target\instalador'; New-Item -ItemType Directory -Force $dir | Out-Null
$out = Join-Path $dir "Lumbra-$version-x64.exe"
& $nsis /V2 /INPUTCHARSET UTF8 "/DROOT=$root" "/DVERSION=$version" "/DOUT=$out" (Join-Path $root 'instalador\lumbra.nsi')
if ($LASTEXITCODE -ne 0) { throw 'Falla el instalador' }
Get-Item $out, (Join-Path $root 'target\release\lumbra.exe') | ForEach-Object { '{0}: {1:n1} MB' -f $_.Name, ($_.Length / 1MB) }
