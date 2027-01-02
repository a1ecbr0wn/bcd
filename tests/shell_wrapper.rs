use std::env;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), id));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn bin_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bookmark-cd"))
        .parent()
        .expect("binary has parent dir")
        .to_path_buf()
}

fn path_with_prefix(prefix: &Path) -> std::ffi::OsString {
    let mut paths = vec![prefix.to_path_buf()];
    if let Some(existing) = env::var_os("PATH") {
        paths.extend(env::split_paths(&existing));
    }
    env::join_paths(paths).expect("join PATH")
}

fn run_in_shell(
    shell: &str,
    script: &str,
    home: &Path,
    extra_bin: &Path,
) -> Option<(bool, String, String)> {
    let output = match Command::new(shell)
        .arg("-c")
        .arg(script)
        .env("HOME", home)
        .env("PATH", path_with_prefix(extra_bin))
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == ErrorKind::NotFound => return None,
        Err(err) => panic!("failed to spawn {shell}: {err}"),
    };

    Some((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// Under `cross`, only the test process is emulated, so a shell on the host
/// architecture may be unable to exec the binary (exit status 126).
fn shell_can_exec_binary() -> bool {
    Command::new("sh")
        .args(["-c", "\"$0\" --version", env!("CARGO_BIN_EXE_bookmark-cd")])
        .output()
        .is_ok_and(|out| out.status.code() != Some(126))
}

fn assert_wrapper_behavior_for_shell(shell: &str, wrapper_rel_path: &str) {
    if !shell_can_exec_binary() {
        eprintln!("skipping {shell}: cannot exec a foreign-architecture binary");
        return;
    }
    let tmp = TempDir::new(&format!("bcd_test_{shell}"));
    let home = tmp.path().join("home");
    let space_dir = tmp.path().join("my folder");
    let dash_dir = tmp.path().join("-dash dir");
    let start_dir = tmp.path().join("start");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&space_dir).unwrap();
    fs::create_dir_all(&dash_dir).unwrap();
    fs::create_dir_all(&start_dir).unwrap();
    File::create(home.join(".bcd")).unwrap();

    let canonical_space = fs::canonicalize(&space_dir).unwrap();
    let canonical_dash = fs::canonicalize(&dash_dir).unwrap();

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let wrapper = repo_root.join(wrapper_rel_path);

    let script = format!(
        r#"
set -e
result="outer_value"
. "{wrapper}"
cd "{space_dir}"
bcd -s myproj
bcd -s "my proj"
cd "{dash_dir}"
bcd -s "dash proj"
cd "{start_dir}"
bcd myproj
echo "PWD_1=$(pwd -P)"
cd "{start_dir}"
bcd "my proj"
echo "PWD_2=$(pwd -P)"
cd "{start_dir}"
bcd "dash proj"
echo "PWD_3=$(pwd -P)"
bcd --list
bcd -r "my proj"
bcd "my proj"
echo "OUTER_RESULT=$result"
"#,
        wrapper = wrapper.display(),
        space_dir = space_dir.display(),
        dash_dir = dash_dir.display(),
        start_dir = start_dir.display(),
    );

    let Some((ok, stdout, stderr)) = run_in_shell(shell, &script, &home, &bin_dir()) else {
        return;
    };

    assert!(ok, "{shell} failed.\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(
        stdout.contains(&format!("PWD_1={}", canonical_space.display())),
        "{shell}: failed to cd into spaced directory.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(&format!("PWD_2={}", canonical_space.display())),
        "{shell}: failed to save/cd using spaced bookmark name.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(&format!("PWD_3={}", canonical_dash.display())),
        "{shell}: failed to cd into dash-prefixed directory.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("my proj"),
        "{shell}: spaced bookmark name missing from --list.\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("Bookmark `my proj`:") && stdout.contains("removed"),
        "{shell}: failed to remove spaced bookmark name.\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("Bookmark not found"),
        "{shell}: removed bookmark should no longer resolve.\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("OUTER_RESULT=outer_value"),
        "{shell}: `result` variable leaked out of `bcd` function.\nstdout:\n{stdout}"
    );
}

fn assert_edge_outputs_for_shell(shell: &str, wrapper_rel_path: &str) {
    let tmp = TempDir::new(&format!("bcd_edge_{shell}"));
    let home = tmp.path().join("home");
    let stub_bin = tmp.path().join("bin");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&stub_bin).unwrap();

    let stub_path = stub_bin.join("bookmark-cd");
    fs::write(
        &stub_path,
        r#"#!/bin/sh
case "$1" in
  empty) printf '' ;;
  ws) printf '  leading space\n' ;;
  cdonly) printf 'cd\n' ;;
  cdword) printf 'cdrom\n' ;;
esac
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&stub_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&stub_path, perms).unwrap();
    }

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let wrapper = repo_root.join(wrapper_rel_path);
    let start_dir = fs::canonicalize(tmp.path()).unwrap();

    let script = format!(
        r#"
set -e
. "{wrapper}"
cd "{start_dir}"
bcd empty
bcd ws
bcd cdonly
bcd cdword
echo "FINAL_PWD=$(pwd -P)"
"#,
        wrapper = wrapper.display(),
        start_dir = start_dir.display(),
    );

    let Some((ok, stdout, stderr)) = run_in_shell(shell, &script, &home, &stub_bin) else {
        return;
    };

    assert!(
        ok,
        "{shell} edge output test failed.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("leading space") && stdout.contains("cd\n") && stdout.contains("cdrom"),
        "{shell}: unexpected output for non-cd prefixes.\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(&format!("FINAL_PWD={}", start_dir.display())),
        "{shell}: should not have changed directory.\nstdout:\n{stdout}"
    );
}

#[test]
fn wrapper_scripts_quote_variables() {
    let bash_wrapper = include_str!("../src/init/cmd_bash.sh");
    assert!(bash_wrapper.contains("\"$@\""));
    assert!(bash_wrapper.contains("\"${result:0:3}\""));
    assert!(bash_wrapper.contains("cd -- \"${result:3}\""));
    assert!(bash_wrapper.contains("local result"));

    let ksh_wrapper = include_str!("../src/init/cmd_ksh.sh");
    assert!(ksh_wrapper.contains("\"$@\""));
    assert!(ksh_wrapper.contains("\"${result:0:3}\""));
    assert!(ksh_wrapper.contains("cd -- \"${result:3}\""));
    assert!(ksh_wrapper.contains("typeset result"));
}

#[test]
fn bash_wrapper_handles_spaces_and_edge_cases() {
    assert_wrapper_behavior_for_shell("bash", "src/init/cmd_bash.sh");
    assert_edge_outputs_for_shell("bash", "src/init/cmd_bash.sh");
}

#[test]
fn zsh_wrapper_handles_spaces_and_edge_cases() {
    assert_wrapper_behavior_for_shell("zsh", "src/init/cmd_bash.sh");
    assert_edge_outputs_for_shell("zsh", "src/init/cmd_bash.sh");
}

#[test]
fn ksh_wrapper_handles_spaces_and_edge_cases() {
    assert_wrapper_behavior_for_shell("ksh", "src/init/cmd_ksh.sh");
    assert_edge_outputs_for_shell("ksh", "src/init/cmd_ksh.sh");
}
