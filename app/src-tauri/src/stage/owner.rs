//! Who has the one native stage: the Visualizer view or the deck view.
//!
//! The two never show at once, but their requests can arrive out of order:
//! the page hides one and shows the other, and each command runs on a thread
//! of its own. So every request carries a claim, a number that only grows in
//! the page, and an older request never undoes a newer one.

use crate::ipc::StageArea;

/// A view that draws on the native stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Visualizer,
    Deck,
}

/// The newest place in the page each view has asked for. Requests are numbered
/// like claims, so one that is handled late doesn't move the picture back.
#[derive(Debug, Default)]
pub struct Places([Option<(u64, StageArea)>; 2]);

impl Places {
    /// A request without a number is the newest.
    pub fn note(&mut self, owner: Owner, number: Option<u64>, area: StageArea) {
        let held = &mut self.0[owner as usize];
        let number = number.unwrap_or_else(|| held.map_or(0, |(number, _)| number));
        if held.is_none_or(|(newest, _)| number >= newest) {
            *held = Some((number, area));
        }
    }

    pub fn newest(&self, owner: Owner) -> Option<StageArea> {
        self.0[owner as usize].map(|(_, area)| area)
    }
}

#[derive(Debug, Default)]
pub struct Arbiter {
    /// Who the stage was last given to, and with which claim.
    holder: Option<(Owner, u64)>,
    /// The newest claim heard from each owner.
    latest: [u64; 2],
}

impl Arbiter {
    /// `owner` asks for the stage. Returns the claim to hold it with, or
    /// nothing if this request is old news. A request without a claim is the
    /// newest.
    pub fn show(&mut self, owner: Owner, claim: Option<u64>) -> Option<u64> {
        let claim = self.claim(claim);
        if claim < self.latest[owner as usize] {
            return None;
        }
        self.latest[owner as usize] = claim;
        if self
            .holder
            .is_some_and(|(other, held)| other != owner && held > claim)
        {
            return None;
        }
        self.holder = Some((owner, claim));
        Some(claim)
    }

    /// Whether the stage is still `owner`'s from the request with `claim`.
    pub fn holds(&self, owner: Owner, claim: u64) -> bool {
        self.holder == Some((owner, claim))
    }

    /// Whether `owner` may move the picture: not while the other one has it.
    pub fn may_move(&self, owner: Owner) -> bool {
        self.holder.is_none_or(|(holder, _)| holder == owner)
    }

    /// `owner` gives the stage up. Returns whether the picture should go,
    /// which it shouldn't if the other one has it by now.
    pub fn hide(&mut self, owner: Owner, claim: Option<u64>) -> bool {
        let claim = self.claim(claim);
        if claim < self.latest[owner as usize] {
            return false;
        }
        self.latest[owner as usize] = claim;
        match self.holder {
            Some((holder, _)) if holder != owner => false,
            _ => {
                self.holder = None;
                true
            }
        }
    }

    fn claim(&self, claim: Option<u64>) -> u64 {
        claim.unwrap_or_else(|| self.latest[0].max(self.latest[1]))
    }
}

#[cfg(test)]
mod tests {
    use super::Owner::{Deck, Visualizer};
    use super::*;

    #[test]
    fn the_stage_passes_from_one_view_to_the_other_and_back() {
        let mut stage = Arbiter::default();
        assert_eq!(stage.show(Visualizer, Some(1)), Some(1));
        assert!(stage.hide(Visualizer, Some(2)));
        assert_eq!(stage.show(Deck, Some(3)), Some(3));
        assert!(stage.holds(Deck, 3));
        assert!(!stage.may_move(Visualizer));
        assert!(stage.hide(Deck, Some(4)));
        assert_eq!(stage.show(Visualizer, Some(5)), Some(5));
    }

    #[test]
    fn a_late_hide_leaves_the_other_views_picture() {
        let mut stage = Arbiter::default();
        stage.show(Visualizer, Some(1));
        assert_eq!(stage.show(Deck, Some(3)), Some(3));
        assert!(!stage.hide(Visualizer, Some(2)));
        assert!(stage.holds(Deck, 3));
    }

    #[test]
    fn a_show_that_arrives_after_its_views_hide_does_nothing() {
        let mut stage = Arbiter::default();
        assert!(stage.hide(Deck, Some(2)));
        assert_eq!(stage.show(Deck, Some(1)), None);
    }

    #[test]
    fn a_hide_during_a_slow_start_is_noticed() {
        let mut stage = Arbiter::default();
        let claim = stage.show(Deck, Some(1)).unwrap();
        assert!(stage.hide(Deck, Some(2)));
        assert!(!stage.holds(Deck, claim));
    }

    #[test]
    fn an_older_view_cannot_take_the_stage_back() {
        let mut stage = Arbiter::default();
        stage.show(Deck, Some(5));
        assert_eq!(stage.show(Visualizer, Some(4)), None);
        assert!(stage.holds(Deck, 5));
    }

    #[test]
    fn a_show_handled_after_a_later_move_keeps_the_moves_place() {
        let area = |y| StageArea {
            x: 0.0,
            y,
            width: 600.0,
            height: 280.0,
            page_height: 560.0,
        };
        let mut places = Places::default();
        // The move, asked for second, gets there first.
        places.note(Deck, Some(2), area(-40.0));
        places.note(Deck, Some(1), area(0.0));
        assert_eq!(places.newest(Deck), Some(area(-40.0)));
        assert_eq!(places.newest(Visualizer), None);
        places.note(Deck, None, area(5.0));
        assert_eq!(places.newest(Deck), Some(area(5.0)));
    }

    #[test]
    fn requests_without_a_claim_are_the_newest() {
        let mut stage = Arbiter::default();
        stage.show(Visualizer, Some(100));
        assert!(stage.hide(Visualizer, None));
        assert!(stage.show(Deck, None).is_some());
    }
}
