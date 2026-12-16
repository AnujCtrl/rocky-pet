//! Speech-bubble placement for the shell: rocky-core's [`place_bubble_over`] (tail slid onto
//! the anchor when a screen edge pushes the box sideways, flipped below Rocky's feet when
//! there is no room above him), memoised so a bubble that follows a walking Rocky is not
//! re-rendered on every tick.
//!
//! Away from the work-area edges `place_bubble_over` is a pure translation: its image does
//! not depend on the anchor and its rectangle is `anchor - tail_tip`. [`BubblePlacer`]
//! renders that free image once per text and scale and only calls `place_bubble_over` for
//! real when the translated bubble would leave the work area. The tests check that every
//! placement is identical to calling it directly.

use rocky_core::gfx::{BubbleImage, place_bubble_over};
use rocky_core::{IRect, IVec2};

/// So far from any edge that the placement here is always the free one.
const FREE_ANCHOR: IVec2 = IVec2::new(1 << 20, 1 << 20);
const FREE_WORK: IRect = IRect::from_xywh(0, 0, 1 << 21, 1 << 21);

/// Which image the bubble window shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Shown {
    #[default]
    Nothing,
    /// The free image (tail centred, pointing down).
    Free,
    /// A placement pushed by an edge: tail slid sideways, or flipped below Rocky.
    Edge(BubbleImage),
}

/// One placement: what to draw and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed<'a> {
    pub image: &'a BubbleImage,
    /// Screen rectangle of the window (the size of `image.canvas`).
    pub rect: IRect,
    /// The image differs from the one placed before: present it, not just move.
    pub repaint: bool,
}

/// Places one bubble at a time, re-rendering only when its shape changes.
#[derive(Clone, Debug, Default)]
pub struct BubblePlacer {
    text: String,
    scale: u32,
    /// The free image of `text` at `scale`, rendered on first use.
    free: Option<BubbleImage>,
    shown: Shown,
}

impl BubblePlacer {
    /// Place `text` at integer `scale` with its tail on `anchor` (over Rocky's head or his
    /// raised claws; his feet are `span` px below it), inside `work`.
    pub fn place(
        &mut self,
        text: &str,
        scale: u32,
        anchor: IVec2,
        span: i32,
        work: IRect,
    ) -> Placed<'_> {
        if self.free.is_none() || text != self.text || scale != self.scale {
            text.clone_into(&mut self.text);
            self.scale = scale;
            self.free = None;
            self.shown = Shown::Nothing;
        }
        self.place_at(anchor, span, work)
    }

    /// The bubble last placed, moved to follow a new `anchor` (None before any `place`).
    pub fn follow(&mut self, anchor: IVec2, span: i32, work: IRect) -> Option<Placed<'_>> {
        self.free.as_ref()?;
        Some(self.place_at(anchor, span, work))
    }

    fn place_at(&mut self, anchor: IVec2, span: i32, work: IRect) -> Placed<'_> {
        let free = self.free.get_or_insert_with(|| {
            place_bubble_over(&self.text, self.scale, FREE_ANCHOR, span, FREE_WORK).image
        });
        let rect = IRect::from_pos_size(anchor - free.tail_tip, free.canvas.size());
        let (next, rect) = if work.contains_rect(&rect) {
            (Shown::Free, rect)
        } else {
            let p = place_bubble_over(&self.text, self.scale, anchor, span, work);
            (Shown::Edge(p.image), p.rect)
        };
        let repaint = next != self.shown;
        self.shown = next;
        let image = match &self.shown {
            Shown::Edge(image) => image,
            Shown::Free | Shown::Nothing => free,
        };
        Placed {
            image,
            rect,
            repaint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: IRect = IRect::from_xywh(0, 0, 1920, 1032);
    const TEXTS: [&str; 3] = [
        "Amaze!",
        "Hello! I am Rocky. Fist my bump!",
        "You are working long time. Drink water, friend. Rocky waits here, question?",
    ];

    /// Anchors across the side-edge bands (tail slides), the top band (bubble flips), the
    /// transitions into the open, and off-screen.
    const XS: [i32; 19] = [
        -40, 0, 5, 30, 70, 110, 150, 190, 230, 700, 1300, 1690, 1730, 1770, 1810, 1850, 1890, 1915,
        1960,
    ];
    const YS: [i32; 14] = [
        -30, 0, 15, 45, 75, 105, 135, 165, 200, 260, 400, 1000, 1032, 1070,
    ];

    /// His feet under a plain head anchor, and under a pair of raised claws (2x).
    const SPANS: [i32; 2] = [88, 160];

    /// The memo must never change where or what `place_bubble_over` draws.
    #[test]
    fn every_placement_matches_place_bubble_over() {
        for text in [TEXTS[0], TEXTS[2]] {
            for scale in 1..=3 {
                let mut placer = BubblePlacer::default();
                let (mut free, mut edge, mut flipped) = (0, 0, 0);
                for y in YS {
                    for x in XS {
                        let anchor = IVec2::new(x, y);
                        let span = SPANS[scale as usize % 2];
                        let want = place_bubble_over(text, scale, anchor, span, WORK);
                        let got = placer.place(text, scale, anchor, span, WORK);
                        assert_eq!(got.rect, want.rect, "{text:?} x{scale} at {anchor:?}");
                        assert_eq!(got.image, &want.image, "{text:?} x{scale} at {anchor:?}");
                        free += usize::from(placer.shown == Shown::Free);
                        edge += usize::from(placer.shown != Shown::Free);
                        flipped += usize::from(want.tail_up);
                    }
                }
                let what = format!("{text:?} x{scale}: free={free} edge={edge} flipped={flipped}");
                assert!(free > 0 && edge > flipped && flipped > 0, "{what}");
            }
        }
    }

    #[test]
    fn following_in_the_open_only_moves_the_window() {
        let mut placer = BubblePlacer::default();
        let first = placer.place(TEXTS[1], 2, IVec2::new(900, 700), SPANS[0], WORK);
        assert!(first.repaint, "the first placement paints");
        let image = first.image.clone();
        for dx in 1..40 {
            let p = placer
                .follow(IVec2::new(900 + dx * 3, 700), SPANS[0], WORK)
                .unwrap();
            assert!(!p.repaint, "dx={dx}");
            assert_eq!(p.image, &image);
            assert_eq!(
                p.rect.top_left(),
                IVec2::new(900 + dx * 3, 700) - image.tail_tip
            );
        }
        // Same text again: still no repaint.
        assert!(
            !placer
                .place(TEXTS[1], 2, IVec2::new(950, 700), SPANS[0], WORK)
                .repaint
        );
    }

    #[test]
    fn new_text_scale_or_shape_repaints() {
        let mut placer = BubblePlacer::default();
        assert!(
            placer
                .follow(IVec2::new(900, 700), SPANS[0], WORK)
                .is_none(),
            "nothing placed yet"
        );
        placer.place(TEXTS[0], 2, IVec2::new(900, 700), SPANS[0], WORK);
        assert!(
            placer
                .place(TEXTS[1], 2, IVec2::new(900, 700), SPANS[0], WORK)
                .repaint
        );
        assert!(
            placer
                .place(TEXTS[1], 3, IVec2::new(900, 700), SPANS[0], WORK)
                .repaint
        );
        // Up against the left edge the tail slides: a new shape.
        let p = placer.follow(IVec2::new(4, 700), SPANS[0], WORK).unwrap();
        assert!(p.repaint);
        assert!(WORK.contains_rect(&p.rect));
        // Near the top of the screen it flips below Rocky: another shape.
        let flipped = place_bubble_over(TEXTS[1], 3, IVec2::new(900, 10), SPANS[0], WORK);
        assert!(flipped.tail_up);
        let p = placer.follow(IVec2::new(900, 10), SPANS[0], WORK).unwrap();
        assert!(p.repaint);
        assert_eq!(p.image, &flipped.image);
        // Back in the open: the free image again.
        assert!(
            placer
                .follow(IVec2::new(900, 700), SPANS[0], WORK)
                .unwrap()
                .repaint
        );
        assert!(
            !placer
                .follow(IVec2::new(901, 700), SPANS[0], WORK)
                .unwrap()
                .repaint
        );
    }
}
