//! Prints the MPP version and chip id without initializing the MPI, so it can
//! run next to majestic. Checks that the binary links and loads the Goke
//! libraries on the camera.

#[cfg(target_arch = "arm")]
fn main() {
    use std::ffi::CStr;
    use std::mem::MaybeUninit;

    unsafe {
        let mut version = MaybeUninit::<goke_sys::MPP_VERSION_S>::zeroed();
        let ret = goke_sys::GK_API_SYS_GetVersion(version.as_mut_ptr());
        if ret == 0 {
            let version = version.assume_init();
            let version = CStr::from_ptr(version.aVersion.as_ptr());
            println!("MPP version: {}", version.to_string_lossy());
        } else {
            println!("GK_API_SYS_GetVersion failed: {ret:#x}");
        }

        let mut chip_id = 0;
        let ret = goke_sys::GK_API_SYS_GetChipId(&mut chip_id);
        if ret == 0 {
            println!("Chip id: {chip_id:#x}");
        } else {
            println!("GK_API_SYS_GetChipId failed: {ret:#x}");
        }
    }
}

#[cfg(not(target_arch = "arm"))]
fn main() {
    eprintln!("The Goke libraries are only available on ARM");
}
