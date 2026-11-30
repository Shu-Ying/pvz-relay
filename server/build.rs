use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_P2P").is_none() {
        return;
    }

    println!("cargo:rerun-if-env-changed=PVZ_RELAY_BUILD_VERSION");
    if let Some(version) = env::var_os("PVZ_RELAY_BUILD_VERSION") {
        emit_version(
            version
                .to_str()
                .expect("UTF-8 PVZ_RELAY_BUILD_VERSION")
                .trim(),
        );
        return;
    }

    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory");
    let root = Path::new(&manifest_dir).parent().expect("repository root");
    let version_file = root.join("VERSION");
    println!("cargo:rerun-if-changed={}", version_file.display());
    let version = fs::read_to_string(version_file).expect("read repository VERSION");
    let root_commit = git_commit(root);
    let client_commit = git_commit(&root.join("client"));
    emit_version(&format!(
        "{}-{}-{}",
        version.trim(),
        &root_commit[..12],
        &client_commit[..12]
    ));
}

fn emit_version(version: &str) {
    assert!(
        (1..=64).contains(&version.len()) && version.bytes().all(|byte| byte.is_ascii_graphic()),
        "PVZ_RELAY_BUILD_VERSION must contain 1–64 printable ASCII characters without spaces"
    );
    println!("cargo:rustc-env=PVZ_RELAY_BUILD_VERSION={version}");
}

fn git_commit(repo: &Path) -> String {
    let git_marker = repo.join(".git");
    let commit = git_marker
        .exists()
        .then(|| git(repo, &["rev-parse", "--verify", "HEAD"]))
        .flatten()
        .filter(|value| value.len() >= 12 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or_else(|| {
            panic!(
                "Could not determine the Git revision at {}. Initialize the client submodule or set PVZ_RELAY_BUILD_VERSION explicitly.",
                repo.display()
            )
        });

    if git_marker.is_file() {
        println!("cargo:rerun-if-changed={}", git_marker.display());
    }
    watch_git_path(repo, "HEAD");
    if let Some(head_ref) = git(repo, &["symbolic-ref", "-q", "HEAD"]) {
        watch_git_path(repo, &head_ref);
        watch_git_path(repo, "logs/HEAD");
        watch_git_path(repo, "packed-refs");
    }
    commit
}

fn watch_git_path(repo: &Path, name: &str) {
    if let Some(path) = git(repo, &["rev-parse", "--git-path", name]) {
        let path = repo.join(path);
        if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
