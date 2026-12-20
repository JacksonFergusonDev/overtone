//! Which hue the playing track's artwork and key ask for, and whether to show
//! it.

use overtone_core::model::TrackId;

/// Looking up a track's hue reads its file, which may be slow, so it happens
/// apart from everything else and the answer may come after the next track has
/// started.
#[derive(Debug, Default)]
pub struct Cover {
    on: bool,
    track: Option<TrackId>,
    hue: Option<f32>,
}

impl Cover {
    /// Turns the tint on or off, and returns the track to look up, if any.
    pub fn switch(&mut self, on: bool) -> Option<TrackId> {
        self.on = on;
        if !on {
            self.hue = None;
        }
        self.track.filter(|_| on)
    }

    /// Names the playing track. The last one's hue stays until this one's is
    /// found, so the picture eases from one to the other.
    pub fn begin(&mut self, track: Option<TrackId>) {
        self.track = track;
        if track.is_none() {
            self.hue = None;
        }
    }

    /// Whether `track`'s hue is worth looking up.
    pub fn wants(&self, track: TrackId) -> bool {
        self.on && self.track == Some(track)
    }

    /// Takes `track`'s hue, unless it came too late.
    pub fn found(&mut self, track: TrackId, hue: Option<f32>) {
        if self.wants(track) {
            self.hue = hue;
        }
    }

    /// The hue to lean toward now.
    pub const fn hue(&self) -> Option<f32> {
        self.hue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: TrackId = TrackId(1);
    const TWO: TrackId = TrackId(2);

    #[test]
    fn nothing_is_looked_up_while_it_is_off() {
        let mut cover = Cover::default();
        cover.begin(Some(ONE));
        assert!(!cover.wants(ONE));
        // Switching it on asks for the track that is already playing.
        assert_eq!(cover.switch(true), Some(ONE));
        assert!(cover.wants(ONE));
        cover.found(ONE, Some(0.5));
        assert_eq!(cover.hue(), Some(0.5));
        assert_eq!(cover.switch(false), None);
        assert_eq!(cover.hue(), None);
        // One still being looked up then is ignored.
        cover.found(ONE, Some(0.5));
        assert_eq!(cover.hue(), None);
    }

    #[test]
    fn a_late_answer_does_not_tint_the_next_track() {
        let mut cover = Cover::default();
        assert_eq!(cover.switch(true), None);
        cover.begin(Some(ONE));
        cover.found(ONE, Some(0.5));
        cover.begin(Some(TWO));
        assert_eq!(cover.hue(), Some(0.5), "it waits for the new one");
        assert!(!cover.wants(ONE));
        cover.found(ONE, Some(1.0));
        assert_eq!(cover.hue(), Some(0.5));
        // Grey artwork and no key.
        cover.found(TWO, None);
        assert_eq!(cover.hue(), None);
        cover.found(TWO, Some(2.0));
        cover.begin(None);
        assert_eq!(cover.hue(), None);
    }
}
