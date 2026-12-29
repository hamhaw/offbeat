# Builds Offbeat and puts it in an installer: target\installer\offbeat-<version>.msi
#
#   .\installer\build.ps1 -Wix C:\path\to\wix
#
# WiX 3.14 is the free tool that makes the .msi. If it's installed, leave out
# -Wix, as its installer saves its location for us.

param([string]$Wix = "$env:WIX\bin")

$ErrorActionPreference = 'Stop'

# Work from the project's folder, wherever this was started from.
Push-Location (Split-Path $PSScriptRoot)
try {
    if (-not (Test-Path "$Wix\candle.exe")) {
        throw "Can't find WiX. Say where it is with -Wix."
    }

    # Cargo.toml has the version number.
    $version = (Select-String Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    $out = 'target\installer'

    # Extra settings for the version we share:
    #   crt-static         puts Microsoft's C++ files in the .exe, as some PCs
    #                      don't have them
    #   remap-path-prefix  Rust notes where the code was built, which includes
    #                      your Windows username. This swaps it for "home".
    # They're separated by character 31, so that spaces in a folder are fine.
    $flags = '-Ctarget-feature=+crt-static', "--remap-path-prefix=$env:USERPROFILE=home"
    $before = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        cargo build --release --locked --target-dir $out
        if ($LASTEXITCODE) { throw 'Building Offbeat failed.' }
    }
    finally {
        $env:CARGO_ENCODED_RUSTFLAGS = $before
    }

    # You see the user agreement and the privacy policy before installing. The
    # licence goes under the agreement, with its lines joined up to fit the page.
    . installer\rtf.ps1
    $licence = (Get-Content LICENSE -Raw).Replace("`r`n", "`n").Trim()
    $licence = $licence -replace '(?<!\n)\n(?!\n)', ' '
    $terms = (Get-Content TERMS.md -Raw -Encoding utf8).Trim()
    $terms = "$terms`n`n## The code's licence`n`n$licence"
    Set-Content "$out\terms.rtf" (ConvertTo-Rtf $terms) -Encoding ascii
    $privacy = (Get-Content PRIVACY.md -Raw -Encoding utf8).Trim()
    Set-Content "$out\privacy.rtf" (ConvertTo-Rtf $privacy) -Encoding ascii

    # candle reads our description, then light packs everything into the .msi.
    & "$Wix\candle.exe" -nologo -arch x64 -ext WixUtilExtension "-dVersion=$version" `
        "-dProgram=$out\release\offbeat.exe" `
        "-dTerms=$out\terms.rtf" "-dPrivacy=$out\privacy.rtf" -out "$out\" installer\offbeat.wxs installer\pages.wxs
    if ($LASTEXITCODE) { throw 'WiX could not read our description.' }

    # light also checks for mistakes. Two of its checks don't fit us:
    #   ICE61  warns that the same version can be installed again, which we want
    #   ICE91  warns that this is only for one account, which is the idea
    & "$Wix\light.exe" -nologo -ext WixUtilExtension -ext WixUIExtension `
        -cultures:en-us -loc installer\words.wxl -spdb -sice:ICE61 -sice:ICE91 `
        -out "$out\offbeat-$version.msi" "$out\offbeat.wixobj" "$out\pages.wixobj"
    if ($LASTEXITCODE) { throw 'WiX could not make the installer.' }

    Write-Host "Made $out\offbeat-$version.msi"
}
finally {
    Pop-Location
}
