use std::path::PathBuf;

/// Vendor libraries linked for each feature. None of them lists the others in
/// DT_NEEDED (e.g. libgk_api.so calls into libsecurec.so and the audio VQE
/// libraries, libgk_isp.so into the dehaze/DRC/LDCI/IR modules), and musl
/// resolves every symbol at load time, so the executable has to pull in the
/// whole set itself, the same way majestic does.
///
/// The order matters: rustc links with `--as-needed`, which keeps a library
/// only if it resolves an undefined symbol of the program or of a library
/// that comes before it and was kept. So every library must follow the ones
/// that call into it: AE/AWB call into libgk_isp.so, which calls into the
/// dehaze/DRC/LDCI/IR modules, and all of them into libgk_api.so.
const ISP_LIBS: &[&str] = &["gk_ae", "gk_awb", "gk_isp", "dehaze", "drc", "ldci", "ir_auto"];
const MPI_LIBS: &[&str] = &["gk_api", "upvqe", "dnvqe", "voice_engine"];
/// Used by all of the above, so it goes last
const COMMON_LIBS: &[&str] = &["securec"];

const MPI_HEADERS: &[&str] = &[
    "gk_api_sys.h",
    "gk_api_vb.h",
    "gk_api_vi.h",
    "gk_api_vpss.h",
    "gk_api_venc.h",
    "gk_api_region.h",
];
const ISP_HEADERS: &[&str] = &[
    "gk_api_isp.h",
    "gk_api_ae.h",
    "gk_api_awb.h",
    "mipi.h",
    // ISP_SNS_OBJ_S, the interface of the sensor drivers (libsns_*.so)
    "sns_ctrl.h",
];

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let mpi = std::env::var("CARGO_FEATURE_MPI").is_ok();
    let isp = std::env::var("CARGO_FEATURE_ISP").is_ok();

    let vendor = manifest_dir.join("vendor/gk7205v200");
    let include = vendor.join("include");
    println!("cargo::rerun-if-changed={}", vendor.display());

    let mut headers = Vec::new();
    if mpi {
        headers.extend_from_slice(MPI_HEADERS);
    }
    if isp {
        headers.extend_from_slice(ISP_HEADERS);
    }

    let include_str = include.to_str().unwrap();
    bindgen::Builder::default()
        .headers(headers.iter().map(|h| format!("{include_str}/{h}")))
        .clang_arg(format!("-I{include_str}"))
        // Only items declared in the SDK headers (and the types they use),
        // not the whole libc pulled in through securec
        .allowlist_file(format!("{include_str}/.*"))
        // VPSS NR tuning structs that mix plain fields and bitfields in one
        // declaration (`GK_U8 TFR[5], TSS : 4, ...`), bindgen gets their
        // layout wrong. Opaque keeps clang's size and alignment, so the
        // structs containing them (VPSS_NRX_V1_S, ...) stay correct.
        .opaque_type("tV1TFy")
        .opaque_type("tV1NRc")
        // The sensor objects sns_ctrl.h declares are in the driver libraries,
        // loaded at runtime with dlopen
        .blocklist_var("stSns.*")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .generate()
        .expect("Unable to generate bindings")
        .write_to_file(out_dir.join("bindings.rs"))
        .expect("Couldn't write bindings");

    // On other targets only the bindings are built: there is no fake Goke
    // library yet, so nothing calling into them can be linked.
    if target_arch == "arm" {
        println!("cargo::rustc-link-search=native={}", vendor.join("lib").display());

        let mut libs = Vec::new();
        if isp {
            libs.extend_from_slice(ISP_LIBS);
        }
        if mpi {
            libs.extend_from_slice(MPI_LIBS);
        }
        libs.extend_from_slice(COMMON_LIBS);
        for lib in libs {
            println!("cargo::rustc-link-lib=dylib={lib}");
        }

        build_uclibc_compat(&manifest_dir, &out_dir);
        alias_uclibc_libraries(&out_dir);
    }
}

/// The uClibc libraries the vendor libraries list in DT_NEEDED. OpenIPC
/// resolves these names to musl on the camera.
const UCLIBC_LIBS: &[&str] = &["libc.so.0", "libdl.so.0", "libm.so.0", "ld-uClibc.so.0"];

/// Maps the uClibc library names to musl at link time, the way OpenIPC does at
/// run time. ld looks up the DT_NEEDED entries of the vendor libraries to check
/// their undefined symbols, and warns about each name it can't find.
///
/// It doesn't search the `-L` directories for them, and the `-rpath-link`
/// option that would tell it where to look can't be passed from a dependency.
/// But ld skips a needed library it already links under that name. So empty
/// libraries with the uClibc sonames are built and linked explicitly.
/// Defining nothing, they resolve no symbol (musl's libc.so does), and
/// `--as-needed` leaves them out of the program. Consumers don't need to
/// change their sysroot, and the program needs nothing new at run time.
fn alias_uclibc_libraries(out_dir: &std::path::Path) {
    let compiler = cc::Build::new().get_compiler();
    for name in UCLIBC_LIBS {
        let stub = out_dir.join(name);
        let status = compiler
            .to_command()
            .args(["-shared", "-nostdlib", "-x", "c", "/dev/null"])
            .arg(format!("-Wl,-soname,{name}"))
            .arg("-o")
            .arg(&stub)
            .status();
        match status {
            Ok(status) if status.success() => {
                println!("cargo::rustc-link-lib=dylib:+verbatim={name}");
            }
            _ => println!(
                "cargo::warning=Can't build a stub {name} with {}, the linker will warn about it",
                compiler.path().display()
            ),
        }
    }
}

/// The uClibc symbols the vendor libraries need from musl-based executables,
/// see src/uclibc_compat.c. Linked as a whole archive: nothing in the Rust code
/// references the shim, only the vendor libraries that come later on the
/// linker command line, so a plain static library would be skipped.
fn build_uclibc_compat(manifest_dir: &std::path::Path, out_dir: &std::path::Path) {
    let name = "goke_uclibc_compat";
    let source = manifest_dir.join("src/uclibc_compat.c");
    println!("cargo::rerun-if-changed={}", source.display());

    cc::Build::new()
        .file(source)
        .cargo_metadata(false)
        .compile(name);

    println!("cargo::rustc-link-search=native={}", out_dir.display());
    println!("cargo::rustc-link-lib=static:+whole-archive={name}");
}
