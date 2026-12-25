//! Offline integration tests for `ast.undocumented-discard` and `ast.no-ok-discard`.

use crate::support::{assert_marked_lines, check_stage_one, crate_with, new_rule_findings};

const UNDOCUMENTED: &str = "ast.undocumented-discard";

#[test]
fn every_discard_form_without_a_comment_is_reported_at_its_line() {
    assert_marked_lines(
        r"pub fn forms(send: fn() -> u8, pick: Option<u8>) {
    let _ = send(); //~
    let _: u8 = send(); //~
    let (_) = send(); //~
    _ = send(); //~
    (_, _) = (send(), send()); //~
    let (_, _) = (send(), send()); //~
    let [_] = [send()]; //~
    let _ = { send() }; //~
    let _ = send() else { return }; //~
    let closure = || {
        let _ = send(); //~
    };
    let unsafe_free = || _ = send(); //~
    match pick {
        Some(_) => _ = send(), //~
        None => {}
    }
    if let Some(value) = pick {
        let _ = value; //~
    }
    fn nested(send: fn() -> u8) {
        let _ = send(); //~
    }
    let _kept = send();
    let Some(_) = pick else { return };
    let () = ();
    let _: u8;
}
",
        UNDOCUMENTED,
    );
}

#[test]
fn a_comment_above_or_after_the_statement_documents_one_discard() {
    assert_marked_lines(
        r#"pub fn comments(send: fn(u8) -> u8, ready: bool) {
    // The receiver is gone only during shutdown.
    let _ = send(1);
    let _ = send(2); // best effort
    // A comment may open a longer block,
    //
    // which can hold empty lines.
    let _ = send(3);
    /* A block comment works too,

       even across a blank line. */
    let _ = send(4);
    _ = send(5); /* trailing block comment */
    // Above the attribute.
    #[rustfmt::skip]
    let _ = send(6);
    #[rustfmt::skip]
    // Below the attribute.
    let _ = send(7);
    let _ = send(8)
        .wrapping_add(1); // after the last line
    if ready { let _ = send(9); } // only braces between
    match ready {
        // Above the arm.
        true => _ = send(10),
        false => _ = send(11), // after the arm
    }
    // Above the statement that holds it.
    let _closure = || _ = send(12);

    //
    let _ = send(13); //~
    /* */
    let _ = send(14); //~
    // ----------
    let _ = send(15); //~
    // Separated by a blank line.

    let _ = send(16); //~
    let kept = send(17); // about the previous statement
    let _ = send(18); //~
    let _ = "// inside a string"; //~
    let _ = send(19); let _ = send(20); // one comment covers one statement //~
    // One comment covers one statement.
    let _ = send(21); let _ = send(22); //~
    // Not the first statement on its line.
    send(kept); let _ = send(23); //~
    /* before it on the same line */ let _ = send(24); //~
    /// A doc comment documents an item, not this statement.
    let _ = send(30); //~
    let _ = send(25); send(26); // about the other call //~
    match ready {
        // Only the first arm has a comment.
        true => _ = send(27),
        false => _ = send(28), //~
    }
    send(kept); /* begins after code
    and ends on its own line */
    let _ = send(31); //~
    let _glob = "/*";
    // A string holding `/*` does not swallow this comment.
    let _ = send(32);
    // One comment covers one of the two.
    let _pair = (|| _ = send(33), || _ = send(34)); //~
}
"#,
        UNDOCUMENTED,
    );
}

#[test]
fn drop_needs_a_comment_only_when_it_throws_away_a_computed_value() {
    assert_marked_lines(
        r"use std::mem;
use std::mem::drop as discard;

pub struct Holder {
    sender: Option<u8>,
}

pub fn drops(mut holder: Holder, guard: u8, send: fn() -> u8) {
    drop(send()); //~
    std::mem::drop(send()); //~
    mem::drop(send()); //~
    (drop)(send()); //~
    discard(send()); //~
    drop(holder.sender.take()); //~
    drop(vec![guard]); //~
    drop((guard, send())); //~
    drop(send()) //~
}

pub fn closures_and_arms(pick: Option<u8>, send: fn(u8) -> u8) {
    pick.into_iter().for_each(|value| drop(send(value))); //~
    match pick {
        Some(value) => drop(send(value)), //~
        None => {}
    }
    // The reply is irrelevant once the caller has gone.
    drop(send(1));
    drop(send(2)); // same here
}

pub async fn awaited(task: std::future::Ready<u8>) {
    drop(task.await); //~
}

pub fn ends_a_value_early(holder: Holder, guard: u8) {
    drop(guard);
    drop(holder.sender);
    drop((guard, 1));
    let value = holder_drop(guard);
    drop(value);
}

fn holder_drop(guard: u8) -> u8 {
    guard
}
",
        UNDOCUMENTED,
    );
}

#[test]
fn discarding_through_ok_is_rejected_even_with_a_comment() {
    assert_marked_lines(
        r"pub fn oks(send: fn() -> Result<u8, u8>, pick: bool, items: Vec<u8>) {
    // A comment does not make an `.ok()` discard acceptable.
    let _ = send().ok(); //~
    let _: Option<u8> = send().ok(); // nor does this //~
    _ = send().ok(); //~
    let (_) = (send().ok()); //~
    (_, _) = (send().ok(), 1); //~
    let _ = &send().ok(); //~
    let _ = send().r#ok(); //~
    let _ = std::result::Result::ok(send()); //~
    let _ = <Result<u8, u8>>::ok(send()); //~
    let _ = send().ok().map(|value| value + 1); //~
    let _ = { send().ok() }; //~
    let _ = unsafe { send().ok() }; //~
    let _ = if pick { send().ok() } else { None }; //~
    let _ = match pick { true => None, false => send().ok() }; //~
    let _ = [send().ok()]; //~
    drop(send().ok()); //~
    std::mem::drop(send().ok()); //~
    match pick {
        true => _ = send().ok(), //~
        false => {}
    }
    // The value is used here, so `.ok()` hides nothing from the reader.
    let _ = items.iter().position(|item| Some(*item) == send().ok());
    // `?` hands the missing value to the caller.
    let _kept = send().ok();
}
",
        "ast.no-ok-discard",
    );
}

/// `syn` leaves macro arguments unparsed, so `let _` is found among their tokens.
const DISCARDS_IN_MACROS: &str = r"pub fn macros(send: fn() -> Result<u8, u8>) {
    let callbacks = vec![move || {
        let _ = send(); //~
        // The listener may already be gone.
        let _ = send();
        let _ = send(); // nobody waits for this
        let _: Result<u8, u8> = send(); //~
        _ = send(); //~
        let (_, _) = (send(), send()); //~
        drop(send()); //~
    }];
    let arms = vec![|| _ = send()]; //~
    let drops = vec![|| std::mem::drop(send())]; //~
    let listed = vec![
        || _ = send(), //~
        || drop(send()), //~
    ];
    select! {
        value = next() => {
            let _ = send(); //~
        }
    }
    macro_rules! template {
        ($value:expr) => {
            let _ = $value; //~
        };
    }
    statements! {
        let _ = send(); //~
        #[cfg(test)]
        mod probes {
            fn probe() {
                let _ = send();
            }
        }
        #[cfg(test)]
        let _ = send();
        match ready() {
            #[cfg(test)]
            true => _ = send(),
            false => {}
        }
    }
    // Neither of these runs its argument.
    let _text = stringify!(_ = send());
    macro_rules! matches_tokens {
        (let _ = $value:expr;) => {
            $value
        };
    }
    matches!(callbacks.len(), 0);
}
";

#[test]
fn let_discards_inside_macro_arguments_follow_the_same_rules() {
    assert_marked_lines(DISCARDS_IN_MACROS, UNDOCUMENTED);

    let dir = crate_with(
        "pub fn run(send: fn() -> Result<u8, u8>) {\n    let _list = vec![|| {\n        // why\n        let _ = send().ok();\n        // why\n        _ = send().ok();\n    }];\n}\n",
    );
    let report = check_stage_one(dir.path());

    assert_eq!(
        new_rule_findings(&report),
        ["ast.no-ok-discard:4", "ast.no-ok-discard:6"],
        "{report:#}"
    );
}
