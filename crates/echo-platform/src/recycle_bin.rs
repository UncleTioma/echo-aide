//! Recycle Bin access. The old bar only opens the bin; it never empties it.
use echo_core::bar_tools::RecycleState;
use windows::{
    core::{Result, PCWSTR},
    Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO},
};

pub trait RecycleBin {
    fn query(&mut self) -> Result<RecycleState>;
    fn open(&mut self) -> Result<()>;
}

pub struct WindowsRecycleBin;
impl RecycleBin for WindowsRecycleBin {
    fn query(&mut self) -> Result<RecycleState> {
        let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        // SAFETY: null root queries all drives; info is initialized and writable.
        unsafe {
            SHQueryRecycleBinW(PCWSTR::null(), &mut info)?;
        }
        Ok(RecycleState { items: info.i64NumItems.max(0) as u64, bytes: info.i64Size.max(0) as u64, available: true })
    }
    fn open(&mut self) -> Result<()> {
        crate::launcher::open("explorer.exe", "shell:RecycleBinFolder", None, false)
    }
}
