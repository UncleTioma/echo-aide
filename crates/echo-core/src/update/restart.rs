const REFRESH_TEMPLATE: &str = r#"$ErrorActionPreference = 'Stop'
$target = __TARGET__
$create = __CREATE__
$allUsers = __ALL_USERS__
$ws = New-Object -ComObject WScript.Shell

function Test-EchoTarget($candidate) {
    if ([string]::IsNullOrWhiteSpace($candidate)) { return $false }
    try {
        $path = [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($candidate))
        return [string]::Equals($path, $target, [StringComparison]::OrdinalIgnoreCase)
    } catch { return $false }
}

function Update-EchoLink($path, $allowCreate = $false) {
    try {
        $exists = Test-Path -LiteralPath $path
        if (-not $exists -and -not $allowCreate) { return }
        $link = $ws.CreateShortcut($path)
        if ($exists -and -not (Test-EchoTarget $link.TargetPath)) { return }
        if (-not $exists) {
            $link.TargetPath = $target
            $link.WorkingDirectory = [IO.Path]::GetDirectoryName($target)
            $link.Description = 'Echo Voice Assistant'
        }
        $link.IconLocation = $target + ',0'
        $link.Save()
        [IO.File]::SetLastWriteTimeUtc($path, [DateTime]::UtcNow)
    } catch { Write-Warning ('Cannot refresh shortcut: ' + $path + ': ' + $_) }
}

$desktop = [Environment]::GetFolderPath('Desktop')
$programs = [Environment]::GetFolderPath('Programs')
if ($create) {
    $createDirs = @($desktop, $programs)
    if ($allUsers) {
        $createDirs = @([Environment]::GetFolderPath('CommonDesktopDirectory'), [Environment]::GetFolderPath('CommonPrograms'))
    }
    foreach ($dir in $createDirs) {
        if ($dir -and (Test-Path -LiteralPath $dir)) {
            Update-EchoLink (Join-Path $dir 'Echo Aide.lnk') $true
        }
    }
}
$roots = @($desktop, $programs,
    [Environment]::GetFolderPath('CommonDesktopDirectory'),
    [Environment]::GetFolderPath('CommonPrograms'))
if ($env:USERPROFILE) { $roots += Join-Path $env:USERPROFILE 'Desktop' }
if ($env:APPDATA) {
    $roots += Join-Path $env:APPDATA 'Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar'
}
foreach ($dir in ($roots | Where-Object { $_ } | Select-Object -Unique)) {
    if (Test-Path -LiteralPath $dir) {
        Get-ChildItem -LiteralPath $dir -Filter '*.lnk' -File -Recurse -ErrorAction SilentlyContinue |
            ForEach-Object { Update-EchoLink $_.FullName }
    }
}

if (-not ('EchoShellIcons' -as [type])) { Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class EchoShellIcons {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(uint eventId, uint flags, IntPtr item1, IntPtr item2);
}
'@
}
[EchoShellIcons]::SHChangeNotify(0x08000000, 0x1000, [IntPtr]::Zero, [IntPtr]::Zero)
$refresh = Join-Path $env:WINDIR 'System32\ie4uinit.exe'
if (Test-Path -LiteralPath $refresh) { & $refresh -show }"#;

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn build_restart_script(parent_pid: u32, target_exe: &str, work_dir: &str, args: &[&str]) -> String {
    let escaped_target = target_exe.replace('\'', "''");
    let escaped_work_dir = work_dir.replace('\'', "''");
    let arg_list = if args.is_empty() {
        String::new()
    } else {
        let quoted: Vec<String> = args.iter().map(|a| ps_single_quote(a)).collect();
        format!("-ArgumentList @({})", quoted.join(", "))
    };

    format!(
        "Wait-Process -Id {parent_pid} -Timeout 5 -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 300; Start-Process -FilePath '{escaped_target}' -WorkingDirectory '{escaped_work_dir}' {arg_list}"
    )
}

pub fn icon_refresh_script(target: &str, create: bool, all_users: bool) -> String {
    let create_lit = if create { "$true" } else { "$false" };
    let all_users_lit = if all_users { "$true" } else { "$false" };
    REFRESH_TEMPLATE
        .replace("__TARGET__", &ps_single_quote(target))
        .replace("__CREATE__", create_lit)
        .replace("__ALL_USERS__", all_users_lit)
}

pub fn build_icon_refresh_restart_script(parent_pid: u32, target_exe: &str, refresh_targets: &[&str]) -> String {
    let mut script = format!(
        "Wait-Process -Id {parent_pid} -Timeout 5 -ErrorAction SilentlyContinue\nStart-Sleep -Milliseconds 300\n"
    );
    for target in refresh_targets {
        script.push_str("try { & {\n");
        script.push_str(&icon_refresh_script(target, false, false));
        script.push_str("\n} } catch { Write-Warning $_ }\n");
    }
    let work_dir = std::path::Path::new(target_exe)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    script.push_str(&build_restart_script(parent_pid, target_exe, &work_dir, &[]));
    script
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_restart_script_cases() {
        let script = build_restart_script(
            1234,
            r"C:\Program Files\Echo\echo.exe",
            r"C:\Program Files\Echo",
            &["--arg1", "--arg2"],
        );
        assert!(script.contains("Wait-Process -Id 1234"));
        assert!(script.contains(r"C:\Program Files\Echo\echo.exe"));
        assert!(script.contains("--arg1"));
        assert!(script.contains("--arg2"));

        let no_args = build_restart_script(5678, r"C:\echo.exe", r"C:\", &[]);
        assert!(no_args.contains("Wait-Process -Id 5678"));
        assert!(!no_args.contains("-ArgumentList"));
    }

    #[test]
    fn build_restart_script_escapes_single_quotes() {
        let script = build_restart_script(42, r"C:\Echo's App\EchoAide.exe", r"C:\Echo's App", &["--x='1'"]);
        assert!(script.contains(r"'C:\Echo''s App\EchoAide.exe'"));
        assert!(script.contains(r"'C:\Echo''s App'"));
        assert!(script.contains("'--x=''1'''"));
    }

    #[test]
    fn icon_refresh_restart_script() {
        let target = r"C:\Echo's App\echo.exe";
        let script = build_icon_refresh_restart_script(12345, target, &[target, r"C:\Installed\echo.exe"]);
        let wait = script.find("Wait-Process").unwrap();
        let refresh = script.find("SHChangeNotify").unwrap();
        let restart = script.rfind("Start-Process").unwrap();
        assert!(refresh > wait);
        assert!(restart > refresh);
        assert_eq!(script.matches("$create = $false").count(), 2);
        assert!(script.contains(r"'C:\Echo''s App\echo.exe'"));
    }
}
