# Installs the similarity-ts binary for Windows from GitHub Releases.
#
#   irm https://raw.githubusercontent.com/ArneSchoonvliet/similarity/main/install.ps1 | iex
#
# Settings (environment variables):
#   SIMILARITY_TS_VERSION      release to install, e.g. v0.6.0 (default: the latest release)
#   SIMILARITY_TS_INSTALL_DIR  directory for similarity-ts.exe
#                              (default: %LOCALAPPDATA%\Programs\similarity-ts)
#   SIMILARITY_TS_REPO         GitHub repository with the releases
#                              (default: ArneSchoonvliet/similarity)
#   SIMILARITY_TS_BASE_URL     download location (default: https://github.com/$REPO/releases)
#
# The directory is added to the user's PATH. The download is checked against the release's
# SHA256SUMS.txt. Works in Windows PowerShell 5.1 and PowerShell 7.

& {
    $ErrorActionPreference = 'Stop'
    # The progress bar makes Invoke-WebRequest many times slower in Windows PowerShell.
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repo = if ($env:SIMILARITY_TS_REPO) { $env:SIMILARITY_TS_REPO } else { 'ArneSchoonvliet/similarity' }
    $baseUrl = if ($env:SIMILARITY_TS_BASE_URL) { $env:SIMILARITY_TS_BASE_URL } else { "https://github.com/$repo/releases" }
    $version = if ($env:SIMILARITY_TS_VERSION) { $env:SIMILARITY_TS_VERSION } else { 'latest' }
    $installDir = if ($env:SIMILARITY_TS_INSTALL_DIR) { $env:SIMILARITY_TS_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\similarity-ts' }

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "similarity-ts installer: no prebuilt binary for 32-bit Windows; build from source with: cargo install --git https://github.com/$repo similarity-ts"
    }
    # x64 binary; Windows on Arm runs it through emulation.
    $target = 'x86_64-pc-windows-msvc'

    if ($version -eq 'latest') {
        $releaseUrl = "$baseUrl/latest/download"
    } else {
        if (-not $version.StartsWith('v')) { $version = "v$version" }
        $releaseUrl = "$baseUrl/download/$version"
    }

    $asset = "similarity-ts-$target.zip"
    $download = {
        param($name)
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "$releaseUrl/$name" -OutFile (Join-Path $tmp $name)
        } catch {
            throw "similarity-ts installer: could not download $releaseUrl/$name (is there a release $version with a $target build?): $($_.Exception.Message)"
        }
    }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("similarity-ts-" + [Guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        Write-Host "similarity-ts installer: downloading $releaseUrl/$asset"
        & $download $asset
        & $download 'SHA256SUMS.txt'

        # Lines are "<hash>  <file>"; some tools write "<hash> *<file>".
        $expected = $null
        foreach ($line in Get-Content (Join-Path $tmp 'SHA256SUMS.txt')) {
            $fields = $line.Trim() -split '\s+', 2
            if ($fields.Count -eq 2 -and $fields[1].TrimStart('*') -eq $asset) { $expected = $fields[0].ToLower() }
        }
        if (-not $expected) { throw "similarity-ts installer: $asset is not listed in SHA256SUMS.txt" }
        $actual = (Get-FileHash -Algorithm SHA256 -Path (Join-Path $tmp $asset)).Hash.ToLower()
        if ($actual -ne $expected) {
            throw "similarity-ts installer: checksum mismatch for ${asset}: expected $expected, got $actual"
        }

        Expand-Archive -Path (Join-Path $tmp $asset) -DestinationPath $tmp -Force
        $exe = Join-Path $tmp "similarity-ts-$target\similarity-ts.exe"
        if (-not (Test-Path $exe)) { throw "similarity-ts installer: $asset does not contain similarity-ts.exe" }

        New-Item -ItemType Directory -Path $installDir -Force | Out-Null
        $destination = Join-Path $installDir 'similarity-ts.exe'
        # A running exe cannot be overwritten, but it can be renamed out of the way.
        if (Test-Path $destination) {
            $old = "$destination.old"
            Remove-Item $old -Force -ErrorAction SilentlyContinue
            Move-Item $destination $old -Force
            Remove-Item $old -Force -ErrorAction SilentlyContinue
        }
        Copy-Item $exe $destination
    } finally {
        Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }

    $installed = & $destination --version
    Write-Host "similarity-ts installer: installed $installed to $destination"

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $entries = @($userPath -split ';' | Where-Object { $_ })
    if ($entries -notcontains $installDir) {
        [Environment]::SetEnvironmentVariable('Path', (($entries + $installDir) -join ';'), 'User')
        Write-Host "similarity-ts installer: added $installDir to your PATH; open a new terminal to use it"
    }
    if (($env:Path -split ';') -notcontains $installDir) { $env:Path = "$env:Path;$installDir" }
}
