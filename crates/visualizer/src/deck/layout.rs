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
/// With captions, a picture at least this wide for its height has them beside
/// the hardware, in margins of at least this many design units each. A
/// narrower one gives them a strip below. Both are in proportion, so that the
/// layout still scales evenly.
const CAPTION_MARGIN: f32 = 260.0;
const CAPTION_STRIP: f32 = 0.19;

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
/// Tall enough for 11 px text in the smallest deck view.
const LABEL_HEIGHT: f32 = 19.0;
/// Taller under a caption strip, which makes everything smaller.
const STRIPPED_LABEL_HEIGHT: f32 = 22.0;
/// Where the shader puts the middle of the badge behind a deck's letter, from
/// its panel's top left corner, and the size of the letter's label.
const BADGE_CENTER: f32 = 30.0;
const LETTER: f32 = 44.0;
/// Gap between a knob and its label, clear of the tick ring.
const LABEL_GAP: f32 = 9.0;

/// The controls of one deck, left to right from its panel.
fn deck_items(
    side: DeckSide,
    panel_x: f32,
    label_height: f32,
    items: &mut Vec<(DeckSide, DeckControl, Area, Option<Area>)>,
) {
    use DeckControl::{Loop, Platter, Tempo};
    // The platter's label is the deck's letter.
    items.push((
        side,
        Platter,
        [panel_x + 12.0, 148.0, 256.0, 256.0],
        Some([
            panel_x + BADGE_CENTER - LETTER * 0.5,
            PANEL_A[1] + BADGE_CENTER - LETTER * 0.5,
            LETTER,
            LETTER,
        ]),
    ));
    items.push((
        side,
        Loop,
        [panel_x + 160.0, 20.0, 132.0, 52.0],
        Some([panel_x + 160.0, 74.0, 132.0, label_height]),
    ));
    items.push((
        side,
        Tempo,
        [panel_x + 274.0, 160.0, 28.0, 210.0],
        // Wider than the slider: in far enough that the word stays on the deck.
        Some([panel_x + 214.0, 126.0, 90.0, label_height]),
    ));
}

/// The mixer channel of one deck: its EQ column nearer the middle, and its
/// sends and fader outside.
fn channel_items(
    side: DeckSide,
    outer: f32,
    inner: f32,
    label_height: f32,
    items: &mut Vec<(DeckSide, DeckControl, Area, Option<Area>)>,
) {
    use DeckControl::{Echo, Fader, Filter, High, Low, Mid, Reverb};
    let knob = |x: f32, y: f32, r: f32| {
        (
            [x - r, y - r, 2.0 * r, 2.0 * r],
            [x - 40.0, y + r + LABEL_GAP, 80.0, label_height],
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
    // Below the reverb's label by enough for a ring around the fader.
    items.push((side, Fader, [outer - 19.0, 212.0, 38.0, 178.0], None));
}

/// Where the hardware goes in a picture: its scale, its top left corner, and
/// the room left for captions.
fn fit(width: f32, height: f32, captions: bool) -> (f32, f32, f32, Vec<LayoutRect>) {
    let width = width.max(0.0);
    let height = height.max(0.0);
    let beside = width * HEIGHT >= (WIDTH + 2.0 * CAPTION_MARGIN) * height;
    let strip = if captions && !beside {
        height * CAPTION_STRIP
    } else {
        0.0
    };
    let room = height - strip;
    let scale = (width / WIDTH).min(room / HEIGHT);
    let left = (width - WIDTH * scale) * 0.5;
    let top = (room - HEIGHT * scale) * 0.5;
    let margins = if strip > 0.0 {
        vec![LayoutRect {
            x: 0.0,
            y: room,
            width,
            height: strip,
        }]
    } else {
        [0.0, width - left]
            .map(|x| LayoutRect {
                x,
                y: 0.0,
                width: left,
                height,
            })
            .to_vec()
    };
    (scale, left, top, margins)
}

/// The layout of a picture of `width` × `height`. With `captions`, it keeps
/// room for text about the controls, which [`DeckLayout::margins`] reports.
pub fn layout(width: f32, height: f32, captions: bool) -> DeckLayout {
    let (scale, left, top, margins) = fit(width, height, captions);
    let place = |[x, y, w, h]: Area| LayoutRect {
        x: left + x * scale,
        y: top + y * scale,
        width: w * scale,
        height: h * scale,
    };

    // A caption strip is the only margin that takes height from the hardware.
    let label_height = if margins.len() == 1 {
        STRIPPED_LABEL_HEIGHT
    } else {
        LABEL_HEIGHT
    };
    let mut items = Vec::new();
    deck_items(DeckSide::A, PANEL_A[0], label_height, &mut items);
    channel_items(DeckSide::A, 366.0, 446.0, label_height, &mut items);
    channel_items(DeckSide::B, 634.0, 554.0, label_height, &mut items);
    deck_items(DeckSide::B, PANEL_B[0], label_height, &mut items);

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
        margins,
    }
}

/// Design units to picture pixels in the [`layout`] of this picture.
pub fn scale(width: f32, height: f32, captions: bool) -> f32 {
    fit(width, height, captions).0.max(0.0)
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
        let layout = layout(1000.0, 450.0, false);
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
        for ((width, height), captions) in SIZES.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            let layout = layout(width, height, captions);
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
        let wide = layout(2200.0, 600.0, false);
        assert!(wide.margins.iter().all(|margin| margin.width > 400.0));
    }

    #[test]
    fn scaling_the_picture_scales_the_layout() {
        // The page asks in CSS pixels and the renderer in device pixels.
        let (css, device) = (
            layout(626.0, 280.0, false),
            layout(626.0 * 2.0, 280.0 * 2.0, false),
        );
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
        let layout = layout(626.0, 280.0, false);
        for item in &layout.controls {
            if matches!(
                item.id.control,
                DeckControl::High | DeckControl::Mid | DeckControl::Low | DeckControl::Filter
            ) {
                assert!(item.rect.width >= 36.0, "{}", item.rect.width);
            }
        }
    }

    #[test]
    fn captions_get_a_strip_below_only_where_the_sides_are_narrow() {
        let narrow = layout(626.0, 280.0, true);
        assert_eq!(narrow.margins.len(), 1);
        let strip = narrow.margins[0];
        assert!(strip.height > 40.0 && (strip.y + strip.height - 280.0).abs() < 1e-3);
        assert!(narrow.panels.iter().all(|panel| !overlap(strip, *panel)));

        let wide = layout(1600.0, 400.0, true);
        assert_eq!(wide, layout(1600.0, 400.0, false));
        assert_eq!(wide.margins.len(), 2);
        assert!(wide.margins[0].width > 200.0);
    }

    #[test]
    fn labels_have_room_for_readable_text_in_the_smallest_window() {
        for (height, captions) in [(280.0, false), (280.0, true), (283.0, true)] {
            let labels = layout(618.0, height, captions).controls.into_iter();
            for label in labels.filter_map(|item| item.label) {
                assert!(label.height >= 11.0, "{} {captions}", label.height);
            }
        }
    }

    #[test]
    fn words_wider_than_their_controls_stay_on_the_hardware() {
        // The smallest deck view, with captions. About 7.5 px a capital at 11 px.
        let (width, height) = (618.0, 280.0);
        let unit = scale(width, height, true);
        let layout = layout(width, height, true);
        let find = |control| {
            layout
                .controls
                .iter()
                .find(|item| item.id.control == control)
                .expect("a control")
        };
        for (control, letters) in [(DeckControl::Tempo, 5.0), (DeckControl::Reverb, 6.0)] {
            let label = find(control).label.expect("a label");
            let middle = label.x + label.width * 0.5;
            let half = letters * 7.5 * 0.5;
            assert!(
                layout.panels.iter().any(|panel| middle - half >= panel.x
                    && middle + half <= panel.x + panel.width),
                "{control:?}"
            );
        }
        // A ring stands 3 px off its control.
        let reverb = find(DeckControl::Reverb).label.expect("a label");
        let fader = find(DeckControl::Fader).rect;
        assert!(fader.y - 3.0 >= reverb.y + reverb.height, "{unit}");
    }

    /// The page's tests place captions in these, and check that the mock's
    /// stand-in for `deck_layout` agrees with them.
    #[test]
    fn the_caption_layouts_the_page_tests_are_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/src/dev/deckCaptionLayouts.json"
        );
        // The smallest window, the default, a large one, and one with sides.
        let layouts: Vec<_> = [
            (618.0, 282.0),
            (1028.0, 285.0),
            (1348.0, 485.0),
            (1600.0, 300.0),
        ]
        .into_iter()
        .map(|(width, height)| {
            serde_json::json!({
                "width": width,
                "height": height,
                "layout": layout(width, height, true),
            })
        })
        .collect();
        let text = serde_json::to_string_pretty(&layouts).expect("JSON") + "\n";
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(path, &text).expect("written");
        }
        let made: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("the fixture"))
                .expect("JSON");
        assert_eq!(stored, made, "run again with UPDATE_FIXTURES=1");
    }

    #[test]
    fn a_deck_letter_is_centered_on_its_badge() {
        let shader = include_str!("../shaders/deck.wgsl");
        assert!(shader.contains(&format!("const BADGE_CENTER: f32 = {BADGE_CENTER:?};")));
        let layout = layout(WIDTH, HEIGHT, false);
        let letters = layout
            .controls
            .iter()
            .filter(|item| item.id.control == DeckControl::Platter);
        for (item, panel) in letters.zip([layout.panels[0], layout.panels[2]]) {
            let label = item.label.expect("the letter");
            assert_eq!(label.x + label.width * 0.5, panel.x + BADGE_CENTER);
            assert_eq!(label.y + label.height * 0.5, panel.y + BADGE_CENTER);
        }
    }

    /// The development mock scales this to stand in for `deck_layout`.
    #[test]
    fn the_mock_backends_layout_is_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/src/dev/deckLayout.json"
        );
        let made = serde_json::to_string_pretty(&layout(WIDTH, HEIGHT, false)).expect("JSON");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(path, made.clone() + "\n").expect("written");
        }
        let made: serde_json::Value = serde_json::from_str(&made).expect("JSON");
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("the fixture"))
                .expect("JSON");
        assert_eq!(stored, made, "run again with UPDATE_FIXTURES=1");
    }
}
