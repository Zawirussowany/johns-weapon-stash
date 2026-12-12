// Changed for John's Weapon Stash, which uses this copy of unrar_sys 0.5.8 through [patch.crates-io].
// The original chose what to build and link with `cfg!(windows)`. In a build script that is the
// machine running the build, not the target, so a Windows build made on Linux left out isnt.cpp,
// linked none of the Windows libraries, and couldn't find <PowrProf.h> or <Wbemidl.h> (MinGW-w64's
// headers are lower case). Now the target decides, and mingw-case/ forwards those two names.
// For Windows, two files are compiled from copies in OUT_DIR, because what they ask Windows for
// (privileges, shutting down) makes antivirus scanners count the app as suspicious, and MinGW's
// linker keeps such functions even when nothing calls them:
// - extinfo.cpp, beside jws-stubs/, whose three files stand in for its includes that restore NTFS
//   permissions and create links from archives (AdjustTokenPrivileges, SetFileSecurityW,
//   CreateSymbolicLinkW). Gun mods never hold such entries.
// - system.cpp without Shutdown() and ShutdownCheckAnother(), the command-line rar's "shut down
//   Windows when done" (ExitWindowsEx, SetSuspendState), which only rar.cpp calls.
// UnRAR's own sources (vendor/unrar) are unchanged.
use std::env;
use std::path::{Path, PathBuf};

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let windows = target_os == "windows";
    if windows {
        // what UnRAR calls: its `#pragma comment(lib, ...)` lines only work with MSVC
        for lib in ["powrprof", "shlwapi", "shell32", "advapi32", "ole32", "oleaut32"] {
            println!("cargo:rustc-link-lib={lib}");
        }
        if target_env == "msvc" {
            // isnt.cpp's WMI check is only compiled by MSVC
            println!("cargo:rustc-link-lib=wbemuuid");
        }
        // No pthread here: UnRAR uses Windows threads on Windows, and asking for it on MinGW could
        // tie the program to libwinpthread-1.dll.
    } else {
        println!("cargo:rustc-link-lib=pthread");
    }
    let mut files: Vec<String> = [
        "strlist",
        "strfn",
        "pathfn",
        "smallfn",
        "global",
        "file",
        "filefn",
        "filcreat",
        "archive",
        "arcread",
        "unicode",
        "system",
        "crypt",
        "crc",
        "rawread",
        "encname",
        "match",
        "timefn",
        "rdwrfn",
        "consio",
        "options",
        "errhnd",
        "rarvm",
        "secpassword",
        "rijndael",
        "getbits",
        "sha1",
        "sha256",
        "blake2s",
        "hash",
        "extinfo",
        "extract",
        "volume",
        "list",
        "find",
        "unpack",
        "headers",
        "threadpool",
        "rs16",
        "cmddata",
        "ui",
        "filestr",
        "scantree",
        "dll",
        "qopen",
    ].iter().map(|&s| format!("vendor/unrar/{s}.cpp")).collect();
    let mut build = cc::Build::new();
    if windows {
        files.push("vendor/unrar/isnt.cpp".to_owned());
        // extinfo.cpp from a folder where the stubs shadow hardlinks.cpp, win32acl.cpp and
        // win32lnk.cpp; its other includes come from vendor/unrar
        let dir = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("extinfo");
        std::fs::create_dir_all(&dir).expect("making the extinfo folder");
        std::fs::copy("vendor/unrar/extinfo.cpp", dir.join("extinfo.cpp")).expect("copying extinfo.cpp");
        for f in ["hardlinks.cpp", "win32acl.cpp", "win32lnk.cpp"] {
            std::fs::copy(Path::new("jws-stubs").join(f), dir.join(f)).expect("copying a stub");
        }
        let sys = std::fs::read_to_string("vendor/unrar/system.cpp").expect("reading system.cpp");
        let guard = "#if defined(_WIN_ALL) && !defined(SFX_MODULE)\nvoid Shutdown(POWER_MODE Mode)";
        assert_eq!(sys.matches(guard).count(), 1, "system.cpp changed: look for Shutdown() again");
        let sys = sys.replacen(guard, "#if 0 // John's Weapon Stash: see build.rs\nvoid Shutdown(POWER_MODE Mode)", 1);
        std::fs::write(dir.join("system.cpp"), sys).expect("writing system.cpp");
        for f in files.iter_mut() {
            for name in ["extinfo.cpp", "system.cpp"] {
                if f.as_str() == format!("vendor/unrar/{name}") {
                    *f = dir.join(name).to_string_lossy().into_owned();
                }
            }
        }
        build.include("vendor/unrar");
        println!("cargo:rerun-if-changed=jws-stubs");
        println!("cargo:rerun-if-changed=vendor/unrar");
        println!("cargo:rerun-if-changed=mingw-case");
        println!("cargo:rerun-if-changed=build.rs");
    }
    if windows && target_env == "gnu" {
        let dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
        build.include(Path::new(&dir).join("mingw-case"));
    }
    build
        .cpp(true) // Switch to C++ library compilation.
        .opt_level(2)
        .std("c++14")
        // by default cc crate tries to link against dynamic stdlib, which causes problems on windows-gnu target
        .cpp_link_stdlib(None)
        .warnings(false)
        .extra_warnings(false)
        .flag_if_supported("-stdlib=libc++")
        .flag_if_supported("-fPIC")
        .flag_if_supported("-Wno-switch")
        .flag_if_supported("-Wno-parentheses")
        .flag_if_supported("-Wno-macro-redefined")
        .flag_if_supported("-Wno-dangling-else")
        .flag_if_supported("-Wno-logical-op-parentheses")
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-unused-variable")
        .flag_if_supported("-Wno-unused-function")
        .flag_if_supported("-Wno-missing-braces")
        .flag_if_supported("-Wno-unknown-pragmas")
        .flag_if_supported("-Wno-deprecated-declarations")
        .define("_FILE_OFFSET_BITS", Some("64"))
        .define("_LARGEFILE_SOURCE", None)
        .define("RAR_SMP", None)
        .define("RARDLL", None)
        .files(&files)
        .compile("libunrar.a");
}
