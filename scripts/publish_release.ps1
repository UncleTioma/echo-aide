<#
.SYNOPSIS
Builds a release of Echo and sends it on its way. See docs/release.md.

.DESCRIPTION
-To dry      builds the exe, latest.json, SHA256SUMS and notes.md, uploads nothing. The release
             workflow on GitHub does the same with -Tag.
-To bump     writes -Version into Cargo.toml and Cargo.lock, nothing else.
-To github   creates and pushes the tag v<version>; the workflow builds and makes a draft release.
-To test     builds here and puts the result into the prerelease "test" on GitHub.

.EXAMPLE
scripts/publish_release.ps1 -To dry
scripts/publish_release.ps1 -To test -Version 0.51.1 -Notes "Test"
#>
[CmdletBinding()]
param (
    [ValidateSet("dry", "bump", "github", "test")]
    [string]$To = "dry",
    # Empty: the version in Cargo.toml. "dry", "test" and "bump" write another one there first.
    [string]$Version = "",
    # One text for both languages instead of the files.
    [string]$Notes = "",
    # The same text in a UTF-8 file.
    [string]$NotesFile = "",
    # Set by the Makefile: the text is in the NOTES=... of its command line.
    [switch]$NotesFromMake,
    # Where RELEASE_NOTES.md and the rest are; the repository by default.
    [string]$NotesDir = "",
    [string]$Repo = "UncleTioma/echo-aide",
    [string]$Remote = "origin",
    [string]$Branch = "main",
    # The pushed tag; it must be the one of the version in Cargo.toml.
    [string]$Tag = "",
    [switch]$SkipBuild,
    [switch]$AllowDirty,
    # No question before the upload; "github" asks all the same.
    [switch]$Yes
)

$ErrorActionPreference = "Stop"
trap {
    Write-Host "`nПОМИЛКА: $_" -ForegroundColor Red
    exit 1
}

# The notes, cargo and gh speak UTF-8; there may be no console to set.
try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch { }

. (Join-Path $PSScriptRoot "release_lib.ps1")
$RootPath = (Get-Item $PSScriptRoot).Parent.FullName
Set-Location $RootPath
if (-not $NotesDir) { $NotesDir = $RootPath }
if ($Repo -notmatch '^[\w.-]+/[\w.-]+$') { throw "Недопустима назва репозиторію '$Repo'" }

if ($Version) {
    $Version = $Version.Trim().TrimStart('v', 'V')
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Версія має бути як 0.51.1, а не '$Version'" }
}

function Get-CargoMeta {
    $json = cargo metadata --no-deps --format-version 1 --offline
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata не спрацював" }
    return ($json -join "`n") | ConvertFrom-Json
}

function Set-WorkspaceVersion($New) {
    $path = Join-Path $RootPath "Cargo.toml"
    $text = [System.IO.File]::ReadAllText($path)
    $pattern = New-Object regex '(?s)(\[workspace\.package\][^\[]*?\nversion\s*=\s*")[^"]*(")'
    if (-not $pattern.IsMatch($text)) { throw "У Cargo.toml немає версії в [workspace.package]" }
    $text = $pattern.Replace($text, ('${1}' + $New + '${2}'), 1)
    [System.IO.File]::WriteAllText($path, $text, $Utf8NoBom)
    # Cargo.lock names the version of every crate of ours; the others stay as they are.
    cargo update --workspace --offline --quiet
    if ($LASTEXITCODE -ne 0) { throw "Не вдалося оновити Cargo.lock" }
}

function Assert-Clean {
    $changes = @(git status --porcelain)
    if ($LASTEXITCODE -ne 0) { throw "git status не спрацював" }
    if ($changes.Count -eq 0) { return }
    $changes | Select-Object -First 15 | ForEach-Object { Write-Host "  $_" }
    throw "Є незакомічені зміни. Закомітьте їх$(if ($To -ne 'github') { ' або додайте -AllowDirty' })."
}

function Confirm-Version($What) {
    $typed = Read-Host "$What, введіть версію ($Version)"
    if ("$typed".Trim() -ne $Version) { throw "Скасовано. Нічого не змінено." }
}

function Assert-ExeVersion($Path) {
    $answer = (& $Path --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $answer -ne "Echo $Version") {
        throw "Програма відповідає '$answer', а має бути 'Echo $Version'"
    }
}

# --- bump ---

if ($To -eq "bump") {
    if (-not $Version) { throw "Вкажіть версію: make bump VERSION=0.51.1" }
    Set-WorkspaceVersion $Version
    Write-Host "Версія $Version записана в Cargo.toml і Cargo.lock. Закомітьте їх разом з описом версії." -ForegroundColor Green
    exit 0
}

# --- The version and the notes ---

if ($To -eq "github" -or -not $AllowDirty) { Assert-Clean }
$Meta = Get-CargoMeta
$InCargo = ($Meta.packages | Where-Object { $_.name -eq "echo-app" }).version
if ($Version -and $Version -ne $InCargo) {
    if ($To -eq "github" -or $Tag) { throw "У Cargo.toml версія $InCargo, а не $Version. Спершу make bump VERSION=$Version і коміт." }
    Set-WorkspaceVersion $Version
}
if (-not $Version) { $Version = $InCargo }
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Незрозуміла версія в Cargo.toml: '$Version'" }
if ($PSBoundParameters.ContainsKey("Tag") -and $Tag -cne "v$Version") {
    throw "Тег '$Tag' не відповідає версії в Cargo.toml: має бути 'v$Version'"
}

if ($NotesFromMake) {
    $Notes = Get-MakeArgument "NOTES"
    if (-not $Notes) { $Notes = $env:NOTES }
} elseif ($NotesFile) {
    $Notes = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $NotesFile).ProviderPath).Trim()
    if (-not $Notes) { throw "Файл $NotesFile порожній" }
}
if ($Notes -and ($To -eq "github" -or $Tag)) { throw "Опис релізу береться лише з RELEASE_NOTES.md і RELEASE_NOTES.uk.md" }

Write-Host "=== Echo $Version, $To ===" -ForegroundColor Cyan
$Text = Get-ReleaseNotes $NotesDir $Version $Notes
Write-Host "`n--- Опис (EN) ---`n$($Text.En)"
Write-Host "`n--- Опис (UK) ---`n$($Text.Uk)`n"

# --- github: only the tag; the rest happens there ---

if ($To -eq "github") {
    $Tag = "v$Version"
    # Not "git remote get-url": that one shows the address after insteadOf.
    $url = "$(git config --get "remote.$Remote.url")"
    if ($url -notmatch ('github\.com[:/]' + [regex]::Escape($Repo) + '(\.git)?/?$')) {
        throw "Віддалений репозиторій '$Remote' має бути github.com/$Repo, а зараз '$url'"
    }
    git fetch --quiet $Remote $Branch
    if ($LASTEXITCODE -ne 0) { throw "Не вдалося прочитати гілку $Branch з $Remote" }
    git merge-base --is-ancestor HEAD FETCH_HEAD
    if ($LASTEXITCODE -ne 0) { throw "Цього коміту немає в $Remote/$Branch. Спершу git push $Remote $Branch." }
    $lines = @(git ls-remote --tags --refs $Remote)
    if ($LASTEXITCODE -ne 0) { throw "Не вдалося прочитати теги з $Remote" }
    $used = @($lines | ForEach-Object { if ($_ -match 'refs/tags/v(\d+\.\d+\.\d+)$') { [version]$matches[1] } })
    if ($used -contains [version]$Version) { throw "Тег $Tag вже є на GitHub. Візьміть більший номер версії." }
    if (@(git tag --list $Tag).Count -gt 0) { throw "Тег $Tag вже є тут, але не на GitHub. Якщо він зайвий: git tag -d $Tag" }
    $newer = @($used | Where-Object { $_ -gt [version]$Version } | Sort-Object)
    if ($newer.Count -gt 0) { throw "Уже є новіша версія $($newer[-1]). Візьміть більший номер." }

    Write-Host "Репозиторій: github.com/$Repo"
    Write-Host "Коміт:       $(git log -1 --format='%h %s')"
    Write-Host "Тег:         $Tag, дата випуску $($Text.Date.Substring(0, 10))"
    Write-Host "GitHub збере програму і створить чернетку. Користувачі нічого не отримають, доки ви її не опублікуєте."
    Confirm-Version "Щоб створити і надіслати тег"
    git tag -a $Tag -m "Echo $Version"
    if ($LASTEXITCODE -ne 0) { throw "git tag не спрацював" }
    git push $Remote "refs/tags/$Tag"
    if ($LASTEXITCODE -ne 0) {
        git tag -d $Tag | Out-Null
        throw "Тег не надіслано, локальний прибрано"
    }
    Write-Host "`nТег надіслано. Збірка: https://github.com/$Repo/actions" -ForegroundColor Green
    Write-Host "Потім перевірте й опублікуйте чернетку: https://github.com/$Repo/releases"
    exit 0
}

# --- Build and check the exe ---

$Folders = Get-BuildFolders $RootPath
if ($SkipBuild) {
    Write-Host "Без збірки (-SkipBuild)" -ForegroundColor Yellow
} else {
    Write-Host "Збірка..." -ForegroundColor Yellow
    Invoke-CargoWithoutPaths $Folders @("build", "--release", "--locked", "-p", "echo-app")
    if ($LASTEXITCODE -ne 0) { throw "Збірка завершилась з помилкою" }
}
$Built = Join-Path $Meta.target_directory "release\echo-aide.exe"
if (-not (Test-Path $Built)) { throw "Немає файлу $Built" }
Assert-ExeVersion $Built
$UserHome = [Environment]::GetFolderPath("UserProfile")
Assert-NoBuildPaths $Built $Folders.Values $UserHome @([Environment]::UserName, (Split-Path $UserHome -Leaf))
Add-Type -Namespace EchoPublish -Name Icons -MemberDefinition '[DllImport("shell32.dll", CharSet = CharSet.Unicode)] public static extern uint ExtractIconEx(string file, int index, IntPtr[] large, IntPtr[] small, uint count);'
# Shortcuts of installed copies show the icon of this very file.
if ([EchoPublish.Icons]::ExtractIconEx($Built, -1, $null, $null, 0) -eq 0) { throw "У програмі немає іконки" }

# --- The files of the release ---

$Suffix = if ($To -eq "test") { "-test" } else { "" }
$ReleaseTag = if ($To -eq "test") { "test" } else { "v$Version" }
$ManifestName = "latest$Suffix.json"
$ExeName = "echo-aide${Suffix}_v$Version.exe"
$ExeUrl = "https://github.com/$Repo/releases/download/$ReleaseTag/$ExeName"
$OutDir = Join-Path $Meta.target_directory "publish\$(if ($Suffix) { 'test' } else { 'stable' })"
# Nothing of an earlier version may end up in the release.
if (Test-Path $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$ExePath = Join-Path $OutDir $ExeName
Copy-Item $Built $ExePath
$Sha256 = Write-ReleaseFiles $OutDir $ManifestName $ExeName $Version $ExeUrl $Text
Assert-ReleaseFiles $OutDir $ManifestName $ExeName $Version $ExeUrl
Write-Host "Файл: $ExeName ($([math]::Round((Get-Item $ExePath).Length / 1MB, 2)) MB, зібрано $((Get-Item $Built).LastWriteTime))"
Write-Host "SHA256: $Sha256"
Write-Host "Тека: $OutDir"

if ($To -eq "dry") {
    Write-Host "`nГотово. Нічого не завантажено." -ForegroundColor Green
    exit 0
}

# --- test: one prerelease with a constant address; "latest" on GitHub never is a prerelease ---

function Invoke-Gh {
    # Redirected stderr of a program would end the script while errors stop it.
    $ErrorActionPreference = "Continue"
    $out = gh @args 2>$null
    return [pscustomobject]@{ Ok = $LASTEXITCODE -eq 0; Text = ($out -join "`n") }
}

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw "Немає програми gh (GitHub CLI)" }
if (-not (Invoke-Gh repo view $Repo --json name).Ok) { throw "gh не бачить $Repo. Перевірте gh auth status." }
$found = Invoke-Gh release view test --repo $Repo --json isPrerelease,isDraft
$before = "немає"
if ($found.Ok) {
    $state = $found.Text | ConvertFrom-Json
    if (-not $state.isPrerelease -or $state.isDraft) { throw "Реліз 'test' на GitHub має бути опублікованим prerelease" }
    $old = Invoke-Gh release download test --repo $Repo --pattern $ManifestName --output -
    if ($old.Ok) { try { $before = "версія $(($old.Text | ConvertFrom-Json).version)" } catch { $before = "є, але не читається" } }
}
Write-Host "`nЗараз у тестовому каналі: $before"
Write-Host "Буде: версія $Version"
if (-not $Yes) { Confirm-Version "Щоб завантажити в тестовий канал" }
if (-not $found.Ok) {
    gh release create test --repo $Repo --prerelease --latest=false --title "Test channel" --notes "Builds for testing updates. Not for everyday use."
    if ($LASTEXITCODE -ne 0) { throw "Не вдалося створити prerelease 'test'" }
}
# The manifest last: until then the old one stays in force.
foreach ($path in $ExePath, (Join-Path $OutDir $ManifestName)) {
    gh release upload test $path --repo $Repo --clobber
    if ($LASTEXITCODE -ne 0) { throw "gh не завантажив $(Split-Path $path -Leaf)" }
}
Write-Host "`nГотово. Адреса для ECHO_UPDATE_URL:" -ForegroundColor Green
Write-Host "https://github.com/$Repo/releases/download/test/$ManifestName"
if (@(git status --porcelain).Count -gt 0) { Write-Host "Версію в репозиторії змінено. Повернути: git checkout Cargo.toml Cargo.lock" }
exit 0
