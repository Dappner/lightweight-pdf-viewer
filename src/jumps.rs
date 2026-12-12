//! Back and Forward (⌘[ and ⌘]): the places a tab jumped away from, as a browser keeps them.
//!
//! Following a link, an outline entry or a thumbnail, going to a page, to the first or last
//! page, and to a search match all record where the reader was, so Back returns there.
//! Scrolling doesn't: only jumps do.

/// The most places kept; the oldest go first.
const MAX: usize = 100;
/// A jump landing this close to where it started, as a fraction of the page's height on the
/// same page, isn't worth going back from.
const NEAR: f32 = 0.3;

/// A place in the document: a page, and how far down it the top of the window is (0 = the
/// page's top, 1 = its bottom), as [`crate::tab::View::place`] gives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    pub page: usize,
    pub y: f32,
}

impl Mark {
    fn near(self, other: Mark) -> bool {
        self.page == other.page && (self.y - other.y).abs() < NEAR
    }
}

/// What made a jump.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    /// A link, the outline, a thumbnail, Go to Page, or the first or last page.
    Navigation,
    /// A search match. Stepping from match to match records only where the stepping began.
    Find,
}

#[derive(Default)]
pub struct Jumps {
    back: Vec<Mark>,
    forward: Vec<Mark>,
    /// Where the last search match landed, while the reader may still be there.
    found: Option<Mark>,
}

impl Jumps {
    /// Records a jump from `from` to `to`, which Back then returns from. A new jump leaves
    /// nothing to go forward to.
    pub fn record(&mut self, from: Mark, to: Mark, cause: Cause) {
        // Still where the last match put the reader: this one continues the same search.
        let stepping = cause == Cause::Find && self.found.is_some_and(|found| found.near(from));
        let moved = !from.near(to);
        // A first match already on screen moves nothing: the stepping has yet to begin.
        self.found = (cause == Cause::Find && (stepping || moved)).then_some(to);
        if !moved {
            return;
        }
        self.forward.clear();
        if stepping || self.back.last().is_some_and(|last| last.near(from)) {
            return;
        }
        if self.back.len() == MAX {
            self.back.remove(0);
        }
        self.back.push(from);
    }

    /// Where Back goes from `here`, which Forward then returns to.
    pub fn back(&mut self, here: Mark) -> Option<Mark> {
        let to = self.back.pop()?;
        self.forward.push(here);
        self.found = None;
        Some(to)
    }

    /// Where Forward goes from `here`, which Back then returns to.
    pub fn forward(&mut self, here: Mark) -> Option<Mark> {
        let to = self.forward.pop()?;
        self.back.push(here);
        self.found = None;
        Some(to)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(page: usize) -> Mark {
        Mark { page, y: 0.0 }
    }

    #[test]
    fn back_and_forward_retrace_jumps() {
        let mut jumps = Jumps::default();
        jumps.record(top(1), top(40), Cause::Navigation);
        jumps.record(top(40), top(7), Cause::Navigation);
        assert_eq!(jumps.back(top(7)), Some(top(40)));
        assert_eq!(jumps.back(top(40)), Some(top(1)));
        assert_eq!(jumps.back(top(1)), None);
        assert_eq!(jumps.forward(top(1)), Some(top(40)));
        assert_eq!(jumps.forward(top(40)), Some(top(7)));
        assert!(!jumps.can_go_forward());
    }

    #[test]
    fn a_new_jump_drops_what_was_ahead() {
        let mut jumps = Jumps::default();
        jumps.record(top(1), top(40), Cause::Navigation);
        assert_eq!(jumps.back(top(40)), Some(top(1)));
        jumps.record(top(1), top(9), Cause::Navigation);
        assert!(!jumps.can_go_forward());
        assert_eq!(jumps.back(top(9)), Some(top(1)));
    }

    #[test]
    fn short_hops_are_not_recorded() {
        let mut jumps = Jumps::default();
        jumps.record(Mark { page: 3, y: 0.1 }, Mark { page: 3, y: 0.3 }, Cause::Navigation);
        assert!(!jumps.can_go_back());
        jumps.record(Mark { page: 3, y: 0.1 }, Mark { page: 3, y: 0.9 }, Cause::Navigation);
        assert!(jumps.can_go_back());
    }

    #[test]
    fn stepping_through_matches_records_where_it_began() {
        let mut jumps = Jumps::default();
        jumps.record(top(2), top(10), Cause::Find);
        jumps.record(top(10), top(20), Cause::Find);
        jumps.record(top(20), top(30), Cause::Find);
        assert_eq!(jumps.back(top(30)), Some(top(2)));
        assert!(!jumps.can_go_back());

        // Scrolling away between matches starts a new place to go back to.
        let mut jumps = Jumps::default();
        jumps.record(top(2), top(10), Cause::Find);
        jumps.record(top(50), top(20), Cause::Find);
        assert_eq!(jumps.back(top(20)), Some(top(50)));
        assert_eq!(jumps.back(top(50)), Some(top(2)));
    }

    #[test]
    fn a_first_match_already_on_screen_does_not_hide_where_stepping_began() {
        let mut jumps = Jumps::default();
        jumps.record(top(2), top(2), Cause::Find);
        assert!(!jumps.can_go_back());
        jumps.record(top(2), top(50), Cause::Find);
        jumps.record(top(50), top(80), Cause::Find);
        assert_eq!(jumps.back(top(80)), Some(top(2)));
        assert!(!jumps.can_go_back());
    }

    #[test]
    fn only_the_latest_places_are_kept() {
        let mut jumps = Jumps::default();
        for i in 0..MAX + 5 {
            jumps.record(top(i * 2), top(i * 2 + 2), Cause::Navigation);
        }
        assert_eq!(jumps.back.len(), MAX);
        assert_eq!(jumps.back[0], top(10));
    }
}
