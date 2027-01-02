mod browser;
pub mod catalog;
pub mod parse;
pub mod runner;
pub mod surface;

#[cfg(test)]
mod tests;

pub use browser::normalize_browser_target;
pub use catalog::{
    aliases_by_slug, builtin_names, canonical_builtin, canonicalize_command, complete, default_catalog, full_catalog,
    named_app, names_app, resolve_app, suggest, AppItem, CatalogExtras, Category, ProjectItem, SlashCommand,
    SlashSuggestion, WorkflowItem,
};
pub use parse::{
    args_after, parse_crypto_slash, parse_currency_slash, parse_input, parse_line, parse_pass_length,
    parse_quota_provider, parse_record_action, parse_stopwatch_op, parse_weather_args, parse_windows_theme_mode,
    CryptoQuery, CurrencyQuery, ParsedCommand, QuotaProvider, RecordAction, StopwatchOp, WeatherQuery,
    WindowsThemeMode,
};
pub use runner::{run, Action, CalcResult, RunContext, ScreenMode, SlashError};
pub use surface::{
    builtin_commands, ip_calc_report, is_confirmation_gated, needs_args, route_action, Surface, SurfaceRoute,
};
