//! `yantt git ...` in direct mode on a temp repository (isolated git environment:
//! no user or system config, no network).

use std::path::Path;
use std::process::{Command, Output};

fn env(c: &mut Command, home: &Path) {
    c.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("XDG_STATE_HOME");
}

fn git(dir: &Path, home: &Path, args: &[&str]) {
    let mut c = Command::new("git");
    env(&mut c, home);
    let o = c.arg("-C").arg(dir).args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {o:?}");
}

fn yantt(dir: &Path, home: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_yantt"));
    env(&mut c, home);
    c.env("YANTT_VAULT", dir).args(args).output().unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn status_commit_and_golden_output() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let vault = t.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    git(&vault, &home, &["init", "-q", "-b", "main"]);
    git(&vault, &home, &["config", "user.name", "T"]);
    git(&vault, &home, &["config", "user.email", "t@example.com"]);
    std::fs::write(vault.join("a.md"), "a\n").unwrap();

    let o = yantt(&vault, &home, &["git", "status"]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(
        out(&o),
        "repo\t.\tBackup\tPlain\tmain\t+0\t-0\nUntracked\ta.md\n"
    );

    let o = yantt(&vault, &home, &["git", "commit", "-m", "first"]);
    assert!(o.status.success(), "{o:?}");
    let s = out(&o);
    assert!(s.starts_with("committed "), "{s}");
    assert!(s.ends_with("repo\t.\tBackup\tPlain\tmain\t+0\t-0\n"), "{s}");

    let o = yantt(&vault, &home, &["git", "commit", "-m", "again"]);
    assert!(out(&o).starts_with("nothing to commit\n"), "{o:?}");

    // No remote: a pull or push is a plain error, not a crash.
    let o = yantt(&vault, &home, &["git", "push"]);
    assert_eq!(o.status.code(), Some(6), "{o:?}");
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("no remote is configured"),
        "{o:?}"
    );
}

#[test]
fn missing_identity_says_how_to_set_it() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let vault = t.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    git(&vault, &home, &["init", "-q", "-b", "main"]);
    std::fs::write(vault.join("a.md"), "a\n").unwrap();
    let o = yantt(&vault, &home, &["git", "commit", "-m", "x"]);
    assert_eq!(o.status.code(), Some(6), "{o:?}");
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(e.contains("user.name") && e.contains("git config"), "{e}");
}

#[test]
fn overleaf_add_refuses_other_urls_and_never_echoes_the_token() {
    use std::io::Write;
    use std::process::Stdio;
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let vault = t.path().join("vault");
    std::fs::create_dir(&vault).unwrap();
    git(&vault, &home, &["init", "-q", "-b", "main"]);
    let mut c = Command::new(env!("CARGO_BIN_EXE_yantt"));
    env(&mut c, &home);
    let mut child = c
        .env("YANTT_VAULT", &vault)
        .args(["overleaf", "add", "file:///nowhere", "--name", "x"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"olp_CLI_SECRET\n")
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(!o.status.success());
    let all = format!("{}{}", out(&o), String::from_utf8_lossy(&o.stderr));
    assert!(all.contains("not an Overleaf git URL"), "{all}");
    assert!(!all.contains("olp_CLI_SECRET"));
    assert!(!vault.join("overleaf").exists());
}

#[test]
fn pull_of_a_backup_repo_commits_local_edits_first() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let remote = t.path().join("remote.git");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &home, &["init", "-q", "--bare", "-b", "main"]);
    let seed = t.path().join("seed");
    git(
        t.path(),
        &home,
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            seed.to_str().unwrap(),
        ],
    );
    git(&seed, &home, &["config", "user.name", "T"]);
    git(&seed, &home, &["config", "user.email", "t@example.com"]);
    std::fs::write(seed.join("a.md"), "one\ntwo\nthree\n").unwrap();
    git(&seed, &home, &["add", "-A"]);
    git(&seed, &home, &["commit", "-q", "-m", "init"]);
    git(&seed, &home, &["push", "-q", "-u", "origin", "HEAD:main"]);
    let vault = t.path().join("vault");
    git(
        t.path(),
        &home,
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            vault.to_str().unwrap(),
        ],
    );
    git(&vault, &home, &["config", "user.name", "T"]);
    git(&vault, &home, &["config", "user.email", "t@example.com"]);
    // Local edit (uncommitted) and a remote change elsewhere in the same file.
    std::fs::write(vault.join("a.md"), "LOCAL\ntwo\nthree\n").unwrap();
    std::fs::write(seed.join("a.md"), "one\ntwo\nREMOTE\n").unwrap();
    git(&seed, &home, &["commit", "-q", "-am", "remote"]);
    git(&seed, &home, &["push", "-q"]);
    let o = yantt(&vault, &home, &["git", "pull"]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(
        std::fs::read_to_string(vault.join("a.md")).unwrap(),
        "LOCAL\ntwo\nREMOTE\n"
    );
    let mut c = Command::new("git");
    env(&mut c, &home);
    let log = c
        .arg("-C")
        .arg(&vault)
        .args(["log", "--format=%s"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&log.stdout).contains("yantt: backup 20"),
        "{log:?}"
    );
}
