# Build dist\EpochBrawl-windows-x64.zip. Run on 64-bit Windows.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:AVALONIA_TELEMETRY_OPTOUT = '1'
$target = 'x86_64-pc-windows-msvc'
# Link the C runtime in, so players need nothing extra; keep local folder names out of the binary.
$env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$($PWD.Path)=/src --remap-path-prefix=$($env:USERPROFILE)=/home"

cargo build --release --target $target
$publish = 'target\publish-win-x64'
if (Test-Path $publish) { Remove-Item -Recurse -Force $publish }
dotnet publish app -c Release -r win-x64 --self-contained true "-p:EngineDir=$($PWD.Path)\target\$target\release" -o $publish
if (-not (Test-Path "$publish\epoch_engine.dll")) { throw 'the engine is missing from the build' }

Copy-Item LICENSE, NOTICE, ASSETS-LICENSE.md $publish
python scripts\notices.py $target $publish "$publish\THIRD-PARTY-NOTICES.txt"

New-Item -ItemType Directory -Force -Path dist | Out-Null
Compress-Archive -Force -Path "$publish\*" -DestinationPath dist\EpochBrawl-windows-x64.zip
Write-Host 'built dist\EpochBrawl-windows-x64.zip'
