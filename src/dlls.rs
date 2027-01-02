//! Has Windows load its own libraries from its own folder only.
//!
//! By default it looks in the folder of the program first. Lyra is a single
//! file that can be run from anywhere, such as Downloads, where any web page
//! can leave a `dwmapi.dll` that would then run as part of Lyra.

/// For the libraries loaded before `main`: the flags Windows finds in the
/// program's load configuration. Microsoft's linker writes it when asked to
/// (`build.rs`); for the others it's here, and they look for it by this name.
#[cfg(all(target_env = "gnu", target_pointer_width = "64"))]
#[unsafe(no_mangle)]
#[used]
#[allow(non_upper_case_globals)]
static _load_config_used: LoadConfig = {
    let mut config = [0; 0x70];
    // its own size, a u32
    config[0] = 0x70;
    // DependentLoadFlags, a u16: LOAD_LIBRARY_SEARCH_SYSTEM32
    config[0x4e] = 0x00;
    config[0x4f] = 0x08;
    LoadConfig(config)
};

/// The start of an `IMAGE_LOAD_CONFIG_DIRECTORY64`; the rest is optional.
#[cfg(all(target_env = "gnu", target_pointer_width = "64"))]
#[repr(C, align(8))]
struct LoadConfig([u8; 0x70]);

/// The same for libraries that are loaded later on. Call it first thing.
pub fn only_from_system() {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
    // SAFETY: it only changes a setting of this process.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
        eprintln!("lyra: could not limit where libraries are loaded from: {}", std::io::Error::last_os_error());
    }
}
