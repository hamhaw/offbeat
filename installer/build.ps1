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

    # The conditions page wants its text as RTF, so turn LICENSE into that. Its
    # lines are joined up again, so that they fit the page.
    $text = (Get-Content LICENSE -Raw).Replace("`r`n", "`n").Trim()
    $parts = $text -split "\n\n" | ForEach-Object { $_.Replace("`n", ' ') }
    $rtf = '{\rtf1\ansi{\fonttbl{\f0 Segoe UI;}}\f0\fs18 ' + ($parts -join '\par\par ') + '}'
    Set-Content "$out\conditions.rtf" $rtf -Encoding ascii

    # candle reads our description, then light packs everything into the .msi.
    & "$Wix\candle.exe" -nologo -arch x64 -ext WixUtilExtension "-dVersion=$version" `
        "-dProgram=$out\release\offbeat.exe" `
        "-dConditions=$out\conditions.rtf" -out "$out\" installer\offbeat.wxs installer\pages.wxs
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
