//! The probe of the `sbx` engine: `version` and then `ls`, within one time limit.

/// [`probe`]'s two steps within `limit` in all: which failed and what it said, when one did.
pub fn probe_within(program: &str, limit: std::time::Duration) -> std::result::Result<(), String> {
    let started = std::time::Instant::now();
    for step in ["version", "ls"] {
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(format!(
                "`{program} {step}` didn't start: the steps before it used all of {}s",
                limit.as_secs()
            ));
        }
        let out = loop {
            let mut cmd = crate::platform::command(program);
            cmd.arg(step);
            let out = crate::platform::output_within(
                crate::platform::own_process_group(&mut cmd),
                limit.saturating_sub(started.elapsed()),
            );
            // A program that is being written or replaced right now is busy for a moment
            // (ETXTBSY): ask again within the limit rather than call the engine broken.
            let busy = out
                .as_ref()
                .err()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::ExecutableFileBusy);
            if !busy || started.elapsed() >= limit {
                break out;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let said = match out {
            Ok(out) if out.status.success() => continue,
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                format!(
                    "{} ({})",
                    if stderr.is_empty() { stdout } else { stderr },
                    out.status
                )
            }
            Err(err) => format!("{err:#} (the probe has {}s in all)", limit.as_secs()),
        };
        return Err(format!("`{program} {step}` failed: {said}"));
    }
    Ok(())
}
