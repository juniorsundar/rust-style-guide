//! Cuts the output of a failed tool down to the lines that say what failed.

/// Enough for several failures with their details, but not for a whole build log.
const MAX_LINES: usize = 100;

/// Leaves out Cargo's progress and the tests that passed. A fresh build prints hundreds of those
/// before the first failure.
pub(super) fn summarize_output(stdout: &[u8], stderr: &[u8]) -> String {
    let stderr_text = String::from_utf8_lossy(stderr);
    let stdout_text = String::from_utf8_lossy(stdout);
    let telling: Vec<&str> = stderr_text
        .lines()
        .chain(stdout_text.lines())
        .filter(|line| !is_noise(&without_colors(line)))
        .collect();
    if telling.is_empty() {
        return "command exited with non-zero status".to_owned();
    }

    let shown = telling.len().min(MAX_LINES);
    let summary = telling[..shown].join("\n");
    match telling.len() - shown {
        0 => summary,
        left_out => format!("{summary}\n... {left_out} more lines"),
    }
}

fn is_noise(line: &str) -> bool {
    line.trim().is_empty() || is_cargo_progress(line) || is_passed_test(line)
}

/// Cargo right-aligns the first word of a progress line in 12 columns.
fn is_cargo_progress(line: &str) -> bool {
    line.split_at_checked(12).is_some_and(|(verb, rest)| {
        rest.starts_with(' ')
            && matches!(
                verb.trim_start(),
                "Adding"
                    | "Blocking"
                    | "Building"
                    | "Checking"
                    | "Compiling"
                    | "Doc-tests"
                    | "Documenting"
                    | "Downloaded"
                    | "Downloading"
                    | "Finished"
                    | "Fresh"
                    | "Generated"
                    | "Locking"
                    | "Running"
                    | "Updating"
            )
    })
}

fn is_passed_test(line: &str) -> bool {
    line.starts_with("test result: ok.")
        || (line.starts_with("test ")
            && (line.ends_with(" ... ok") || line.contains(" ... ignored")))
        || (line.starts_with("running ") && (line.ends_with(" test") || line.ends_with(" tests")))
}

/// Drops the escape sequences that Cargo and rustc put around coloured words.
fn without_colors(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut rest = line;
    while let Some((before, sequence)) = rest.split_once("\u{1b}[") {
        plain.push_str(before);
        rest = sequence.split_once('m').map_or("", |(_, after)| after);
    }
    plain.push_str(rest);
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_test_is_named_after_a_fresh_coloured_build() {
        let mut stderr = "\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m serde v1.0.0\n".repeat(200);
        stderr.push_str("\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m unittests src/lib.rs\n");
        stderr.push_str("\u{1b}[1m\u{1b}[91merror\u{1b}[0m: test failed, to rerun pass `--lib`\n");
        let mut stdout = "running 302 tests\n".to_owned();
        stdout.push_str(&"test passes ... \u{1b}[32mok\u{1b}[0m\n".repeat(300));
        stdout.push_str("test needs_a_host ... ignored, no Host\ntest breaks ... FAILED\n\n");
        stdout.push_str("failures:\n\n---- breaks stdout ----\n\nassertion failed: 1 == 2\n");

        assert_eq!(
            without_colors(&summarize_output(stdout.as_bytes(), stderr.as_bytes())),
            "error: test failed, to rerun pass `--lib`\n\
             test breaks ... FAILED\n\
             failures:\n\
             ---- breaks stdout ----\n\
             assertion failed: 1 == 2"
        );
    }

    #[test]
    fn a_long_failure_says_how_much_was_left_out() {
        let summary = summarize_output(b"", "error: broken\n".repeat(130).as_bytes());

        assert_eq!(summary.lines().count(), 101);
        assert!(summary.ends_with("\n... 30 more lines"), "{summary}");
    }

    #[test]
    fn output_that_only_looks_like_progress_is_kept() {
        for line in [
            "Compiling failed",
            "   = note: Running out of ideas",
            "test crashed",
        ] {
            assert_eq!(summarize_output(line.as_bytes(), b""), line);
        }
    }

    #[test]
    fn a_silent_failure_still_says_that_it_failed() {
        assert_eq!(
            summarize_output(b"", b"    Finished in 1s\n"),
            "command exited with non-zero status"
        );
    }
}
