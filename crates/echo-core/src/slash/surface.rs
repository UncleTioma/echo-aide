use super::{Action, SlashCommand};
use crate::commands::{Action as ConfigAction, CommandsConfig};
use crate::i18n::{tr, tr_args};
use std::net::Ipv4Addr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Surface {
    Spotlight,
    Pill,
    Chat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SurfaceRoute {
    Widget,
    Launch,
    OpenSettings,
    Record,
    ScreenCapture,
    HandOffChat,
    AskAi,
    Empty,
    Unknown,
}

/// The whitelist in force: the built-in one, with the user's `commands.yaml` once it is read.
pub fn builtin_commands() -> &'static CommandsConfig {
    crate::commands::user::active()
}

pub fn is_confirmation_gated(action: &Action) -> bool {
    matches!(action, Action::Whitelisted(v) if v.requires_confirm)
}

pub fn needs_args(command_line: &str, commands: &[SlashCommand]) -> bool {
    let trimmed = command_line.trim();
    if !trimmed.starts_with('/') || trimmed.contains(char::is_whitespace) {
        return false;
    }
    commands.iter().any(|c| c.name.eq_ignore_ascii_case(trimmed) && c.requires_args)
}

pub fn route_action(action: &Action, surface: Surface) -> SurfaceRoute {
    match action {
        Action::Empty => SurfaceRoute::Empty,
        Action::Unknown { .. } => SurfaceRoute::Unknown,
        Action::AskAi { .. } => SurfaceRoute::AskAi,
        Action::OpenSettings => SurfaceRoute::OpenSettings,
        Action::Record { .. } => SurfaceRoute::Record,
        Action::OpenTerminal
        | Action::Clipboard { .. }
        | Action::OpenBrowser { .. }
        | Action::OpenRecycleBin
        | Action::LaunchApp { .. }
        | Action::LaunchTarget { .. }
        | Action::OpenProject { .. } => SurfaceRoute::Launch,
        Action::ScreenCapture { .. } => match surface {
            Surface::Chat => SurfaceRoute::ScreenCapture,
            Surface::Spotlight | Surface::Pill => SurfaceRoute::HandOffChat,
        },
        Action::Whitelisted(valid) => match &valid.action {
            ConfigAction::Exec { .. } => SurfaceRoute::Widget,
            ConfigAction::Widget { .. } => {
                if !valid.requires_confirm && matches!(valid.name.as_str(), "rdp" | "open_app") {
                    SurfaceRoute::Launch
                } else {
                    SurfaceRoute::Widget
                }
            }
        },
        Action::Calc { .. }
        | Action::Currency { .. }
        | Action::Crypto { .. }
        | Action::Weather { .. }
        | Action::FindFiles { .. }
        | Action::ShowStats
        | Action::SpeedTest { .. }
        | Action::ProjectLauncher
        | Action::Stopwatch { .. }
        | Action::StartTimer(_)
        | Action::ListWorkflows
        | Action::RunWorkflow { .. }
        | Action::SetWindowsTheme { .. }
        | Action::ShowQuota { .. }
        | Action::ShowModel
        | Action::SwitchModel { .. }
        | Action::GeneratePassword { .. }
        | Action::IpCalc { .. }
        | Action::ShowNews { .. }
        | Action::Map { .. }
        | Action::Sudoku => SurfaceRoute::Widget,
    }
}

pub fn ip_calc_report(query: &str) -> Result<String, String> {
    let trimmed = query.trim();
    let (ip_part, prefix) = match trimmed.split_once('/') {
        Some((ip, mask)) => {
            let p: u32 = mask.trim().parse().map_err(|_| {
                tr_args("Invalid subnet prefix: /{mask}", &[("mask", mask.trim())])
            })?;
            if p > 32 {
                return Err(tr_args("Subnet prefix must be 0..32, got /{mask}", &[("mask", mask.trim())]));
            }
            (ip.trim(), p)
        }
        None => {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            match parts.as_slice() {
                [ip, mask_str] => {
                    let mask_ip: Ipv4Addr = mask_str.parse().map_err(|_| {
                        tr_args("Invalid IPv4 address or subnet: {input}", &[("input", trimmed)])
                    })?;
                    let p = netmask_to_prefix(u32::from(mask_ip)).ok_or_else(|| {
                        tr_args("Invalid subnet mask: {mask}", &[("mask", mask_str)])
                    })?;
                    (*ip, p)
                }
                [ip] => (*ip, 24),
                _ => {
                    return Err(tr_args("Invalid IPv4 address or subnet: {input}", &[("input", trimmed)]));
                }
            }
        }
    };

    let addr: Ipv4Addr = ip_part
        .parse()
        .map_err(|_| tr_args("Invalid IPv4 address or subnet: {input}", &[("input", trimmed)]))?;
    let ip_u32 = u32::from(addr);
    let mask_u32: u32 = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    let wildcard_u32 = !mask_u32;
    let network_u32 = ip_u32 & mask_u32;
    let broadcast_u32 = network_u32 | wildcard_u32;

    let (first_u32, last_u32, hosts) = match prefix {
        32 => (network_u32, network_u32, 1u64),
        31 => (network_u32, broadcast_u32, 2u64),
        p => (
            network_u32.saturating_add(1),
            broadcast_u32.saturating_sub(1),
            (1u64 << (32 - p)).saturating_sub(2),
        ),
    };

    let scope = if addr.is_loopback() {
        tr("Loopback")
    } else if addr.is_private() {
        tr("Private (RFC 1918)")
    } else if addr.is_link_local() {
        tr("Link-local")
    } else if addr.is_multicast() {
        tr("Multicast")
    } else {
        tr("Public")
    };

    Ok(format!(
        "{}: {}/{prefix}\n{}: {}\n{}: {}\n{}: {}\n{}: {}\n{}: {} – {}\n{}: {}\n{}: {}",
        tr("CIDR"),
        addr,
        tr("Subnet mask"),
        Ipv4Addr::from(mask_u32),
        tr("Wildcard"),
        Ipv4Addr::from(wildcard_u32),
        tr("Network"),
        Ipv4Addr::from(network_u32),
        tr("Broadcast"),
        Ipv4Addr::from(broadcast_u32),
        tr("Host range"),
        Ipv4Addr::from(first_u32),
        Ipv4Addr::from(last_u32),
        tr("Usable hosts"),
        hosts,
        tr("Scope"),
        scope,
    ))
}

fn netmask_to_prefix(mask: u32) -> Option<u32> {
    let ones = mask.leading_ones();
    let expected = if ones == 0 { 0 } else { u32::MAX << (32 - ones) };
    (mask == expected).then_some(ones)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::timer_parse::LocalClock;
    use crate::commands::{ExecPlan, Validated};
    use crate::slash::{
        run, parse::{CryptoQuery, CurrencyQuery, QuotaProvider, RecordAction, StopwatchOp, WeatherQuery, WindowsThemeMode},
        RunContext, ScreenMode,
    };

    #[test]
    fn widget_actions_route_to_widget_on_all_surfaces() {
        let actions = [
            Action::Calc { expression: "2+2".into(), result: None },
            Action::Currency { query: CurrencyQuery::Rates },
            Action::Crypto { query: CryptoQuery::Rates },
            Action::Weather { query: WeatherQuery::Forecast { city: None } },
            Action::Weather { query: WeatherQuery::SetDefault { city: "Kyiv".into() } },
            Action::FindFiles { query: "notes".into() },
            Action::ShowStats,
            Action::SpeedTest { confirmed: false },
            Action::ProjectLauncher,
            Action::Stopwatch { op: StopwatchOp::Start },
            Action::ListWorkflows,
            Action::RunWorkflow { target: "work".into() },
            Action::SetWindowsTheme { mode: WindowsThemeMode::Toggle },
            Action::ShowQuota { provider: QuotaProvider::All },
            Action::ShowModel,
            Action::SwitchModel { target: "openai".into() },
            Action::GeneratePassword { length: 16 },
            Action::IpCalc { query: "192.168.1.1/24".into() },
            Action::ShowNews { topic: "it".into() },
        ];
        for action in &actions {
            for surface in [Surface::Spotlight, Surface::Pill, Surface::Chat] {
                assert_eq!(route_action(action, surface), SurfaceRoute::Widget, "{action:?} on {surface:?}");
            }
        }
    }

    #[test]
    fn screen_capture_hands_off_from_spotlight_and_pill_only() {
        let cap = Action::ScreenCapture { mode: ScreenMode::Screen };
        assert_eq!(route_action(&cap, Surface::Spotlight), SurfaceRoute::HandOffChat);
        assert_eq!(route_action(&cap, Surface::Pill), SurfaceRoute::HandOffChat);
        assert_eq!(route_action(&cap, Surface::Chat), SurfaceRoute::ScreenCapture);
    }

    #[test]
    fn launch_settings_and_record_actions_route_uniformly() {
        for surface in [Surface::Spotlight, Surface::Pill, Surface::Chat] {
            assert_eq!(route_action(&Action::OpenTerminal, surface), SurfaceRoute::Launch);
            assert_eq!(route_action(&Action::OpenBrowser { url: None }, surface), SurfaceRoute::Launch);
            assert_eq!(route_action(&Action::OpenRecycleBin, surface), SurfaceRoute::Launch);
            assert_eq!(
                route_action(&Action::OpenProject { name: "p".into(), path: "C:\\p".into(), ide: None }, surface),
                SurfaceRoute::Launch
            );
            assert_eq!(route_action(&Action::OpenSettings, surface), SurfaceRoute::OpenSettings);
            assert_eq!(
                route_action(&Action::Record { action: RecordAction::Start, arg: String::new() }, surface),
                SurfaceRoute::Record
            );
        }
    }

    #[test]
    fn whitelist_and_confirmation_rules_are_preserved() {
        let cfg = builtin_commands();
        let ctx = RunContext { config: Some(cfg), clock: LocalClock { unix_ms: 0, ms_of_day: 0 }, ..Default::default() };

        let ping = run("/ping 8.8.8.8", &ctx).unwrap();
        assert!(!is_confirmation_gated(&ping));
        assert_eq!(route_action(&ping, Surface::Spotlight), SurfaceRoute::Widget);
        assert_eq!(route_action(&ping, Surface::Pill), SurfaceRoute::Widget);

        let gated = Action::Whitelisted(Validated {
            name: "custom_exec".into(),
            action: ConfigAction::Exec { plan: ExecPlan { program: "netsh".into(), args: vec![], line_filter: None } },
            preview: "netsh".into(),
            requires_confirm: true,
        });
        assert!(is_confirmation_gated(&gated));
        assert_eq!(route_action(&gated, Surface::Spotlight), SurfaceRoute::Widget);
        assert_eq!(route_action(&gated, Surface::Pill), SurfaceRoute::Widget);

        let rdp = run("/rdp myhost", &ctx).unwrap();
        assert_eq!(route_action(&rdp, Surface::Spotlight), SurfaceRoute::Launch);
        assert_eq!(route_action(&rdp, Surface::Pill), SurfaceRoute::Launch);
    }

    #[test]
    fn needs_args_checks_commands_without_arguments() {
        let catalog = super::super::full_catalog(Some(builtin_commands()), Default::default());
        assert!(needs_args("/timer", &catalog));
        assert!(!needs_args("/timer 5m Tea", &catalog));
        assert!(needs_args("/ping", &catalog));
        assert!(!needs_args("/ping 8.8.8.8", &catalog));
        assert!(!needs_args("/stats", &catalog));
    }

    #[test]
    fn ip_calc_computes_cidr_and_subnet_mask() {
        let out = ip_calc_report("192.168.1.42/24").unwrap();
        assert!(out.contains("192.168.1.42/24"));
        assert!(out.contains("255.255.255.0"));
        assert!(out.contains("192.168.1.0"));
        assert!(out.contains("192.168.1.255"));
        assert!(out.contains("192.168.1.1 – 192.168.1.254"));
        assert!(out.contains("254"));

        let slash32 = ip_calc_report("10.0.0.1/32").unwrap();
        assert!(slash32.contains("10.0.0.1/32"));
        assert!(slash32.contains("10.0.0.1 – 10.0.0.1"));

        let mask_form = ip_calc_report("172.16.5.10 255.255.254.0").unwrap();
        assert!(mask_form.contains("172.16.5.10/23"));

        assert!(ip_calc_report("192.168.1.1/33").is_err());
        assert!(ip_calc_report("not-an-ip").is_err());
    }
}
