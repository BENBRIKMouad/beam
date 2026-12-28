include!("../assets/icon.rs");

fn main() {
    // When this was made, as far as git knows. In private mode, only that says that there may be something newer.
    let made = std::process::Command::new("git").args(["log", "-1", "--format=%ct"]).output();
    let made = made.ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
    println!("cargo::rustc-env=BEAM_MADE={}", made.trim());
    // Only a release has to know it to the day. In a worktree .git is a file and the log lies elsewhere, so git says where.
    // Cargo builds the app anew every time when it is told to watch a file that is not there.
    if std::env::var("PROFILE").is_ok_and(|profile| profile == "release") {
        let log = std::process::Command::new("git").args(["rev-parse", "--git-path", "logs/HEAD"]).output();
        let log = log.ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
        if std::path::Path::new(log.trim()).is_file() {
            println!("cargo::rerun-if-changed={}", log.trim());
        }
    }
    give_icon("../assets/night.ico");
}
