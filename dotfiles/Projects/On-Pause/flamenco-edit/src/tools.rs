//! The user's own commands, run on the text.

use crate::config::{Output, Tool};
use crate::ui::{Event, Post};
use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};

const MOST: u64 = 4 << 20;

/// Where the output goes, once there is some.
#[derive(Clone, Debug)]
pub struct Place {
    pub tab: u64,
    /// the text's version when it was started
    pub version: u64,
    pub range: std::ops::Range<usize>,
    pub output: Output,
}

#[derive(Debug)]
pub struct Done {
    pub name: String,
    pub place: Place,
    pub out: String,
    pub err: String,
    pub ok: bool,
    pub stopped: bool,
}

/// Runs in the background. Gives the process group, to stop it.
pub fn run(tool: &Tool, file: Option<&Path>, vars: &[(&str, String)], input: Option<String>, place: Place, post: Post) -> std::io::Result<i32> {
    let mut c = Command::new("sh");
    c.args(["-c", &tool.command]).envs(vars.iter().map(|(k, v)| (k, v)));
    if let Some(f) = file {
        c.env("QUILL_FILE", f);
    }
    if let Some(d) = file.and_then(Path::parent).filter(|d| d.is_dir()) {
        c.current_dir(d);
    }
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()?;
    let id = child.id() as i32;
    if let (Some(mut to), Some(text)) = (child.stdin.take(), input) {
        std::thread::spawn(move || to.write_all(text.as_bytes()));
    }
    let read = |from: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut f) = from {
                let _ = f.by_ref().take(MOST).read_to_end(&mut bytes);
                // more than anyone reads: let it finish, but drop the rest
                let _ = std::io::copy(&mut f, &mut std::io::sink());
            }
            String::from_utf8_lossy(&bytes).replace("\r\n", "\n")
        })
    };
    let out = read(child.stdout.take().map(|o| Box::new(o) as _));
    let err = read(child.stderr.take().map(|o| Box::new(o) as _));
    let name = tool.name.clone();
    std::thread::spawn(move || {
        let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
        let status = child.wait().ok();
        let ok = status.is_some_and(|s| s.success());
        let stopped = status.and_then(|s| s.signal()) == Some(libc::SIGTERM);
        let _ = post.send(Event::Tool(Box::new(Done { name, place, out, err, ok, stopped })));
    });
    Ok(id)
}

/// Stop a command, and what it started.
pub fn stop(group: i32) {
    // SAFETY: a plain call; the group is one we made, and still running
    unsafe { libc::kill(-group, libc::SIGTERM) };
}

/// Send a finished document to the default printer.
pub fn print(pdf: Vec<u8>, title: String, post: Post) {
    std::thread::spawn(move || {
        let run = || -> std::io::Result<Result<(), String>> {
            let mut lp = Command::new("lp")
                .args(["-t", &title, "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()?;
            // if lp quits early, its own message says more than a broken pipe
            let sent = lp.stdin.take().map_or(Ok(()), |mut to| to.write_all(&pdf));
            let r = lp.wait_with_output()?;
            let said = String::from_utf8_lossy(&r.stderr).trim().trim_start_matches("lp: ").to_owned();
            Ok(if r.status.success() { sent.map_err(|e| e.to_string()) } else { Err(said) })
        };
        let text = match run() {
            Ok(Ok(())) => ("{} was sent to the printer", title),
            Ok(Err(e)) => ("Not printed: {}", e),
            Err(e) => ("Not printed: {}", e.to_string()),
        };
        let _ = post.send(Event::Say(text.0, text.1));
    });
}
