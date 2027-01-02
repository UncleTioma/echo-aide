<#
.SYNOPSIS
Signs latest.json with ECDSA P-256 from ECHO_UPDATE_KEY and verifies against key.rs.
#>
[CmdletBinding()]
param (
    [string]$ManifestPath = "latest.json",
    [string]$ExePath = "",
    [string]$KeyFile = ""
)

$ErrorActionPreference = "Stop"
$Utf8NoBom = New-Object System.Text.UTF8Encoding $false

if (-not $KeyFile) {
    $repoRoot = Split-Path $PSScriptRoot -Parent
    $KeyFile = Join-Path (Join-Path (Join-Path (Join-Path (Join-Path $repoRoot "crates") "echo-core") "src") "update") "key.rs"
}
if (-not (Test-Path -LiteralPath $ManifestPath)) {
    throw "Manifest not found: $ManifestPath"
}
if (-not (Test-Path -LiteralPath $KeyFile)) {
    throw "Public key source file not found: $KeyFile"
}

$resolvedManifest = (Resolve-Path -LiteralPath $ManifestPath).ProviderPath
$resolvedKeyFile = (Resolve-Path -LiteralPath $KeyFile).ProviderPath

$rawKey = $env:ECHO_UPDATE_KEY
$cleanKey = if ($null -eq $rawKey) { "" } else { $rawKey.Trim().TrimStart([char]0xFEFF).Trim() }
if ([string]::IsNullOrWhiteSpace($cleanKey)) {
    throw "ECHO_UPDATE_KEY environment variable is missing or empty"
}
try {
    $keyBytes = [Convert]::FromBase64String($cleanKey)
} catch {
    throw "ECHO_UPDATE_KEY is not valid base64"
}

$keySource = [System.IO.File]::ReadAllText($resolvedKeyFile, [System.Text.Encoding]::UTF8)
if ($keySource -notmatch '(?s)UPDATE_PUBLIC_KEY\s*:\s*&\s*\[\s*u8\s*\]\s*=\s*&\s*\[(.*?)\]') {
    throw "Cannot parse UPDATE_PUBLIC_KEY from $resolvedKeyFile"
}
$pubList = New-Object System.Collections.Generic.List[byte]
$body = $matches[1].Trim()
if ($body) {
    foreach ($token in ($body -split '[\s,]+')) {
        if (-not $token) { continue }
        if ($token -match '^0x([0-9a-fA-F]{1,2})$') {
            $pubList.Add([Convert]::ToByte($matches[1], 16))
        } elseif ($token -match '^\d+$') {
            $pubList.Add([byte]$token)
        } else {
            throw "Unexpected token '$token' in UPDATE_PUBLIC_KEY"
        }
    }
}
$pubBytes = $pubList.ToArray()
if ($pubBytes.Length -ne 64) {
    throw "UPDATE_PUBLIC_KEY in $resolvedKeyFile must be 64 bytes (got $($pubBytes.Length))"
}

$manifestText = [System.IO.File]::ReadAllText($resolvedManifest, [System.Text.Encoding]::UTF8)
$manifest = $manifestText | ConvertFrom-Json
if (-not $manifest) {
    throw "Failed to parse JSON in $resolvedManifest"
}
if ([string]::IsNullOrWhiteSpace([string]$manifest.version)) {
    throw "Manifest is missing 'version'"
}
$sha = ([string]$manifest.sha256).Trim()
if ($sha -notmatch '^[0-9a-fA-F]{64}$') {
    throw "Manifest has invalid 'sha256': '$sha'"
}
$shaLower = $sha.ToLowerInvariant()
if ($null -eq $manifest.size_bytes -or [int64]$manifest.size_bytes -le 0) {
    throw "Manifest must have positive 'size_bytes'"
}
$sizeBytes = [int64]$manifest.size_bytes

if (-not $ExePath) {
    if ([string]::IsNullOrWhiteSpace([string]$manifest.url)) {
        throw "Manifest is missing 'url' and -ExePath was not provided"
    }
    $uri = [uri]$manifest.url
    $parts = $uri.AbsolutePath -split '/'
    $exeName = $parts[$parts.Length - 1]
    $ExePath = Join-Path (Split-Path $resolvedManifest -Parent) $exeName
}
if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "Executable not found: $ExePath"
}
$resolvedExe = (Resolve-Path -LiteralPath $ExePath).ProviderPath
$actualSize = (Get-Item -LiteralPath $resolvedExe).Length
if ($actualSize -ne $sizeBytes) {
    throw "Size mismatch for ${resolvedExe}: expected $sizeBytes bytes, got $actualSize"
}
$actualSha = (Get-FileHash -LiteralPath $resolvedExe -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualSha -ne $shaLower) {
    throw "SHA-256 mismatch for ${resolvedExe}: expected $shaLower, got $actualSha"
}

$message = "echo-aide update v1`n$($manifest.version)`n$shaLower`n$sizeBytes`n"
$messageBytes = $Utf8NoBom.GetBytes($message)

$pubX = New-Object byte[] 32
$pubY = New-Object byte[] 32
[Array]::Copy($pubBytes, 0, $pubX, 0, 32)
[Array]::Copy($pubBytes, 32, $pubY, 0, 32)

$privX = New-Object byte[] 32
$privY = New-Object byte[] 32
$privD = New-Object byte[] 32
if ($keyBytes.Length -eq 96) {
    [Array]::Copy($keyBytes, 0, $privX, 0, 32)
    [Array]::Copy($keyBytes, 32, $privY, 0, 32)
    [Array]::Copy($keyBytes, 64, $privD, 0, 32)
} elseif ($keyBytes.Length -eq 32) {
    [Array]::Copy($pubX, 0, $privX, 0, 32)
    [Array]::Copy($pubY, 0, $privY, 0, 32)
    [Array]::Copy($keyBytes, 0, $privD, 0, 32)
} else {
    throw "ECHO_UPDATE_KEY must decode to 96 bytes (X||Y||D) or 32 bytes (D), got $($keyBytes.Length)"
}

$privEc = $null
$pubEc = $null
try {
    $privPoint = New-Object System.Security.Cryptography.ECPoint
    $privPoint.X = $privX
    $privPoint.Y = $privY
    $privParams = New-Object System.Security.Cryptography.ECParameters
    $privParams.Curve = [System.Security.Cryptography.ECCurve+NamedCurves]::nistP256
    $privParams.Q = $privPoint
    $privParams.D = $privD
    $privEc = [System.Security.Cryptography.ECDsa]::Create($privParams)

    $sig = $privEc.SignData($messageBytes, [System.Security.Cryptography.HashAlgorithmName]::SHA256)
    if ($sig.Length -ne 64) {
        throw "Unexpected signature length: $($sig.Length)"
    }

    $pubPoint = New-Object System.Security.Cryptography.ECPoint
    $pubPoint.X = $pubX
    $pubPoint.Y = $pubY
    $pubParams = New-Object System.Security.Cryptography.ECParameters
    $pubParams.Curve = [System.Security.Cryptography.ECCurve+NamedCurves]::nistP256
    $pubParams.Q = $pubPoint
    $pubEc = [System.Security.Cryptography.ECDsa]::Create($pubParams)

    if (-not $pubEc.VerifyData($messageBytes, $sig, [System.Security.Cryptography.HashAlgorithmName]::SHA256)) {
        throw "Signature verification against $resolvedKeyFile failed"
    }

    $sigB64 = [Convert]::ToBase64String($sig)
    $manifest | Add-Member -MemberType NoteProperty -Name "signature" -Value $sigB64 -Force
    $json = ($manifest | ConvertTo-Json -Depth 10) + "`n"
    [System.IO.File]::WriteAllText($resolvedManifest, $json, $Utf8NoBom)
} finally {
    if ($privEc) { $privEc.Dispose() }
    if ($pubEc) { $pubEc.Dispose() }
    if ($keyBytes) { [Array]::Clear($keyBytes, 0, $keyBytes.Length) }
    [Array]::Clear($privD, 0, $privD.Length)
}
