//! In its own test binary, because `require_bundled` holds for the process.

use overtone_ffmpeg::{ENV_VAR, Ffmpeg, FfmpegError, Origin, require_bundled};

#[test]
fn an_app_with_its_own_ffmpeg_never_uses_the_systems() {
    require_bundled();
    // Nothing is bundled beside a test binary.
    if std::env::var_os(ENV_VAR).is_some_and(|path| !path.is_empty()) {
        let ffmpeg = Ffmpeg::locate().expect("the override still works");
        assert_eq!(ffmpeg.origin(), Origin::Environment);
    } else {
        assert!(matches!(Ffmpeg::locate(), Err(FfmpegError::NotBundled)));
    }
}
