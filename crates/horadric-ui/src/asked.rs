//! What Horadric asks on the screen now, for the Hireling: each menu,
//! dialog and question that waits on the human, by its title and choices,
//! and the way an answer gets to it. An act of the Hireling's own answers
//! its questions as it runs ([`crate::acting`]); one that comes after, such
//! as the merge once a cloud review is in, stands here until it is named.
//!
//! An answer goes only to the question it names, by title or number, so a
//! question that came up meanwhile is never answered by accident. What
//! another session asks the human leave for is not listed ([`theirs`]):
//! that is the human's own to give.

use std::cell::{Cell, RefCell};

use horadric_core::hireling_act::{pick_open, Asks};
use horadric_hooks::listener::Reply;
use serde_json::json;

/// An answer on its way to the question it is for. No Debug: it may be a
/// secret.
pub(crate) struct Given {
    pub text: String,
    pub notes: Option<String>,
    reply: Reply,
}

impl Given {
    pub fn taken(self, said: String) {
        self.reply.send(json!({ "text": said }));
    }

    /// It did not fit, and the question stands.
    pub fn refused(self, why: String) {
        self.reply.send(json!({ "error": why }));
    }
}

impl Drop for Given {
    fn drop(&mut self) {
        crate::field::zero(&mut self.text);
    }
}

struct One {
    asks: Asks,
    given: Option<Given>,
}

thread_local! {
    static STANDING: RefCell<Vec<One>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<u32> = const { Cell::new(0) };
    static THEIRS: Cell<bool> = const { Cell::new(false) };
}

/// A question while it is on the screen; dropped, it is gone.
pub(crate) struct Standing(Option<u32>);

/// Lists a question as it opens. Its loop looks for [`Standing::given`]
/// after each message.
pub(crate) fn stands(title: &str, prompt: &str, offers: Vec<String>) -> Standing {
    if THEIRS.replace(false) {
        return Standing(None);
    }
    let number = LAST.get() + 1;
    LAST.set(number);
    let asks = Asks {
        number,
        title: title.into(),
        prompt: prompt.into(),
        offers,
    };
    STANDING.with(|s| s.borrow_mut().push(One { asks, given: None }));
    Standing(Some(number))
}

impl Standing {
    pub fn given(&self) -> Option<Given> {
        let n = self.0?;
        STANDING.with(|s| {
            let mut s = s.borrow_mut();
            s.iter_mut().find(|o| o.asks.number == n)?.given.take()
        })
    }
}

impl Drop for Standing {
    fn drop(&mut self) {
        let Some(n) = self.0 else {
            return;
        };
        let gone = STANDING.with(|s| {
            let mut s = s.borrow_mut();
            s.iter()
                .position(|o| o.asks.number == n)
                .map(|i| s.remove(i))
        });
        if let Some(given) = gone.and_then(|o| o.given) {
            given.refused("The question closed before the answer reached it.".into());
        }
    }
}

/// Runs `f`, whose question another session asks the human: not listed.
pub(crate) fn theirs<R>(f: impl FnOnce() -> R) -> R {
    THEIRS.set(true);
    let r = f();
    THEIRS.set(false);
    r
}

/// What is asked now, the one in front last.
pub(crate) fn all() -> Vec<Asks> {
    STANDING.with(|s| s.borrow().iter().map(|o| o.asks.clone()).collect())
}

/// Hands `text` to the question `which` names, which answers `reply`.
pub(crate) fn give(which: &str, text: Option<String>, notes: Option<String>, reply: Reply) {
    let all = all();
    let found = pick_open(&all, which).and_then(|i| match (&text, i + 1 == all.len()) {
        (None, _) => Err(format!("Say the answer in answers. {}", all[i].told())),
        // Its loop does not run until the ones over it are answered.
        (_, false) => {
            let front = all.last().map(Asks::told).unwrap_or_default();
            Err(format!("Another question is in front of that one. {front}"))
        }
        _ => Ok(all[i].number),
    });
    let given = Given {
        text: text.unwrap_or_default(),
        notes,
        reply,
    };
    match found {
        Err(why) => given.refused(why),
        Ok(n) => STANDING.with(|s| {
            if let Some(o) = s.borrow_mut().iter_mut().find(|o| o.asks.number == n) {
                o.given = Some(given);
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_listed_while_it_stands_and_never_another_sessions() {
        assert!(all().is_empty());
        let one = stands("Merge", "", vec!["Merge".into()]);
        assert_eq!(all().len(), 1);
        let theirs = theirs(|| stands("Let it use the key?", "", Vec::new()));
        assert_eq!(all().len(), 1);
        let two = stands("Merge", "", Vec::new());
        assert_eq!(all().len(), 2);
        assert_ne!(all()[0].number, all()[1].number);
        drop((one, two, theirs));
        assert!(all().is_empty());
    }
}
