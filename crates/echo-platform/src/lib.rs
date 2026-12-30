//! echo-platform: Win32/WinRT services. Draws nothing.

#[cfg(windows)]
pub mod adopt;
#[cfg(windows)]
pub mod appbar;
pub mod bar_metrics;
#[cfg(windows)]
pub mod browse_dialog;
#[cfg(windows)]
pub mod claude_status;
#[cfg(windows)]
pub mod clip;
pub mod console;
pub mod crash;
#[cfg(windows)]
pub mod credentials;
#[cfg(windows)]
pub mod dirwatch;
#[cfg(windows)]
pub mod drop_target;
#[cfg(windows)]
pub mod exec;
pub mod first_install;
pub mod focus;
pub mod save_dialog;
pub mod icons;
#[cfg(windows)]
pub mod install;
pub mod instance;
#[cfg(windows)]
pub mod job;
pub mod log;
#[cfg(windows)]
pub mod modifiers;
#[cfg(windows)]
pub mod monitors;
pub mod msgwin;
pub mod quiet;
#[cfg(windows)]
pub mod notify;
#[cfg(windows)]
pub mod overlay;
#[cfg(windows)]
pub mod quick;
pub mod scan;
pub mod taskbar;
pub mod timefmt;
#[cfg(windows)]
pub mod uiloop;
pub mod update;
pub mod windows;

#[cfg(windows)]
pub mod keys;
#[cfg(windows)]
pub mod volume_keys;
#[cfg(windows)]
pub mod launcher;
#[cfg(windows)]
pub mod screen;
#[cfg(windows)]
pub mod system_look;
pub mod system_widgets;
#[cfg(windows)]
pub mod signature;
pub mod uia;
pub mod tray;
pub mod thumbs;
#[cfg(windows)]
pub mod tray_icon;
#[cfg(windows)]
pub mod jumplist;
pub mod callwatch;
#[cfg(windows)]
pub mod background;
#[cfg(windows)]
pub mod bar_buttons;
#[cfg(windows)]
pub mod hardware;
pub mod media;
#[cfg(windows)]
pub mod proxy;
#[cfg(windows)]
pub mod net_facts;
pub mod recycle_bin;
pub mod workstation;
