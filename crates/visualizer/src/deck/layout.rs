//! Where everything in the deck view goes. The one source of truth for the
//! GPU picture and for the text labels the page lays over it.
//!
//! The hardware is designed in units of a `1000 × 450` picture, scaled evenly
//! to fit and centered, so the layout of a picture `k` times larger is `k`
//! times this one. The page asks in CSS pixels, the renderer in real ones.

use overtone_model::{
    DeckControl, DeckControlId, DeckLayout, DeckLayoutItem, DeckSide, LayoutRect,
};

const WIDTH: f32 = 1000.0;
const HEIGHT: f32 = 450.0;

/// A rectangle in design units.
type Area = [f32; 4];

const PANEL_A: Area = [6.0, 6.0, 308.0, 438.0];
const MIXER: Area = [320.0, 6.0, 360.0, 438.0];
const PANEL_B: Area = [686.0, 6.0, 308.0, 438.0];

/// A knob's radius, and the vertical pitch of the EQ column.
const EQ_RADIUS: f32 = 30.0;
const EQ_PITCH: f32 = 96.0;
const EQ_TOP: f32 = 50.0;
const SEND_RADIUS: f32 = 27.0;
const LABEL_HEIGHT: f32 = 18.0;
/// Gap between a knob and its label, clear of the tick ring.
const LABEL_GAP: f32 = 9.0;

/// The controls of one deck, left to right from its panel.
fn deck_items(
    side: DeckSide,
    panel_x: f32,
    items: &mut Vec<(DeckSide, DeckControl, Area, Option<Area>)>,
) {
    use DeckControl::{Loop, Platter, Tempo};
    // The platter's label is the deck's letter.
    items.push((
        side,
        Platter,
        [panel_x + 12.0, 148.0, 256.0, 256.0],
        Some([panel_x + 14.0, 14.0, 44.0, 44.0]),
    ));
    items.push((
        side,
        Loop,
        [panel_x + 160.0, 20.0, 132.0, 52.0],
        Some([panel_x + 160.0, 74.0, 132.0, LABEL_HEIGHT]),
    ));
    items.push((
        side,
        Tempo,
        [panel_x + 274.0, 160.0, 28.0, 210.0],
        Some([panel_x + 248.0, 126.0, 58.0, LABEL_HEIGHT]),
    ));
}

/// The mixer channel of one deck: its EQ column nearer the middle, and its
/// sends and fader outside.
fn channel_items(
    side: DeckSide,
    outer: f32,
    inner: f32,
    items: &mut Vec<(DeckSide, DeckControl, Area, Option<Area>)>,
) {
    use DeckControl::{Echo, Fader, Filter, High, Low, Mid, Reverb};
    let knob = |x: f32, y: f32, r: f32| {
        (
            [x - r, y - r, 2.0 * r, 2.0 * r],
            [x - 36.0, y + r + LABEL_GAP, 72.0, LABEL_HEIGHT],
        )
    };
    let mut y = EQ_TOP;
    for control in [High, Mid, Low, Filter] {
        let (rect, label) = knob(inner, y, EQ_RADIUS);
        items.push((side, control, rect, Some(label)));
        y += EQ_PITCH;
    }
    let mut y = EQ_TOP;
    for control in [Echo, Reverb] {
        let (rect, label) = knob(outer, y, SEND_RADIUS);
        items.push((side, control, rect, Some(label)));
        y += EQ_PITCH;
    }
    items.push((side, Fader, [outer - 19.0, 204.0, 38.0, 184.0], None));
}

/// The layout of a picture of `width` × `height`.
pub fn layout(width: f32, height: f32) -> DeckLayout {
    let width = width.max(0.0);
    let height = height.max(0.0);
    let scale = (width / WIDTH).min(height / HEIGHT);
    let left = (width - WIDTH * scale) * 0.5;
    let top = (height - HEIGHT * scale) * 0.5;
    let place = |[x, y, w, h]: Area| LayoutRect {
        x: left + x * scale,
        y: top + y * scale,
        width: w * scale,
        height: h * scale,
    };

    let mut items = Vec::new();
    deck_items(DeckSide::A, PANEL_A[0], &mut items);
    channel_items(DeckSide::A, 362.0, 446.0, &mut items);
    channel_items(DeckSide::B, 638.0, 554.0, &mut items);
    deck_items(DeckSide::B, PANEL_B[0], &mut items);

    let mut controls: Vec<_> = items
        .into_iter()
        .map(|(deck, control, rect, label)| DeckLayoutItem {
            id: DeckControlId {
                deck: Some(deck),
                control,
            },
            rect: place(rect),
            label: label.map(place),
        })
        .collect();
    controls.push(DeckLayoutItem {
        id: DeckControlId {
            deck: None,
            control: DeckControl::Crossfader,
        },
        rect: place([410.0, 404.0, 180.0, 30.0]),
        label: None,
    });

    DeckLayout {
        panels: [PANEL_A, MIXER, PANEL_B].map(place).to_vec(),
        controls,
        margins: vec![
            LayoutRect {
                x: 0.0,
                y: 0.0,
                width: left,
                height,
            },
            LayoutRect {
                x: width - left,
                y: 0.0,
                width: left,
                height,
            },
        ],
    }
}

/// Design units to picture pixels for a picture of this size.
pub fn scale(width: f32, height: f32) -> f32 {
    (width / WIDTH).min(height / HEIGHT).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The deck area of the smallest window, a default window, and large ones.
    const SIZES: [(f32, f32); 5] = [
        (626.0, 280.0),
        (620.0, 220.0),
        (1060.0, 380.0),
        (1600.0, 900.0),
        (2200.0, 600.0),
    ];

    fn overlap(a: LayoutRect, b: LayoutRect) -> bool {
        a.x < b.x + b.width - 1e-3
            && b.x < a.x + a.width - 1e-3
            && a.y < b.y + b.height - 1e-3
            && b.y < a.y + a.height - 1e-3
    }

    fn inside(a: LayoutRect, b: LayoutRect) -> bool {
        a.x >= b.x - 1e-3
            && a.y >= b.y - 1e-3
            && a.x + a.width <= b.x + b.width + 1e-3
            && a.y + a.height <= b.y + b.height + 1e-3
    }

    #[test]
    fn every_control_of_each_deck_is_there_once() {
        let layout = layout(1000.0, 450.0);
        for control in DeckControl::ALL {
            let decks: Vec<_> = layout
                .controls
                .iter()
                .filter(|item| item.id.control == control)
                .map(|item| item.id.deck)
                .collect();
            if control == DeckControl::Crossfader {
                assert_eq!(decks, [None]);
            } else {
                assert_eq!(decks.len(), 2, "{control:?}");
                assert!(decks.contains(&Some(DeckSide::A)) && decks.contains(&Some(DeckSide::B)));
            }
        }
    }

    #[test]
    fn nothing_overlaps_and_everything_is_in_bounds() {
        for (width, height) in SIZES {
            let layout = layout(width, height);
            let picture = LayoutRect {
                x: 0.0,
                y: 0.0,
                width,
                height,
            };
            let mut rects = Vec::new();
            for item in &layout.controls {
                rects.push((item.id, "control", item.rect));
                rects.extend(item.label.map(|label| (item.id, "label", label)));
            }
            for (i, (id, what, rect)) in rects.iter().enumerate() {
                assert!(inside(*rect, picture), "{id:?} {what} at {width}x{height}");
                assert!(
                    layout.panels.iter().any(|panel| inside(*rect, *panel)),
                    "{id:?} {what} leaves its panel"
                );
                for (other, whose, against) in &rects[i + 1..] {
                    assert!(
                        !overlap(*rect, *against),
                        "{id:?} {what} overlaps {other:?} {whose} at {width}x{height}"
                    );
                }
            }
            for margin in &layout.margins {
                assert!(layout.panels.iter().all(|panel| !overlap(*margin, *panel)));
            }
        }
    }

    #[test]
    fn a_wide_picture_has_side_margins_for_captions() {
        let wide = layout(2200.0, 600.0);
        assert!(wide.margins.iter().all(|margin| margin.width > 400.0));
    }

    #[test]
    fn scaling_the_picture_scales_the_layout() {
        // The page asks in CSS pixels and the renderer in device pixels.
        let (css, device) = (layout(626.0, 280.0), layout(626.0 * 2.0, 280.0 * 2.0));
        for (a, b) in css.controls.iter().zip(&device.controls) {
            for (a, b) in [
                (a.rect, b.rect),
                (a.label.unwrap_or(a.rect), b.label.unwrap_or(b.rect)),
            ] {
                assert!((a.x * 2.0 - b.x).abs() < 1e-2 && (a.width * 2.0 - b.width).abs() < 1e-2);
                assert!((a.y * 2.0 - b.y).abs() < 1e-2 && (a.height * 2.0 - b.height).abs() < 1e-2);
            }
        }
    }

    #[test]
    fn knobs_stay_readable_in_the_smallest_window() {
        let layout = layout(626.0, 280.0);
        for item in &layout.controls {
            if matches!(
                item.id.control,
                DeckControl::High | DeckControl::Mid | DeckControl::Low | DeckControl::Filter
            ) {
                assert!(item.rect.width >= 36.0, "{}", item.rect.width);
            }
        }
    }
}
