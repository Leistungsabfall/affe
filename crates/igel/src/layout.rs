//! Geometry and the space-distribution algorithm behind [`HSplit`](crate::widget::HSplit) and
//! [`VSplit`](crate::widget::VSplit).
//!
//! Everything here is a pure function of numbers, so it is tested without a terminal:
//!
//! - [`Rect`] (defined in [`crate::buffer`], extended here with the helpers layout needs);
//! - [`Axis`] and [`Dimension`], the `min / preferred / max / weight` size hint modelled on
//!   prompt_toolkit's `Dimension`;
//! - [`distribute`], which divides a length among children, and [`split_rect`], which turns the
//!   resulting sizes into rectangles;
//! - [`center_in`] and [`anchor_popup`], the placement rules of the float layer.
//!
//! # How space is divided
//!
//! [`distribute`] works in three phases, like prompt_toolkit's `_divide_heights`:
//!
//! 1. every child gets its `min`;
//! 2. children grow towards their `preferred` size, sharing equally (one cell at a time round-robin
//!    when the space runs out);
//! 3. space still left is shared among the children with a non-zero `weight`, proportionally to the
//!    weights (exactly, using the largest-remainder method) and never beyond a child's `max`; space
//!    nobody can take stays unused.
//!
//! If even the minimums do not fit (a tiny terminal) they are granted in order until the space runs
//! out: later children shrink to zero first. Nothing here can panic or overflow, whatever the input.

use crate::buffer::Rect;

/// A direction in the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Along the columns: widths.
    Horizontal,
    /// Along the rows: heights.
    Vertical,
}

impl Axis {
    /// The other axis.
    pub const fn cross(self) -> Axis {
        match self {
            Axis::Horizontal => Axis::Vertical,
            Axis::Vertical => Axis::Horizontal,
        }
    }
}

/// How much room a widget wants along one [`Axis`].
///
/// - `min`: the size it needs at least (granted first);
/// - `preferred`: the size it would like (granted second);
/// - `max`: the size it never grows beyond;
/// - `weight`: its share of any space left after every child reached its preferred size (`0` means
///   the child never grows past `preferred`).
///
/// Construct it with [`Dimension::fixed`], [`Dimension::fill`], [`Dimension::weighted`],
/// [`Dimension::range`], [`Dimension::at_least`], [`Dimension::at_most`], or
/// [`Dimension::preferred`], or with [`Dimension::new`] for full control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Dimension {
    /// The smallest acceptable size.
    pub min: u16,
    /// The size wanted when there is room.
    pub preferred: u16,
    /// The largest useful size.
    pub max: u16,
    /// The share of leftover space.
    pub weight: u16,
}

impl Dimension {
    /// A size hint with every field given; inconsistent values are repaired (`max >= min`,
    /// `preferred` between them).
    pub const fn new(min: u16, preferred: u16, max: u16, weight: u16) -> Dimension {
        let max = if max < min { min } else { max };
        let preferred = if preferred < min {
            min
        } else if preferred > max {
            max
        } else {
            preferred
        };
        Dimension {
            min,
            preferred,
            max,
            weight,
        }
    }

    /// Exactly `n` cells (a fixed-size child).
    pub const fn fixed(n: u16) -> Dimension {
        Dimension::new(n, n, n, 0)
    }

    /// Any size; shares leftover space equally with other `fill` children.
    pub const fn fill() -> Dimension {
        Dimension::weighted(1)
    }

    /// Any size; shares leftover space in proportion `weight` (`weighted(2)` gets twice as much as
    /// `fill()`).
    pub const fn weighted(weight: u16) -> Dimension {
        Dimension::new(0, 0, u16::MAX, weight)
    }

    /// Between `min` and `max` cells: starts at `min` and grows (weight 1) up to `max`.
    pub const fn range(min: u16, max: u16) -> Dimension {
        Dimension::new(min, min, max, 1)
    }

    /// At least `min` cells, growing without limit (weight 1).
    pub const fn at_least(min: u16) -> Dimension {
        Dimension::new(min, min, u16::MAX, 1)
    }

    /// Up to `max` cells, preferring to be small, growing only with leftover space (weight 1).
    pub const fn at_most(max: u16) -> Dimension {
        Dimension::new(0, 0, max, 1)
    }

    /// Wants `n` cells but can give them up (`min` 0) and can grow (weight 1).
    pub const fn preferred(n: u16) -> Dimension {
        Dimension::new(0, n, u16::MAX, 1)
    }

    /// The hint of something that takes no space at all.
    pub const fn zero() -> Dimension {
        Dimension::fixed(0)
    }

    /// The size a float of this dimension gets when there is `available` room: the preferred size
    /// limited to `available`.
    pub const fn clamp_preferred(self, available: u16) -> u16 {
        if self.preferred < available {
            self.preferred
        } else {
            available
        }
    }

    /// The hint of children placed one after another along the axis: sizes add up; the weight is
    /// the largest one (so a container with a `fill` child is itself greedy).
    pub fn sum<I: IntoIterator<Item = Dimension>>(dims: I) -> Dimension {
        let mut out = Dimension::zero();
        for d in dims {
            out.min = out.min.saturating_add(d.min);
            out.preferred = out.preferred.saturating_add(d.preferred);
            out.max = out.max.saturating_add(d.max);
            out.weight = out.weight.max(d.weight);
        }
        out
    }

    /// The hint of children placed side by side across the axis: the largest of each field.
    pub fn largest<I: IntoIterator<Item = Dimension>>(dims: I) -> Dimension {
        let mut out = Dimension::zero();
        for d in dims {
            out.min = out.min.max(d.min);
            out.preferred = out.preferred.max(d.preferred);
            out.max = out.max.max(d.max);
            out.weight = out.weight.max(d.weight);
        }
        out
    }
}

impl Default for Dimension {
    fn default() -> Self {
        Dimension::fill()
    }
}

impl Rect {
    /// A rectangle at the origin.
    pub const fn from_size(width: u16, height: u16) -> Rect {
        Rect::new(0, 0, width, height)
    }

    /// The column just past the right edge (as `u32`: it can be 65 536).
    pub const fn right(self) -> u32 {
        self.x as u32 + self.width as u32
    }

    /// The row just past the bottom edge.
    pub const fn bottom(self) -> u32 {
        self.y as u32 + self.height as u32
    }

    /// Whether the rectangle covers no cell.
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Whether the cell `(x, y)` is inside.
    pub const fn contains(self, x: u16, y: u16) -> bool {
        x >= self.x && y >= self.y && (x as u32) < self.right() && (y as u32) < self.bottom()
    }

    /// Whether `other` lies completely inside `self` (an empty `other` is inside anything that
    /// contains its origin).
    pub const fn contains_rect(self, other: Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    /// The extent along `axis`.
    pub const fn extent(self, axis: Axis) -> u16 {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }

    /// Shrinks the rectangle by `n` cells on every side (to an empty rectangle if it is too
    /// small).
    pub fn inset(self, n: u16) -> Rect {
        let w = self.width.saturating_sub(n.saturating_mul(2));
        let h = self.height.saturating_sub(n.saturating_mul(2));
        if w == 0 || h == 0 {
            return Rect::new(self.x, self.y, 0, 0);
        }
        Rect::new(self.x + n, self.y + n, w, h)
    }
}

/// Divides `total` cells among children with the given size hints. Returns one size per child.
///
/// See the [module documentation](self) for the phases. The sum of the result never exceeds
/// `total`; without enough room for the minimums, earlier children are served first.
pub fn distribute(total: u16, dims: &[Dimension]) -> Vec<u16> {
    let dims: Vec<Dimension> = dims
        .iter()
        .map(|d| Dimension::new(d.min, d.preferred, d.max, d.weight))
        .collect();
    let mut sizes = vec![0u16; dims.len()];
    let mut remaining = u32::from(total);

    // Phase 1: minimums, in order.
    for (size, d) in sizes.iter_mut().zip(&dims) {
        let grant = u32::from(d.min).min(remaining);
        *size = grant as u16;
        remaining -= grant;
    }
    if remaining == 0 {
        return sizes;
    }

    // Phase 2: grow towards the preferred sizes, sharing equally.
    loop {
        let hungry: Vec<usize> = (0..dims.len())
            .filter(|&i| sizes[i] < dims[i].preferred)
            .collect();
        if hungry.is_empty() || remaining == 0 {
            break;
        }
        let share = remaining / hungry.len() as u32;
        if share == 0 {
            // Fewer cells than hungry children: the first ones get one each.
            for &i in hungry.iter().take(remaining as usize) {
                sizes[i] += 1;
            }
            return sizes;
        }
        for &i in &hungry {
            let want = u32::from(dims[i].preferred - sizes[i]);
            let grant = want.min(share);
            sizes[i] += grant as u16;
            remaining -= grant;
        }
    }
    if remaining == 0 {
        return sizes;
    }

    // Phase 3: leftover space by weight, never past `max`.
    while remaining > 0 {
        let growing: Vec<usize> = (0..dims.len())
            .filter(|&i| dims[i].weight > 0 && sizes[i] < dims[i].max)
            .collect();
        if growing.is_empty() {
            break;
        }
        let total_weight: u64 = growing.iter().map(|&i| u64::from(dims[i].weight)).sum();
        let mut shares: Vec<(usize, u64, u64)> = growing
            .iter()
            .map(|&i| {
                let numerator = u64::from(remaining) * u64::from(dims[i].weight);
                (i, numerator / total_weight, numerator % total_weight)
            })
            .collect();
        // Hand the cells lost to rounding to the largest remainders (ties: earlier children).
        let given: u64 = shares.iter().map(|s| s.1).sum();
        let mut extra = u64::from(remaining) - given;
        let mut by_remainder: Vec<usize> = (0..shares.len()).collect();
        by_remainder.sort_by(|&a, &b| shares[b].2.cmp(&shares[a].2).then(a.cmp(&b)));
        for &k in &by_remainder {
            if extra == 0 {
                break;
            }
            shares[k].1 += 1;
            extra -= 1;
        }
        let mut capped = false;
        for (i, share, _) in shares {
            let room = u64::from(dims[i].max - sizes[i]);
            let grant = share.min(room);
            capped |= share > room;
            sizes[i] += grant as u16;
            remaining -= grant as u32;
        }
        if !capped {
            break;
        }
    }
    sizes
}

/// Places consecutive slices of `sizes` along `axis` inside `area`, each spanning the full cross
/// extent. Slices that would start outside the area are empty.
pub fn split_rect(area: Rect, axis: Axis, sizes: &[u16]) -> Vec<Rect> {
    let mut offset = 0u32;
    sizes
        .iter()
        .map(|&size| {
            let size = u32::from(size).min(u32::from(area.extent(axis)).saturating_sub(offset));
            let rect = match axis {
                Axis::Horizontal => Rect::new(
                    area.x.saturating_add(offset as u16),
                    area.y,
                    size as u16,
                    area.height,
                ),
                Axis::Vertical => Rect::new(
                    area.x,
                    area.y.saturating_add(offset as u16),
                    area.width,
                    size as u16,
                ),
            };
            offset += size;
            rect
        })
        .collect()
}

/// A `width × height` rectangle centred in `outer` (the size is limited to `outer`'s).
pub fn center_in(outer: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(outer.width);
    let h = height.min(outer.height);
    Rect::new(
        outer.x + (outer.width - w) / 2,
        outer.y + (outer.height - h) / 2,
        w,
        h,
    )
}

/// Places a popup of `size` next to the cell `anchor` (usually the text cursor), inside `bounds`.
///
/// The popup normally starts on the row below the anchor and at its column. It is **flipped above**
/// the anchor when it does not fit below and there is more room above, and shifted left when it
/// would stick out of the right edge. A popup that fits on neither side is shortened to the larger
/// side. The result is always inside `bounds` and never covers the anchor row unless `bounds` is a
/// single row.
pub fn anchor_popup(anchor: (u16, u16), size: (u16, u16), bounds: Rect) -> Rect {
    if bounds.is_empty() {
        return Rect::new(bounds.x, bounds.y, 0, 0);
    }
    let width = size.0.min(bounds.width);
    // Keep the anchor inside the bounds so that "below" and "above" make sense.
    let ax = anchor.0.clamp(bounds.x, (bounds.right() - 1) as u16);
    let ay = anchor.1.clamp(bounds.y, (bounds.bottom() - 1) as u16);

    let x = if u32::from(ax) + u32::from(width) > bounds.right() {
        (bounds.right() - u32::from(width)) as u16
    } else {
        ax
    };

    let below = (bounds.bottom() - u32::from(ay) - 1) as u16; // rows under the anchor row
    let above = ay - bounds.y; // rows over the anchor row
    let want = size.1;
    let (y, height) = if want <= below || below >= above {
        let h = want.min(below);
        (ay.saturating_add(1), h)
    } else {
        let h = want.min(above);
        (ay - h, h)
    };
    if height == 0 && bounds.height == 1 {
        // A one-row screen: nothing fits; cover the anchor row rather than lie about the bounds.
        return Rect::new(x, bounds.y, width, want.min(1));
    }
    Rect::new(x, y, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn d(min: u16, pref: u16, max: u16, weight: u16) -> Dimension {
        Dimension::new(min, pref, max, weight)
    }

    #[test]
    fn new_repairs_inconsistent_values() {
        assert_eq!(d(5, 2, 3, 1), d(5, 5, 5, 1));
        assert_eq!(d(0, 9, 4, 1), d(0, 4, 4, 1));
    }

    #[test]
    fn fixed_and_fill_share_a_row() {
        let sizes = distribute(
            10,
            &[Dimension::fixed(1), Dimension::fill(), Dimension::fixed(2)],
        );
        assert_eq!(sizes, vec![1, 7, 2]);
    }

    #[test]
    fn weights_divide_leftover_exactly() {
        let sizes = distribute(12, &[Dimension::weighted(1), Dimension::weighted(2)]);
        assert_eq!(sizes, vec![4, 8]);
        // Rounding: 10 cells among three equal children; the extra cell goes to the first.
        let sizes = distribute(10, &[Dimension::fill(); 3]);
        assert_eq!(sizes, vec![4, 3, 3]);
        assert_eq!(sizes.iter().map(|&s| u32::from(s)).sum::<u32>(), 10);
    }

    #[test]
    fn max_caps_growth_and_the_rest_flows_to_others() {
        let sizes = distribute(20, &[Dimension::at_most(5), Dimension::fill()]);
        assert_eq!(sizes, vec![5, 15]);
    }

    #[test]
    fn min_is_granted_before_preferred() {
        // 10 cells: minimums 4 + 4, preferred 8 + 8; each gets 5.
        let sizes = distribute(10, &[d(4, 8, 8, 0), d(4, 8, 8, 0)]);
        assert_eq!(sizes, vec![5, 5]);
    }

    #[test]
    fn preferred_children_grow_with_spare_room() {
        // preferred(3) wants 3 but takes leftover (weight 1) next to a fixed child.
        let sizes = distribute(10, &[Dimension::fixed(2), Dimension::preferred(3)]);
        assert_eq!(sizes, vec![2, 8]);
        // And gives room up when short.
        let sizes = distribute(4, &[Dimension::fixed(2), Dimension::preferred(3)]);
        assert_eq!(sizes, vec![2, 2]);
    }

    #[test]
    fn unused_space_stays_unused_without_growing_children() {
        let sizes = distribute(10, &[Dimension::fixed(2), Dimension::fixed(3)]);
        assert_eq!(sizes, vec![2, 3]);
    }

    #[test]
    fn tiny_space_serves_earlier_minimums_first_and_never_panics() {
        let dims = [Dimension::fixed(3), Dimension::fixed(3), Dimension::fill()];
        assert_eq!(distribute(4, &dims), vec![3, 1, 0]);
        assert_eq!(distribute(0, &dims), vec![0, 0, 0]);
        assert_eq!(distribute(5, &[]), Vec::<u16>::new());
    }

    #[test]
    fn extreme_values_do_not_overflow() {
        let dims = [
            Dimension::at_least(u16::MAX),
            Dimension::weighted(u16::MAX),
            Dimension::new(u16::MAX, u16::MAX, u16::MAX, u16::MAX),
        ];
        let sizes = distribute(u16::MAX, &dims);
        assert!(sizes.iter().map(|&s| u32::from(s)).sum::<u32>() <= u32::from(u16::MAX));
    }

    #[test]
    fn split_rect_places_children_consecutively() {
        let rects = split_rect(Rect::new(2, 3, 10, 4), Axis::Horizontal, &[3, 0, 5]);
        assert_eq!(
            rects,
            vec![
                Rect::new(2, 3, 3, 4),
                Rect::new(5, 3, 0, 4),
                Rect::new(5, 3, 5, 4)
            ]
        );
        let rects = split_rect(Rect::new(0, 1, 6, 5), Axis::Vertical, &[2, 9]);
        assert_eq!(rects, vec![Rect::new(0, 1, 6, 2), Rect::new(0, 3, 6, 3)]);
    }

    #[test]
    fn dimension_aggregation() {
        let a = [Dimension::fixed(1), Dimension::fill(), Dimension::fixed(2)];
        assert_eq!(Dimension::sum(a), d(3, 3, u16::MAX, 1));
        assert_eq!(
            Dimension::largest([Dimension::fixed(4), Dimension::fixed(7)]),
            d(7, 7, 7, 0)
        );
    }

    #[test]
    fn rect_helpers() {
        let r = Rect::new(2, 2, 4, 3);
        assert!(r.contains(2, 2) && r.contains(5, 4));
        assert!(!r.contains(6, 2) && !r.contains(2, 5) && !r.contains(1, 2));
        assert!(Rect::new(0, 0, 10, 10).contains_rect(r));
        assert!(!r.contains_rect(Rect::new(0, 0, 10, 10)));
        assert_eq!(r.inset(1), Rect::new(3, 3, 2, 1));
        assert!(r.inset(2).is_empty());
        assert!(Rect::new(u16::MAX, u16::MAX, 1, 1).contains(u16::MAX, u16::MAX));
    }

    #[test]
    fn center_in_centres_and_clamps() {
        let screen = Rect::new(0, 0, 20, 10);
        assert_eq!(center_in(screen, 10, 4), Rect::new(5, 3, 10, 4));
        assert_eq!(center_in(screen, 50, 50), screen);
    }

    #[test]
    fn popup_goes_below_the_anchor_when_it_fits() {
        let screen = Rect::new(0, 0, 40, 20);
        assert_eq!(
            anchor_popup((5, 3), (10, 4), screen),
            Rect::new(5, 4, 10, 4)
        );
    }

    #[test]
    fn popup_flips_above_near_the_bottom() {
        let screen = Rect::new(0, 0, 40, 20);
        // Anchor on row 17: only 2 rows below, 17 above.
        assert_eq!(
            anchor_popup((5, 17), (10, 5), screen),
            Rect::new(5, 12, 10, 5)
        );
    }

    #[test]
    fn popup_shifts_left_near_the_right_edge() {
        let screen = Rect::new(0, 0, 40, 20);
        assert_eq!(
            anchor_popup((35, 2), (10, 3), screen),
            Rect::new(30, 3, 10, 3)
        );
    }

    #[test]
    fn popup_is_shortened_when_neither_side_fits() {
        let screen = Rect::new(0, 0, 40, 10);
        // Anchor at row 4: 5 rows below, 4 above; a 12-row popup gets the bigger side.
        assert_eq!(
            anchor_popup((0, 4), (10, 12), screen),
            Rect::new(0, 5, 10, 5)
        );
        // Anchor at row 6: 3 rows below, 6 above.
        assert_eq!(
            anchor_popup((0, 6), (10, 12), screen),
            Rect::new(0, 0, 10, 6)
        );
    }

    #[test]
    fn popup_handles_degenerate_bounds() {
        assert!(anchor_popup((3, 3), (5, 5), Rect::new(0, 0, 0, 0)).is_empty());
        let r = anchor_popup((3, 0), (5, 5), Rect::new(0, 0, 10, 1));
        assert!(Rect::new(0, 0, 10, 1).contains_rect(r));
    }

    fn arb_dim() -> impl Strategy<Value = Dimension> {
        (0u16..40, 0u16..60, 0u16..80, 0u16..5).prop_map(|(a, b, c, w)| Dimension::new(a, b, c, w))
    }

    proptest! {
        /// Sizes never exceed the total, never exceed `max` unless the minimum is bigger, and
        /// never fall below `min` when the minimums fit.
        #[test]
        fn distribute_respects_bounds(total in 0u16..300, dims in prop::collection::vec(arb_dim(), 0..8)) {
            let sizes = distribute(total, &dims);
            prop_assert_eq!(sizes.len(), dims.len());
            let sum: u32 = sizes.iter().map(|&s| u32::from(s)).sum();
            prop_assert!(sum <= u32::from(total));
            let min_sum: u32 = dims.iter().map(|d| u32::from(d.min)).sum();
            for (s, dim) in sizes.iter().zip(&dims) {
                prop_assert!(*s <= dim.max);
                if min_sum <= u32::from(total) {
                    prop_assert!(*s >= dim.min);
                }
            }
        }

        /// With a growable child and no caps, all the space is used.
        #[test]
        fn distribute_uses_all_space_with_a_fill_child(total in 0u16..300, dims in prop::collection::vec(arb_dim(), 0..6)) {
            let mut dims = dims;
            dims.push(Dimension::fill());
            let sizes = distribute(total, &dims);
            let min_sum: u32 = dims.iter().map(|d| u32::from(d.min)).sum();
            if min_sum <= u32::from(total) {
                let sum: u32 = sizes.iter().map(|&s| u32::from(s)).sum();
                prop_assert_eq!(sum, u32::from(total));
            }
        }

        /// Child rectangles lie inside the parent and never overlap each other.
        #[test]
        fn split_rects_are_inside_and_disjoint(
            x in 0u16..50, y in 0u16..50, w in 0u16..120, h in 0u16..60,
            horizontal in any::<bool>(),
            dims in prop::collection::vec(arb_dim(), 0..8),
        ) {
            let area = Rect::new(x, y, w, h);
            let axis = if horizontal { Axis::Horizontal } else { Axis::Vertical };
            let sizes = distribute(area.extent(axis), &dims);
            let rects = split_rect(area, axis, &sizes);
            for (i, r) in rects.iter().enumerate() {
                prop_assert!(area.contains_rect(*r) || r.is_empty());
                for other in &rects[i + 1..] {
                    prop_assert!(r.intersection(*other).is_empty());
                }
            }
        }

        #[test]
        fn popups_stay_inside_bounds(
            ax in 0u16..100, ay in 0u16..60, w in 0u16..60, h in 0u16..40,
            bx in 0u16..10, by in 0u16..10, bw in 1u16..80, bh in 1u16..40,
        ) {
            let bounds = Rect::new(bx, by, bw, bh);
            let r = anchor_popup((ax, ay), (w, h), bounds);
            prop_assert!(bounds.contains_rect(r), "{r:?} not inside {bounds:?}");
            prop_assert!(r.width <= w && r.height <= h);
        }
    }
}
