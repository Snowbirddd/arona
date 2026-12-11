//! Native file pickers. Desktop uses `rfd`; Android has no synchronous picker, so the stub
//! returns `None` until a SAF (Storage Access Framework) bridge exists.
#[cfg(not(target_os = "android"))]
pub use rfd::FileDialog;

#[cfg(target_os = "android")]
#[derive(Default)]
pub struct FileDialog;

#[cfg(target_os = "android")]
impl FileDialog {
    pub fn new() -> Self {
        Self
    }
    pub fn add_filter(self, _: impl Into<String>, _: &[impl ToString]) -> Self {
        self
    }
    pub fn set_file_name(self, _: impl Into<String>) -> Self {
        self
    }
    pub fn pick_file(self) -> Option<std::path::PathBuf> {
        None
    }
    pub fn pick_folder(self) -> Option<std::path::PathBuf> {
        None
    }
    pub fn save_file(self) -> Option<std::path::PathBuf> {
        None
    }
}
