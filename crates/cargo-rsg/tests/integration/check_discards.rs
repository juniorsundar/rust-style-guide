//! Offline integration tests for `ast.undocumented-discard` and `ast.no-ok-discard`.

use crate::support::assert_marked_lines;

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
    let (..) = (send(),); //~
    Wrapper(_) = Wrapper(send()); //~
    let _ = { send() }; //~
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
    /* A block comment does not count. */
    let _ = send(4); //~
    _ = send(5); /* nor does this one */ //~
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
    /// A doc comment documents an item, not this statement.
    let _ = send(30); //~
    let _ = send(25); send(26); // about the other call //~
    match ready {
        // Only the first arm has a comment.
        true => _ = send(27),
        false => _ = send(28), //~
    }
    /*
// the closing line of a block comment */
    let _ = send(29); //~
    let _url = "
// inside a string that spans lines";
    let _ = send(31); //~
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
    core::mem::drop(send()); //~
    mem::drop(send()); //~
    (drop)(send()); //~
    discard(send()); //~
    drop(holder.sender.take()); //~
    drop(vec![guard]); //~
    drop((guard, send())); //~
    drop((guard, 1)); //~
    drop(&guard); //~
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

pub fn ends_a_value_early(holder: Holder, guard: u8, left: u8, right: u8) {
    drop(guard);
    drop(holder.sender);
    drop((left, right));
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
    // `.ok()` is rejected anywhere in the value, a closure included.
    let _ = items.iter().position(|item| Some(*item) == send().ok()); //~
    // `?` hands the missing value to the caller.
    let _kept = send().ok();
}
",
        "ast.no-ok-discard",
    );
}
