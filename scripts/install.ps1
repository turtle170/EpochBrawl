# EpochBrawl installer for Windows: downloads the latest release, checks it, installs it for
# this user and adds a Start menu entry. Needs no administrator rights.
# Run in a child scope, so piping this into iex leaves the caller's session as it was.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    # The release workflow fills in the repository.
    $repo = if ($env:EPOCHBRAWL_REPO) { $env:EPOCHBRAWL_REPO } else { '__REPO__' }
    $base = if ($env:EPOCHBRAWL_BASE) { $env:EPOCHBRAWL_BASE } else { "https://github.com/$repo/releases/latest/download" }
    $dest = Join-Path $env:LOCALAPPDATA 'Programs\EpochBrawl'
    $zip = 'EpochBrawl-windows-x64.zip'

    if (-not [Environment]::Is64BitOperatingSystem) { throw 'EpochBrawl needs 64-bit Windows.' }
    if (Get-Process -Name EpochBrawl -ErrorAction SilentlyContinue) { throw 'Close the game first, then run this again.' }

    $work = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        Write-Host 'Downloading EpochBrawl...'
        Invoke-WebRequest -UseBasicParsing "$base/$zip" -OutFile "$work\$zip"
        Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile "$work\SHA256SUMS"
        $line = Get-Content "$work\SHA256SUMS" | Where-Object { $_ -match "\s\*?$([regex]::Escape($zip))$" }
        $wanted = ("$line".Trim() -split '\s+')[0]
        if (-not $wanted -or (Get-FileHash -Algorithm SHA256 "$work\$zip").Hash -ne $wanted) {
            throw 'The download does not match its checksum. Nothing was installed.'
        }

        # Unpack beside the destination, then swap, so a failure keeps the old copy.
        New-Item -ItemType Directory -Force -Path (Split-Path $dest) | Out-Null
        if (Test-Path "$dest.new") { Remove-Item -Recurse -Force "$dest.new" }
        if (Test-Path "$dest.old") { Remove-Item -Recurse -Force "$dest.old" }
        Expand-Archive -Path "$work\$zip" -DestinationPath "$dest.new"
        if (-not (Test-Path "$dest.new\EpochBrawl.exe")) { throw 'The download holds no game. Nothing was installed.' }
        Get-ChildItem -Recurse -File "$dest.new" | Unblock-File
        if (Test-Path $dest) { Rename-Item $dest "$dest.old" }
        Rename-Item "$dest.new" $dest
        if (Test-Path "$dest.old") { Remove-Item -Recurse -Force "$dest.old" }

        $shell = New-Object -ComObject WScript.Shell
        $shortcut = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Programs')) 'EpochBrawl.lnk'))
        $shortcut.TargetPath = "$dest\EpochBrawl.exe"
        $shortcut.WorkingDirectory = $dest
        $shortcut.Save()

        Write-Host "Installed to $dest"
        Write-Host 'Start it from the Start menu: EpochBrawl'
    }
    finally {
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    }
}
