//! Showing a file's text in `bat` (with syntax highlighting) or `less`,
//! optionally scrolled to a line.

use std::io::{self, Write};
use std::process::{Command, Stdio};

use crate::commands::on_path;

/// Lines `bat` prints above the file with `--style=header,grid,numbers`
/// (rule, file name, rule), so a jump to file line N lands on N.
const BAT_HEADER_LINES: usize = 3;

/// Shows `bytes` as the file `name` (its extension picks the highlighting),
/// titled `label`, scrolled to and highlighting `line` (1-based) if given.
///
/// # Errors
/// Fails if the temporary file can't be written or the pager can't start.
pub fn show(name: &str, label: &str, bytes: &[u8], line: Option<usize>) -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("super-git-view-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(name);
    std::fs::write(&file, bytes)?;

    let status = if let Some(bat) = bat() {
        let mut command = Command::new(bat);
        command.args([
            "--paging=always",
            "--style=header,grid,numbers",
            "--file-name",
            label,
        ]);
        if let Some(line) = line {
            let target = line + BAT_HEADER_LINES;
            command
                .arg("--highlight-line")
                .arg(line.to_string())
                .arg("--pager")
                .arg(format!("less -R +{target}g -j.3"));
        }
        Some(command.arg(&file).status())
    } else if on_path("less") {
        let mut command = Command::new("less");
        command.args(["-R", "-N", "-P", &format!("{label} (q to go back)")]);
        if let Some(line) = line {
            command.arg(format!("+{line}g")).arg("-j.3");
        }
        Some(command.arg(&file).status())
    } else {
        None
    };
    let result = if let Some(status) = status {
        status.map(|_| ())
    } else {
        println!("{}", String::from_utf8_lossy(bytes));
        Ok(())
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// `bytes` with syntax highlighting (ANSI colors) and line numbers from
/// `bat`, guessing the language from `name`. `None` without `bat`, or if it
/// fails.
pub fn highlight(name: &str, bytes: &[u8]) -> Option<String> {
    let mut child = Command::new(bat()?)
        .args([
            "--color=always",
            "--style=numbers",
            "--paging=never",
            "--wrap=never",
            "--file-name",
            name,
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = bytes.to_vec();
    // Write from another thread so a large file can't fill both pipes.
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().ok()?;
    let _ = writer.join();
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `bat`, or `batcat` as Debian and Ubuntu name it.
fn bat() -> Option<&'static str> {
    ["bat", "batcat"]
        .into_iter()
        .find(|program| on_path(program))
}
