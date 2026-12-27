#[cfg(feature = "integration")]
mod test {
    mod helpers;

    use helix_core::{syntax::config::AutoPairConfig, Selection};
    use helix_term::config::Config;

    use indoc::indoc;

    use self::helpers::*;

    /// ph: a temp folder of our own, set before any thread starts. Completing a path lists every
    /// folder on the way at every key, and the user's own temp folder can hold 100,000 files.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[used]
    #[cfg_attr(target_os = "macos", link_section = "__DATA,__mod_init_func")]
    #[cfg_attr(target_os = "linux", link_section = ".init_array")]
    static OWN_TEMP_DIR: extern "C" fn() = {
        extern "C" {
            fn atexit(callback: extern "C" fn()) -> std::ffi::c_int;
        }
        fn dir() -> String {
            format!("/tmp/ph-tests-{}", std::process::id())
        }
        extern "C" fn set() {
            if std::fs::create_dir_all(dir()).is_ok() {
                std::env::set_var("TMPDIR", dir());
                unsafe { atexit(remove) };
            }
        }
        extern "C" fn remove() {
            // Every test removes its own files: this is empty unless one was cut off.
            let _ = std::fs::remove_dir(dir());
        }
        set
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn hello_world() -> anyhow::Result<()> {
        test(("#[\n|]#", "ihello world<esc>", "hello world#[|\n]#")).await?;
        Ok(())
    }

    mod auto_pairs;
    mod command_line;
    mod commands;
    mod completion;
    mod ide;
    mod movement;
    mod splits;
}
