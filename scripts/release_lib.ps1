# Parts of publish_release.ps1 that need no build, network or server; test_release.ps1 tests them.
# Windows PowerShell 5.1 reads this file as UTF-8 only because of its BOM.

$Utf8NoBom = New-Object System.Text.UTF8Encoding $false

# The section "## [0.51.0] - 2026-12-29" of a notes file as its date and text, or $null.
function Get-ChangelogSection($Path, $Ver) {
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    $content = [System.IO.File]::ReadAllText($Path)
    $pattern = "(?s)##\s*\[v?" + [regex]::Escape($Ver) + "\]([^\n]*)\n(.*?)(?=\n##\s*\[|\Z)"
    if ($content -notmatch $pattern) { return $null }
    $title = $matches[1]
    $text = $matches[2].Trim()
    if (-not $text) { return $null }
    $date = if ($title -match '\d{4}-\d{2}-\d{2}') { $matches[0] } else { "" }
    return [pscustomobject]@{ Date = $date; Text = $text }
}

# True if a code page without these letters has replaced words by question marks.
function Test-LostLetters($Text) {
    return $Text -match '(^|[\s"(«„*-])\?{2,}' -or $Text.Contains([string][char]0xFFFD)
}

function Assert-NotesReadable($Text, $Language) {
    if (Test-LostLetters $Text) {
        throw "Замість літер в описі ($Language) знаки питання: '$Text'. Покладіть текст у файл UTF-8 і передайте NOTES_FILE=шлях."
    }
}

# The notes in both languages: one given text for both, or the sections of the files.
function Get-ReleaseNotes($Dir, $Ver, $Text) {
    if (-not [string]::IsNullOrWhiteSpace($Text)) {
        Assert-NotesReadable $Text "NOTES"
        $now = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ", [cultureinfo]::InvariantCulture)
        return [pscustomobject]@{ En = $Text; Uk = $Text; Date = $now }
    }
    $found = @{}
    foreach ($lang in "", ".uk") {
        $files = "RELEASE_NOTES$lang.md", "CHANGELOG$lang.md"
        foreach ($file in $files) {
            if (-not $found[$lang]) { $found[$lang] = Get-ChangelogSection (Join-Path $Dir $file) $Ver }
        }
        if (-not $found[$lang]) {
            throw "Немає опису версії $Ver. Додайте розділ '## [$Ver] - рік-місяць-день' у $($files -join ' або ')."
        }
        Assert-NotesReadable $found[$lang].Text $files[0]
    }
    if ($found[".uk"].Text -notmatch '[а-яіїєґ]') { throw "Опис версії $Ver у RELEASE_NOTES.uk.md не українською" }
    # Not the time of the build: a draft may wait for days until it is published.
    if (-not $found[""].Date) { throw "У заголовку '## [$Ver]' (RELEASE_NOTES.md) немає дати рік-місяць-день" }
    return [pscustomobject]@{ En = $found[""].Text; Uk = $found[".uk"].Text; Date = $found[""].Date + "T12:00:00Z" }
}

# Name=value from the command line of the make that runs us, with every letter. make itself is an ANSI
# program: what it hands on, as an argument or in the environment, has "?" for letters outside the
# code page of Windows (1252 here, which has no Cyrillic).
function Get-MakeArgument($Name) {
    if (-not ("EchoPublish.Args" -as [type])) {
        Add-Type -Namespace EchoPublish -Name Args -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CommandLineToArgvW(string line, out int count);
[DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr memory);
public static string[] Split(string line) {
    int count;
    IntPtr list = CommandLineToArgvW(line, out count);
    if (list == IntPtr.Zero) return new string[0];
    try {
        string[] all = new string[count];
        for (int i = 0; i < count; i++) all[i] = Marshal.PtrToStringUni(Marshal.ReadIntPtr(list, i * IntPtr.Size));
        return all;
    } finally { LocalFree(list); }
}
'@
    }
    $value = $null
    $child = Get-CimInstance Win32_Process -Filter "ProcessId=$PID"
    for ($i = 0; $i -lt 20 -and $child; $i++) {
        $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($child.ParentProcessId)"
        # The number of a parent that is gone may belong to a newer program.
        if (-not $parent -or $parent.CreationDate -gt $child.CreationDate) { break }
        if ($parent.Name -match 'make\.exe$' -and $parent.CommandLine) {
            foreach ($arg in [EchoPublish.Args]::Split($parent.CommandLine)) {
                # The outermost make is the one the user typed.
                if ($arg.StartsWith("$Name=", [StringComparison]::Ordinal)) { $value = $arg.Substring($Name.Length + 1) }
            }
        }
        $child = $parent
    }
    return $value
}

function Get-FileSha256($Path) { return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLower() }

# The manifest every installed Echo reads (crates/echo-core/src/update/types.rs) and SHA256SUMS.
function Write-ReleaseFiles($Dir, $ManifestName, $ExeName, $Ver, $Url, $Notes) {
    $exe = Join-Path $Dir $ExeName
    $sha = Get-FileSha256 $exe
    $manifest = [ordered]@{
        version      = $Ver
        release_date = $Notes.Date
        url          = $Url
        sha256       = $sha
        size_bytes   = (Get-Item -LiteralPath $exe).Length
        min_version  = "0.11.0"
        notes        = "Echo Aide v$Ver Update`n`n$($Notes.En)"
        notes_en     = "Echo Aide v$Ver Update`n`n$($Notes.En)"
        notes_uk     = "Оновлення Echo Aide v$Ver`n`n$($Notes.Uk)"
        mandatory    = $false
    }
    $path = Join-Path $Dir $ManifestName
    [System.IO.File]::WriteAllText($path, ($manifest | ConvertTo-Json -Depth 5), $Utf8NoBom)
    $sums = "$sha  $ExeName`n$(Get-FileSha256 $path)  $ManifestName`n"
    [System.IO.File]::WriteAllText((Join-Path $Dir "SHA256SUMS"), $sums, $Utf8NoBom)
    # The text of the release page.
    [System.IO.File]::WriteAllText((Join-Path $Dir "notes.md"), $Notes.En + "`n", $Utf8NoBom)
    return $sha
}

# Fails unless the manifest, the exe and SHA256SUMS in $Dir belong together and to this version.
function Assert-ReleaseFiles($Dir, $ManifestName, $ExeName, $Ver, $Url) {
    $sums = @{}
    foreach ($line in [System.IO.File]::ReadAllLines((Join-Path $Dir "SHA256SUMS"))) {
        if ($line -match '^([0-9a-f]{64})  (\S+)$') { $sums[$matches[2]] = $matches[1] }
    }
    foreach ($name in $ExeName, $ManifestName) {
        if ($sums[$name] -ne (Get-FileSha256 (Join-Path $Dir $name))) { throw "SHA-256 файлу $name не збігається з SHA256SUMS" }
    }
    $m = [System.IO.File]::ReadAllText((Join-Path $Dir $ManifestName)) | ConvertFrom-Json
    if ($m.version -ne $Ver) { throw "$ManifestName описує версію '$($m.version)', а не $Ver" }
    if ($m.url -ne $Url) { throw "$ManifestName веде на '$($m.url)', а має на '$Url'" }
    if ($m.sha256 -ne $sums[$ExeName]) { throw "SHA-256 у $ManifestName не від файлу $ExeName" }
    if ($m.size_bytes -ne (Get-Item -LiteralPath (Join-Path $Dir $ExeName)).Length) { throw "Розмір у $ManifestName не від файлу $ExeName" }
}

# --- No folders of the build PC in the exe ---

# Folders whose paths rustc writes into a program (for panic messages), by the name to show instead.
function Get-BuildFolders($Root) {
    $userHome = [Environment]::GetFolderPath("UserProfile")
    $cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $userHome ".cargo" }
    $rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $userHome ".rustup" }
    $sysroot = "$(rustc --print sysroot)".Trim()
    if ($LASTEXITCODE -ne 0 -or -not $sysroot) { throw "rustc --print sysroot не спрацював" }
    return [ordered]@{ cargo = $cargo; rustup = $rustup; rust = $sysroot; echo = $Root }
}

# The rustflags of the config files, or $null: { Build = flags of [build]; Target = whether a [target] has some }.
function Get-ConfigRustflags {
    $places = @()
    for ($dir = (Get-Location).ProviderPath; $dir; $dir = Split-Path $dir) { $places += Join-Path $dir ".cargo" }
    $places += if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path ([Environment]::GetFolderPath("UserProfile")) ".cargo" }
    $files = $places | ForEach-Object { Join-Path $_ "config"; Join-Path $_ "config.toml" } | Where-Object { Test-Path -LiteralPath $_ }
    if (-not ($files | Where-Object { [System.IO.File]::ReadAllText($_) -match 'rustflags|include' })) { return $null }
    # Only cargo itself knows how the files add up, and it tells only when unstable options are allowed.
    $before = $env:RUSTC_BOOTSTRAP
    try {
        $env:RUSTC_BOOTSTRAP = "1"
        $json = cargo -Z unstable-options config get --format json-value
        if ($LASTEXITCODE -ne 0) { throw "Не вдалося прочитати rustflags з налаштувань cargo. Задайте їх змінною RUSTFLAGS." }
    } finally { $env:RUSTC_BOOTSTRAP = $before }
    $config = ($json -join "`n") | ConvertFrom-Json
    $build = $config.build.rustflags
    if ($build -is [string]) { $build = $build -split ' +' }
    $target = $false
    if ($config.target) {
        $target = @($config.target.PSObject.Properties | Where-Object { $null -ne $_.Value.rustflags }).Count -gt 0
    }
    return [pscustomobject]@{ Build = @($build | Where-Object { $_ }); Target = $target }
}

# "cargo @Arguments" with the folders replaced by their names, on top of the flags in effect. Cargo takes
# flags from one source only: the environment, else [target], else [build]. So ours join that one.
function Invoke-CargoWithoutPaths($Folders, [string[]]$Arguments) {
    # Of several that match, rustc takes the last: the deepest folder.
    $remap = @($Folders.GetEnumerator() | Sort-Object { $_.Value.Length } | ForEach-Object { "--remap-path-prefix=$($_.Value.TrimEnd('\', '/'))=$($_.Key)" })
    $encoded = [Environment]::GetEnvironmentVariable("CARGO_ENCODED_RUSTFLAGS")
    $plain = [Environment]::GetEnvironmentVariable("RUSTFLAGS")
    $separator = [string][char]0x1F
    if ($encoded -or $plain) {
        $flags = if ($encoded) { $encoded -split $separator } else { $plain -split ' +' | Where-Object { $_ } }
        try {
            $env:CARGO_ENCODED_RUSTFLAGS = (@($flags) + $remap) -join $separator
            cargo @Arguments | Out-Host
        } finally { $env:CARGO_ENCODED_RUSTFLAGS = $encoded }
        return
    }
    $config = Get-ConfigRustflags
    $flags = @()
    if ($config -and -not $config.Target) { $flags += $config.Build }
    if ($env:CARGO_BUILD_RUSTFLAGS -and -not ($config -and $config.Target)) { $flags += $env:CARGO_BUILD_RUSTFLAGS -split ' +' | Where-Object { $_ } }
    $list = @($flags + $remap | ForEach-Object { '"' + $_.Replace('\', '\\').Replace('"', '\"') + '"' }) -join ", "
    $file = Join-Path ([System.IO.Path]::GetTempPath()) "echo-rustflags-$PID.toml"
    try {
        [System.IO.File]::WriteAllText($file, "[target.'cfg(windows)']`nrustflags = [$list]`n", $Utf8NoBom)
        cargo --config $file @Arguments | Out-Host
    } finally { Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue }
}

# Fails if the file has a path of this PC in it, as UTF-8 or UTF-16, in any case and with either slash.
function Assert-NoBuildPaths($Path, [string[]]$Folders, [string]$UserProfile, [string[]]$UserNames) {
    # Made-up users in sample data of Echo. A real one with such a name cannot be told apart.
    $samples = "you", "echo", "demo"
    $wanted = @($Folders)
    if ($samples -notcontains (Split-Path $UserProfile -Leaf)) { $wanted += $UserProfile }
    $wanted += $UserNames | Where-Object { $_ -and $samples -notcontains $_ } | ForEach-Object { "\Users\$_" }
    # One character for one byte: searching a string is fast here, a loop over 16 MB is not.
    $latin = [System.Text.Encoding]::GetEncoding(28591)
    $all = $latin.GetString([System.IO.File]::ReadAllBytes($Path)).Replace('/', '\')
    foreach ($folder in $wanted | Where-Object { $_ } | Select-Object -Unique) {
        # With the slash after it, so that a longer name is not taken for this one.
        $text = $folder.Replace('/', '\').TrimEnd('\') + '\'
        # Bytes know the case of Latin letters only, so the others are tried in each.
        foreach ($form in $text, $text.ToLowerInvariant(), $text.ToUpperInvariant() | Select-Object -Unique) {
            foreach ($encoding in [System.Text.Encoding]::UTF8, [System.Text.Encoding]::Unicode) {
                $at = $all.IndexOf($latin.GetString($encoding.GetBytes($form)), [StringComparison]::OrdinalIgnoreCase)
                if ($at -lt 0) { continue }
                $near = $all.Substring($at, [Math]::Min(200, $all.Length - $at)).Replace("`0", "") -replace '[^\x20-\x7e].*', ''
                throw "У програмі є шлях цього ПК: '$near'. Зберіть її без -SkipBuild; якщо не допоможе, приберіть шлях із коду."
            }
        }
    }
}
