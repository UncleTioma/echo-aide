<#
.SYNOPSIS
Generates an ECDSA P-256 update signing key, stores the private key in GitHub Actions secret ECHO_UPDATE_KEY,
and writes the public key into crates/echo-core/src/update/key.rs.
#>
[CmdletBinding()]
param (
    [string]$Repo = "UncleTioma/echo-aide",
    [switch]$Replace,
    [string]$KeyFile = ""
)

$ErrorActionPreference = "Stop"
$Utf8NoBom = New-Object System.Text.UTF8Encoding $false

if (-not $KeyFile) {
    $repoRoot = Split-Path $PSScriptRoot -Parent
    $KeyFile = Join-Path (Join-Path (Join-Path (Join-Path (Join-Path $repoRoot "crates") "echo-core") "src") "update") "key.rs"
}
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
    throw "gh CLI not found"
}

$secretList = & gh secret list --repo $Repo
if ($LASTEXITCODE -ne 0) {
    throw "gh secret list failed for $Repo (check gh auth status)"
}
$exists = @($secretList) | Where-Object { $_ -match '^ECHO_UPDATE_KEY\b' }
if ($exists -and -not $Replace) {
    throw "Secret ECHO_UPDATE_KEY already exists in $Repo. Existing installs will stop updating if replaced. Pass -Replace to overwrite."
}

function Format-Coord32([byte[]]$Bytes, [string]$Label) {
    if ($null -eq $Bytes -or $Bytes.Length -eq 0 -or $Bytes.Length -gt 32) {
        throw "Unexpected $Label length"
    }
    if ($Bytes.Length -eq 32) { return $Bytes }
    $padded = New-Object byte[] 32
    [Array]::Copy($Bytes, 0, $padded, 32 - $Bytes.Length, $Bytes.Length)
    return $padded
}

$ec = $null
$priv = $null
$d = $null
$params = New-Object System.Security.Cryptography.ECParameters
try {
    $ec = [System.Security.Cryptography.ECDsa]::Create([System.Security.Cryptography.ECCurve+NamedCurves]::nistP256)
    $params = $ec.ExportParameters($true)
    $x = Format-Coord32 $params.Q.X "Q.X"
    $y = Format-Coord32 $params.Q.Y "Q.Y"
    $d = Format-Coord32 $params.D "D"

    $priv = New-Object byte[] 96
    [Array]::Copy($x, 0, $priv, 0, 32)
    [Array]::Copy($y, 0, $priv, 32, 32)
    [Array]::Copy($d, 0, $priv, 64, 32)
    $b64 = [Convert]::ToBase64String($priv)

    $prevOut = $OutputEncoding
    $prevIn = $null
    $hasConsoleIn = $false
    try {
        try {
            $prevIn = [Console]::InputEncoding
            [Console]::InputEncoding = $Utf8NoBom
            $hasConsoleIn = $true
        } catch { }
        $OutputEncoding = $Utf8NoBom
        $b64 | & gh secret set ECHO_UPDATE_KEY --repo $Repo
        if ($LASTEXITCODE -ne 0) {
            throw "gh secret set ECHO_UPDATE_KEY failed"
        }
    } finally {
        $OutputEncoding = $prevOut
        if ($hasConsoleIn -and $null -ne $prevIn) {
            try { [Console]::InputEncoding = $prevIn } catch { }
        }
    }

    $pub = New-Object byte[] 64
    [Array]::Copy($x, 0, $pub, 0, 32)
    [Array]::Copy($y, 0, $pub, 32, 32)

    $lines = New-Object System.Collections.Generic.List[string]
    for ($i = 0; $i -lt $pub.Length; $i += 16) {
        $chunk = for ($j = $i; $j -lt [Math]::Min($i + 16, $pub.Length); $j++) {
            "0x{0:x2}" -f $pub[$j]
        }
        $lines.Add("    " + ($chunk -join ", ") + ",")
    }
    $header = '//! Public ECDSA P-256 key (`X || Y`, 64 bytes) for update manifests; written by `scripts/new_update_key.ps1`.'
    $content = "$header`n`npub const UPDATE_PUBLIC_KEY: &[u8] = &[`n" + ($lines -join "`n") + "`n];`n"

    $keyDir = Split-Path $KeyFile -Parent
    if ($keyDir -and -not (Test-Path -LiteralPath $keyDir)) {
        New-Item -ItemType Directory -Path $keyDir -Force | Out-Null
    }
    $resolvedKeyFile = [System.IO.Path]::GetFullPath($KeyFile)
    [System.IO.File]::WriteAllText($resolvedKeyFile, $content, $Utf8NoBom)
    Write-Host "Updated $resolvedKeyFile and stored ECHO_UPDATE_KEY in $Repo" -ForegroundColor Green
} finally {
    if ($ec) { $ec.Dispose() }
    if ($priv) { [Array]::Clear($priv, 0, $priv.Length) }
    if ($d) { [Array]::Clear($d, 0, $d.Length) }
    if ($params.D) { [Array]::Clear($params.D, 0, $params.D.Length) }
}
