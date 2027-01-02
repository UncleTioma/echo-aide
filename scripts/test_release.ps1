<#
.SYNOPSIS
Checks the release scripts with a small repository and its "GitHub" in a temporary folder.
#>
$ErrorActionPreference = "Stop"
try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { }
. (Join-Path $PSScriptRoot "release_lib.ps1")
$Passed = 0

function Check($What, $Ok) {
    if (-not $Ok) { throw "НЕ ПРОЙДЕНО: $What" }
    $script:Passed++
}

function Fails($What, $Expected, [scriptblock]$Body) {
    $said = ""
    try { & $Body | Out-Null } catch { $said = "$_" }
    if ($said -notlike "*$Expected*") { throw "НЕ ПРОЙДЕНО: $What, відповідь '$said'" }
    $script:Passed++
}

foreach ($name in Get-ChildItem $PSScriptRoot -Filter *.ps1) {
    $errors = $null
    [void][System.Management.Automation.Language.Parser]::ParseFile($name.FullName, [ref]$null, [ref]$errors)
    Check "$($name.Name) розбирається" ($errors.Count -eq 0)
}

# The temporary folder of a GitHub runner has a short 8.3 name in its path; this one has not.
$Temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
$Root = Join-Path $Temp "echo-release-$PID"
$Work = Join-Path $Root "work"
$Hub = Join-Path $Root "hub.git"
$SavedUpdateKey = $env:ECHO_UPDATE_KEY
New-Item -ItemType Directory -Path "$Work\scripts", "$Work\crates\echo-app\src" -Force | Out-Null

function Write-Text($Path, $Text) { [System.IO.File]::WriteAllText((Join-Path $Work $Path), $Text, $Utf8NoBom) }

function Git {
    $ErrorActionPreference = "Continue"
    $out = git.exe -C $Work -c user.name=t -c user.email=t@example.com @args 2>&1
    if ($LASTEXITCODE -ne 0) { throw "git $args : $out" }
    return $out
}

# Runs the script of the small repository; $Typed is what the user types.
function Publish($Typed) {
    $ErrorActionPreference = "Continue"
    $out = $Typed | powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$Work\scripts\publish_release.ps1" @args 2>&1
    return [pscustomobject]@{ Ok = $LASTEXITCODE -eq 0; Text = ($out | Out-String) }
}

try {
    # --- Notes ---
    foreach ($lost in "??????????", "- ??? ??????", "Echo: ?? ????", ('"??"')) { Check "'$lost' зіпсовано" (Test-LostLetters $lost) }
    foreach ($fine in "Що нового?", "Really??", "Готово ?", "a?b=1&c=??d", "Перевірка оновлення") {
        Check "'$fine' ціле" (-not (Test-LostLetters $fine))
    }
    Fails "зіпсований NOTES" "знаки питання" { Get-ReleaseNotes $Work "1.2.0" "??????????" }
    $en = "# Notes`n`n## [1.2.0] - 2026-12-01`n`n- New.`n`n## [1.1.0] - 2026-11-01`n`n- Old.`n"
    Write-Text "RELEASE_NOTES.md" $en
    Fails "немає українського опису" "RELEASE_NOTES.uk.md" { Get-ReleaseNotes $Work "1.2.0" "" }
    Write-Text "RELEASE_NOTES.uk.md" $en
    Fails "опис не українською" "не українською" { Get-ReleaseNotes $Work "1.2.0" "" }
    Write-Text "RELEASE_NOTES.uk.md" "## [1.2.0]`r`n`r`n- Нове.`r`n"
    $notes = Get-ReleaseNotes $Work "1.2.0" ""
    Check "опис і дата з файлів" ($notes.En -eq "- New." -and $notes.Uk -eq "- Нове." -and $notes.Date -eq "2026-12-01T12:00:00Z")
    Fails "немає розділу" "1.3.0" { Get-ReleaseNotes $Work "1.3.0" "" }

    # --- The files of a release ---
    $files = Join-Path $Root "files"
    New-Item -ItemType Directory -Path $files | Out-Null
    [System.IO.File]::WriteAllText("$files\e.exe", "program")
    $url = "https://github.com/a/b/releases/download/v1.2.0/e.exe"
    [void](Write-ReleaseFiles $files "latest.json" "e.exe" "1.2.0" $url $notes)
    Assert-ReleaseFiles $files "latest.json" "e.exe" "1.2.0" $url
    $manifest = [System.IO.File]::ReadAllText("$files\latest.json") | ConvertFrom-Json
    Check "manifest" ($manifest.notes_uk -like "*- Нове." -and $manifest.size_bytes -eq 7 -and $manifest.url -eq $url)
    Fails "інша версія" "описує версію" { Assert-ReleaseFiles $files "latest.json" "e.exe" "1.3.0" $url }
    Fails "інша адреса" "веде на" { Assert-ReleaseFiles $files "latest.json" "e.exe" "1.2.0" "https://example.com/e.exe" }
    [System.IO.File]::WriteAllText("$files\e.exe", "Program")
    Fails "підмінений файл" "SHA-256" { Assert-ReleaseFiles $files "latest.json" "e.exe" "1.2.0" $url }

    # --- Signing ---
    $signScript = Join-Path $PSScriptRoot "sign_manifest.ps1"
    [System.IO.File]::WriteAllText("$files\e.exe", "program")
    $sha = Write-ReleaseFiles $files "latest.json" "e.exe" "1.2.0" $url $notes
    $ec = [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    $otherEc = [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    try {
        $pad32 = {
            param([byte[]]$b)
            if ($b.Length -eq 32) { return $b }
            $out = New-Object byte[] 32
            [Array]::Copy($b, 0, $out, 32 - $b.Length, $b.Length)
            return $out
        }
        $p = $ec.ExportParameters($true)
        $x = & $pad32 $p.Q.X; $y = & $pad32 $p.Q.Y; $d = & $pad32 $p.D
        $priv = New-Object byte[] 96
        [Array]::Copy($x, 0, $priv, 0, 32); [Array]::Copy($y, 0, $priv, 32, 32); [Array]::Copy($d, 0, $priv, 64, 32)
        $keyB64 = [Convert]::ToBase64String($priv)
        $env:ECHO_UPDATE_KEY = $keyB64

        $writeKey = {
            param([string]$path, [byte[]]$kx, [byte[]]$ky)
            $hex = @($kx + $ky | ForEach-Object { "0x{0:x2}" -f $_ }) -join ", "
            [System.IO.File]::WriteAllText($path, "pub const UPDATE_PUBLIC_KEY: &[u8] = &[$hex];`n", $Utf8NoBom)
        }
        $keyFile = Join-Path $Root "key.rs"
        & $writeKey $keyFile $x $y
        & $signScript -ManifestPath "$files\latest.json" -ExePath "$files\e.exe" -KeyFile $keyFile

        $raw = [System.IO.File]::ReadAllBytes("$files\latest.json")
        Check "підписаний manifest без BOM" (-not ($raw.Length -ge 3 -and $raw[0] -eq 0xEF -and $raw[1] -eq 0xBB -and $raw[2] -eq 0xBF))
        $signed = ([System.Text.Encoding]::UTF8.GetString($raw)) | ConvertFrom-Json
        $sigBytes = [Convert]::FromBase64String($signed.signature)
        $msgBytes = [System.Text.Encoding]::UTF8.GetBytes("echo-aide update v1`n1.2.0`n$sha`n7`n")
        Check "підпис перевіряється" ($sigBytes.Length -eq 64 -and $ec.VerifyData($msgBytes, $sigBytes, [System.Security.Cryptography.HashAlgorithmName]::SHA256))

        $env:ECHO_UPDATE_KEY = "$([char]0xFEFF) $keyB64`n"
        & $signScript -ManifestPath "$files\latest.json" -ExePath "$files\e.exe" -KeyFile $keyFile
        $bomSigned = ([System.Text.Encoding]::UTF8.GetString([System.IO.File]::ReadAllBytes("$files\latest.json"))) | ConvertFrom-Json
        $bomSigBytes = [Convert]::FromBase64String($bomSigned.signature)
        Check "підпис перевіряється з BOM" ($bomSigBytes.Length -eq 64 -and $ec.VerifyData($msgBytes, $bomSigBytes, [System.Security.Cryptography.HashAlgorithmName]::SHA256))
        $env:ECHO_UPDATE_KEY = $keyB64

        $op = $otherEc.ExportParameters($false)
        $wrongKeyFile = Join-Path $Root "wrong_key.rs"
        & $writeKey $wrongKeyFile (& $pad32 $op.Q.X) (& $pad32 $op.Q.Y)
        Fails "інший ключ" "Verification" { & $signScript -ManifestPath "$files\latest.json" -ExePath "$files\e.exe" -KeyFile $wrongKeyFile }

        $emptyKeyFile = Join-Path $Root "empty_key.rs"
        [System.IO.File]::WriteAllText($emptyKeyFile, "pub const UPDATE_PUBLIC_KEY: &[u8] = &[];`n", $Utf8NoBom)
        Fails "порожній ключ" "64 bytes" { & $signScript -ManifestPath "$files\latest.json" -ExePath "$files\e.exe" -KeyFile $emptyKeyFile }

        [System.IO.File]::WriteAllText("$files\e.exe", "Program")
        Fails "підмінений exe перед підписом" "SHA-256" { & $signScript -ManifestPath "$files\latest.json" -ExePath "$files\e.exe" -KeyFile $keyFile }

        $env:ECHO_UPDATE_KEY = ""
        Fails "без ECHO_UPDATE_KEY" "ECHO_UPDATE_KEY" { & $signScript -ManifestPath "$files\latest.json" -ExePath "$files\e.exe" -KeyFile $keyFile }
    } finally {
        $ec.Dispose()
        $otherEc.Dispose()
    }

    # --- Paths of the build PC ---
    $bin = Join-Path $Root "paths.bin"
    $utf8 = [System.Text.Encoding]::UTF8
    $utf16 = [System.Text.Encoding]::Unicode
    function Paths($Bytes) {
        [System.IO.File]::WriteAllBytes($bin, [byte[]](@(0, 200, 1) + $Bytes))
        Assert-NoBuildPaths $bin @("C:\Users\Тест Ім'я\.cargo", "D:\my src\repo") "C:\Users\Тест Ім'я" @("Тест Ім'я", "jdoe")
    }
    foreach ($bad in "D:\my src\repo\a.rs", "d:/MY SRC/repo/a.rs", "E:\Users\JDoe\x", "/users/jdoe/x", "C:\Users\Тест Ім'я\x", "c:\users\тест ім'я\x") {
        Fails "UTF-8 $bad" "шлях цього ПК" { Paths $utf8.GetBytes($bad) }
        Fails "UTF-16 $bad" "шлях цього ПК" { Paths $utf16.GetBytes($bad) }
    }
    foreach ($fine in "C:\Users\you\a", "C:\Users\echo\a", "C:\Users\demo\a", "C:\Users\jdoe2\a", "D:\my src\repo2\a", "jdoe", "cargo\registry\a.rs") {
        Paths $utf8.GetBytes($fine)
        Paths $utf16.GetBytes($fine)
        $Passed++
    }
    Assert-NoBuildPaths $bin @() "C:\Users\demo" @("demo")

    # A program with a crate from outside, as from the registry; both folders have a space.
    $app = Join-Path $Root "an app"
    $dep = Join-Path $Root "cargo home\dep"
    New-Item -ItemType Directory -Path "$app\src", "$app\.cargo", "$dep\src" -Force | Out-Null
    [System.IO.File]::WriteAllText("$dep\Cargo.toml", "[package]`nname = `"dep`"`nversion = `"1.0.0`"`nedition = `"2021`"`n")
    [System.IO.File]::WriteAllText("$dep\src\lib.rs", "pub fn at() -> &'static str { file!() }`n")
    [System.IO.File]::WriteAllText("$app\Cargo.toml", "[package]`nname = `"app`"`nversion = `"1.0.0`"`nedition = `"2021`"`n[dependencies]`ndep = { path = `"../cargo home/dep`" }`n[profile.dev]`ndebug = false`n[workspace]`n")
    [System.IO.File]::WriteAllText("$app\src\main.rs", "#![allow(unexpected_cfgs)]`nfn main() { println!(`"{} {}`", dep::at(), cfg!(kept)); }`n")
    $folders = [ordered]@{ cargo = "$Root\cargo home"; echo = $app }
    $vars = "CARGO_TARGET_DIR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS"
    $saved = $vars | ForEach-Object { [Environment]::GetEnvironmentVariable($_) }
    $vars | ForEach-Object { [Environment]::SetEnvironmentVariable($_, $null) }
    Push-Location $app
    try {
        # What the program says after a build with these flags in the environment and the config.
        function Built($Config) {
            [System.IO.File]::WriteAllText("$app\.cargo\config.toml", $Config)
            Invoke-CargoWithoutPaths $folders @("build", "--quiet", "--offline")
            if ($LASTEXITCODE -ne 0) { throw "cargo build" }
            return & "$app\target\debug\app.exe"
        }
        $flags = "rustflags = [`"--cfg`", `"kept`"]"
        $clean = "cargo\dep\src\lib.rs"
        cargo build --quiet --offline
        Fails "звичайна збірка" "шлях цього ПК" { Assert-NoBuildPaths "$app\target\debug\app.exe" $folders.Values "C:\Users\demo" @() }
        Check "без прапорців" ((Built "") -eq "$clean false")
        Assert-NoBuildPaths "$app\target\debug\app.exe" $folders.Values "C:\Users\demo" @()
        Check "прапорці з [build]" ((Built "[build]`n$flags") -eq "$clean true")
        Check "прапорці з [target]" ((Built "[target.'cfg(windows)']`n$flags") -eq "$clean true")
        $env:RUSTFLAGS = "--cfg kept"
        Check "прапорці з RUSTFLAGS" ((Built "") -eq "$clean true")
        Check "змінні повернуто" ($env:RUSTFLAGS -eq "--cfg kept" -and -not $env:CARGO_ENCODED_RUSTFLAGS -and -not $env:RUSTC_BOOTSTRAP)
        $env:RUSTFLAGS = $null
        $env:CARGO_ENCODED_RUSTFLAGS = "--cfg" + [char]0x1F + "kept"
        Check "прапорці з CARGO_ENCODED_RUSTFLAGS" ((Built "") -eq "$clean true")
        Check "змінну повернуто" ($env:CARGO_ENCODED_RUSTFLAGS.Length -eq 10)
    } finally {
        Pop-Location
        for ($i = 0; $i -lt $vars.Count; $i++) { [Environment]::SetEnvironmentVariable($vars[$i], $saved[$i]) }
    }

    # --- NOTES through make ---
    if (Get-Command make -ErrorAction SilentlyContinue) {
        $lib = Join-Path $PSScriptRoot "release_lib.ps1"
        Write-Text "scripts\notes.ps1" ". '$lib'`n[System.IO.File]::WriteAllText('$Root\notes.txt', [string](Get-MakeArgument 'NOTES'), `$Utf8NoBom)"
        Write-Text "notes.mk" "all:`n`tpowershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/notes.ps1`n"
        $wanted = 'Перевірка: її, ґанок і "лапки"'
        make --silent -C $Work -f notes.mk ('NOTES=' + $wanted.Replace('"', '\"'))
        Check "NOTES українською через make" ([System.IO.File]::ReadAllText("$Root\notes.txt") -eq $wanted)
        Remove-Item "$Work\scripts\notes.ps1", "$Work\notes.mk"
    } else {
        Write-Host "Пропущено: немає make" -ForegroundColor Yellow
    }

    # --- The tag ---
    Copy-Item (Join-Path $PSScriptRoot "publish_release.ps1"), (Join-Path $PSScriptRoot "release_lib.ps1") "$Work\scripts"
    Write-Text "Cargo.toml" "[workspace]`nresolver = `"2`"`nmembers = [`"crates/*`"]`n`n[workspace.package]`nversion = `"1.1.0`"`n"
    Write-Text "crates\echo-app\Cargo.toml" "[package]`nname = `"echo-app`"`nversion.workspace = true`nedition = `"2021`"`n"
    Write-Text "crates\echo-app\src\main.rs" "fn main() {}`n"
    git.exe init --quiet --bare $Hub
    [void](Git init --quiet --initial-branch=main)
    [void](Git config core.autocrlf false)
    [void](Git config user.name t)
    [void](Git config user.email t@example.com)
    [void](Git config tag.gpgSign false)
    [void](Git remote add origin https://github.com/UncleTioma/echo-aide.git)
    # git goes to the folder instead of GitHub; the script still sees the address above.
    [void](Git config "url.file:///$($Hub.Replace('\', '/')).insteadOf" https://github.com/UncleTioma/echo-aide.git)

    $r = Publish "" -To bump -Version 1.2.0
    Check "bump: $($r.Text)" ($r.Ok -and [System.IO.File]::ReadAllText("$Work\Cargo.toml") -match 'version = "1\.2\.0"')
    $r = Publish "1.2.0" -To github
    Check "незакомічене: $($r.Text)" (-not $r.Ok -and $r.Text -match "RELEASE_NOTES")
    [void](Git add -A)
    [void](Git commit --quiet -m one)
    [void](Git push --quiet origin main)
    [void](Git commit --quiet --allow-empty -m two)
    $r = Publish "1.2.0" -To github
    Check "коміт не надіслано: $($r.Text)" (-not $r.Ok -and $r.Text -match "git push")
    [void](Git push --quiet origin main)
    $r = Publish "1.2" -To github -Yes
    Check "введено не ту версію: $($r.Text)" (-not $r.Ok -and -not (Git ls-remote --tags origin) -and -not (Git tag))
    $r = Publish "1.2.0" -To github
    Check "тег надіслано: $($r.Text)" ($r.Ok -and "$(Git ls-remote --tags origin)" -match "refs/tags/v1\.2\.0")
    $r = Publish "1.2.0" -To github
    Check "тег зайнятий: $($r.Text)" (-not $r.Ok)
    [void](Git push --quiet origin "v1.2.0:refs/tags/v1.10.0" ":refs/tags/v1.2.0")
    [void](Git tag -d v1.2.0)
    $r = Publish "1.2.0" -To github
    Check "є новіша версія: $($r.Text)" (-not $r.Ok -and $r.Text -match "1\.10\.0")
    $r = Publish "" -To dry -Tag v1.2.1
    Check "чужий тег: $($r.Text)" (-not $r.Ok -and $r.Text -match "v1\.2\.0")
    [void](Git config remote.origin.url https://github.com/someone/echo-aide.git)
    $r = Publish "1.2.0" -To github
    Check "чужий репозиторій: $($r.Text)" (-not $r.Ok -and $r.Text -match "someone")

    Write-Host "Скрипти релізу: $Passed перевірок пройдено" -ForegroundColor Green
} catch {
    Write-Host "$_" -ForegroundColor Red
    exit 1
} finally {
    $env:ECHO_UPDATE_KEY = $SavedUpdateKey
    Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
}
exit 0
