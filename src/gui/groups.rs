//! Staged files in groups. Files to encrypt start out in one group, which
//! becomes one package. Dragging a file away from the others, in the list or
//! on Home, starts a new group; each group becomes a package of its own.
//! Dragging them all back together returns to a single group.
//!
//! This is the geometry: where the list's rows and Home's clusters go, and
//! what a drop at some point means. It knows nothing about the UI toolkit.

/// Height of a staged item's row in the list.
pub const ROW_H: f32 = 46.0;
/// Space above the first group's box and between boxes. A drop here starts
/// a new group.
const GAP: f32 = 24.0;
/// A group's box above its rows: the name field and the space around it.
const BOX_HEAD: f32 = 54.0;
/// A group's box below its rows: its Encrypt button and the space around it.
const BOX_FOOT: f32 = 54.0;
/// The "Packages" caption above the packages, when there are groups.
const CAPTION_H: f32 = 32.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Item = 0,
    GroupBox = 1,
    Caption = 2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    pub y: f32,
    pub h: f32,
    /// The staged item, for an item's row.
    pub item: usize,
    pub group: usize,
    /// Drawn inside a group's box.
    pub inset: bool,
}

/// What dropping a dragged item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// Nothing changes.
    Stay,
    /// Into this group.
    Join(usize),
    /// Into a new group, placed at this index among the groups.
    New(usize),
}

/// The list's rows, and where drops land in it.
#[derive(Debug, Default)]
pub struct ListLayout {
    pub rows: Vec<Row>,
    pub height: f32,
    /// Each group's box, top and bottom; empty while there's only one group.
    boxes: Vec<(f32, f32)>,
    /// With one group: where its rows end.
    plain_end: f32,
}

/// `groups` holds each group's items (indexes into the staged items), in
/// order; `packages` the staged packages.
pub fn list_layout(groups: &[Vec<usize>], packages: &[usize]) -> ListLayout {
    let mut layout = ListLayout::default();
    let mut y = 0.0;
    let item = |item, group, y, inset| Row { kind: RowKind::Item, y, h: ROW_H, item, group, inset };

    if groups.len() <= 1 {
        for &i in groups.iter().flatten() {
            layout.rows.push(item(i, 0, y, false));
            y += ROW_H;
        }
        layout.plain_end = y;
        for &i in packages {
            layout.rows.push(item(i, 0, y, false));
            y += ROW_H;
        }
        layout.height = y;
        return layout;
    }

    y = GAP;
    for (g, members) in groups.iter().enumerate() {
        let h = BOX_HEAD + members.len() as f32 * ROW_H + BOX_FOOT;
        layout.rows.push(Row { kind: RowKind::GroupBox, y, h, item: 0, group: g, inset: false });
        for (k, &i) in members.iter().enumerate() {
            layout.rows.push(item(i, g, y + BOX_HEAD + k as f32 * ROW_H, true));
        }
        layout.boxes.push((y, y + h));
        y += h + GAP;
    }
    if !packages.is_empty() {
        layout.rows.push(Row { kind: RowKind::Caption, y, h: CAPTION_H, item: 0, group: 0, inset: false });
        y += CAPTION_H;
        for &i in packages {
            layout.rows.push(item(i, 0, y, false));
            y += ROW_H;
        }
    }
    layout.height = y;
    layout
}

impl ListLayout {
    /// What dropping an item from group `from` (which holds `from_len`
    /// items) at height `y` in the list does, and where the marker for a
    /// new group goes.
    pub fn drop_at(&self, y: f32, from: usize, from_len: usize) -> (Drop, f32) {
        let drop = if self.boxes.is_empty() {
            if y < self.plain_end + ROW_H / 2.0 { Drop::Stay } else { Drop::New(1) }
        } else if let Some(g) = self.boxes.iter().position(|&(top, bottom)| (top..=bottom).contains(&y)) {
            Drop::Join(g)
        } else {
            Drop::New(self.boxes.iter().position(|&(top, _)| top > y).unwrap_or(self.boxes.len()))
        };
        let drop = settle(drop, from, from_len);
        let marker = match drop {
            Drop::New(_) if self.boxes.is_empty() => self.plain_end + 26.0,
            Drop::New(at) => match self.boxes.get(at) {
                Some(&(top, _)) => top - GAP / 2.0,
                None => self.boxes.last().map_or(0.0, |&(_, bottom)| bottom + GAP / 2.0),
            },
            _ => 0.0,
        };
        (drop, marker)
    }
}

/// Drops that wouldn't change anything become [`Drop::Stay`]: joining its
/// own group, or a lone item starting a group next to where it already is.
fn settle(drop: Drop, from: usize, from_len: usize) -> Drop {
    match drop {
        Drop::Join(g) if g == from => Drop::Stay,
        Drop::New(at) if from_len == 1 && (at == from || at == from + 1) => Drop::Stay,
        other => other,
    }
}

/// Where staged items float on Home. With a single group they share the
/// middle, as before there were groups. With several, the open area is
/// tiled, one glass card per group and one for the packages:
///
/// - two or three cards side by side,
/// - from four, two rows: columns of two, top then bottom, with an odd last
///   card on its own at full height,
/// - three columns fit; more scroll to the right.
///
/// A card that fills up grows by a cell: a half-height card to the full
/// height of its column (the card below it moves on to the next column),
/// a full-height one by another column.
#[derive(Debug, Clone, PartialEq)]
pub struct Tiling {
    pub tiles: Vec<Tile>,
    pub cols: usize,
    pub rows: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub col: usize,
    pub row: usize,
    /// How many columns it spans.
    pub span: usize,
    /// The whole height of a two-row tiling.
    pub tall: bool,
    /// Which group it holds; `None` for the packages.
    pub group: Option<usize>,
}

impl Tile {
    fn covers(&self, col: usize) -> bool {
        (self.col..self.col + self.span).contains(&col)
    }
}

/// How many items a half-height card holds before it grows, and how many
/// each full-height column of a card holds. Past these, items would have to
/// shrink too far to stay readable.
pub const HALF_HOLDS: usize = 4;
pub const COLUMN_HOLDS: usize = 8;

/// Columns a card of `count` items needs at full height.
fn columns_for(count: usize) -> usize {
    count.div_ceil(COLUMN_HOLDS).max(1)
}

/// `groups` holds how many items each group has, `packages` how many
/// packages there are.
pub fn tiling(groups: &[usize], packages: usize) -> Tiling {
    if groups.len() <= 1 {
        let tile = Tile { col: 0, row: 0, span: 1, tall: true, group: (groups.len() == 1).then_some(0) };
        return Tiling { tiles: vec![tile], cols: 1, rows: 1 };
    }
    let counts: Vec<usize> = groups.iter().copied().chain((packages > 0).then_some(packages)).collect();
    let group = |k: usize| (k < groups.len()).then_some(k);
    let n = counts.len();
    if n <= 3 {
        let mut col = 0;
        let mut tiles = Vec::with_capacity(n);
        for (k, &count) in counts.iter().enumerate() {
            let span = columns_for(count);
            tiles.push(Tile { col, row: 0, span, tall: true, group: group(k) });
            col += span;
        }
        return Tiling { tiles, cols: col, rows: 1 };
    }
    // Columns of two, filled top then bottom. A card that needs more than
    // half a column takes whole ones; a card left alone at the top of a
    // column (before such a card, or at the end) takes the full height.
    let mut tiles: Vec<Tile> = Vec::with_capacity(n);
    let mut col = 0;
    let mut open: Option<usize> = None;
    for (k, &count) in counts.iter().enumerate() {
        if count <= HALF_HOLDS {
            match open.take() {
                Some(_) => {
                    tiles.push(Tile { col, row: 1, span: 1, tall: false, group: group(k) });
                    col += 1;
                }
                None => {
                    tiles.push(Tile { col, row: 0, span: 1, tall: false, group: group(k) });
                    open = Some(k);
                }
            }
        } else {
            if let Some(top) = open.take() {
                tiles[top].tall = true;
                col += 1;
            }
            let span = columns_for(count);
            tiles.push(Tile { col, row: 0, span, tall: true, group: group(k) });
            col += span;
        }
    }
    if let Some(top) = open {
        tiles[top].tall = true;
        col += 1;
    }
    Tiling { tiles, cols: col, rows: 2 }
}

/// Where a new group would be split off, to show while dragging.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Split {
    /// The gutter down the area at this x (from the left of all the columns).
    Column(f32),
    /// The gutter across this column, between its two tiles.
    Row(usize),
}

/// How close to a gutter between cards (or the outer edge), in pixels, a drop
/// has to be to start a new group there.
const GUTTER_REACH: f32 = 32.0;
/// With a single group: how far in from either side, as a fraction of the
/// width, a drop starts a new group on that side.
const SPLIT_EDGE: f32 = 0.2;

/// What dropping an item from group `from` (holding `from_len` items) does.
/// `x` is measured from the left of the first column (scrolling included),
/// `y` from the top of the grid; columns are `col_w` wide and the grid
/// `band_h` high. For a new group, also where it splits off.
pub fn tile_drop(
    t: &Tiling,
    groups: usize,
    (x, y): (f32, f32),
    (col_w, band_h): (f32, f32),
    from: usize,
    from_len: usize,
) -> (Drop, Option<Split>) {
    let n = t.tiles.len();
    let (drop, split) = if groups <= 1 {
        if x < col_w * SPLIT_EDGE {
            (Drop::New(0), Some(Split::Column(col_w / 2.0)))
        } else if x > col_w * (1.0 - SPLIT_EDGE) {
            (Drop::New(1), Some(Split::Column(col_w / 2.0)))
        } else {
            (Drop::Stay, None)
        }
    } else {
        // the first tile starting at or after column `c`
        let first_in = |c: usize| t.tiles.iter().position(|tile| tile.col >= c).unwrap_or(n);
        let c = (x / col_w).round().max(0.0) as usize;
        let col = ((x / col_w).max(0.0) as usize).min(t.cols - 1);
        let in_col: Vec<usize> = (0..n).filter(|&k| t.tiles[k].covers(col)).collect();
        // a gutter, not the middle of a card spanning columns
        let gutter = c == 0 || c >= t.cols || !t.tiles.iter().any(|tile| tile.col < c && tile.covers(c));
        let mid = band_h / 2.0;
        if gutter && (x - c as f32 * col_w).abs() < GUTTER_REACH {
            let at = first_in(c).min(groups);
            let edge = (c.min(t.cols) as f32 * col_w).clamp(3.0, t.cols as f32 * col_w - 3.0);
            (Drop::New(at), Some(Split::Column(edge)))
        } else if in_col.len() == 2 && (y - mid).abs() < GUTTER_REACH * 0.75 {
            (Drop::New(in_col[1].min(groups)), Some(Split::Row(col)))
        } else {
            let k = if in_col.len() == 2 && y >= mid { in_col[1] } else { in_col[0] };
            match t.tiles[k].group {
                Some(g) => (Drop::Join(g), None),
                // onto the packages: a group of its own
                None => (Drop::New(groups), Some(Split::Column(t.tiles[k].col as f32 * col_w))),
            }
        }
    };
    let drop = settle(drop, from, from_len);
    (drop, if matches!(drop, Drop::New(_)) { split } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_group_is_a_plain_list() {
        let l = list_layout(&[vec![0, 2]], &[1]);
        let ys: Vec<(usize, f32, bool)> = l.rows.iter().map(|r| (r.item, r.y, r.inset)).collect();
        assert_eq!(ys, [(0, 0.0, false), (2, ROW_H, false), (1, 2.0 * ROW_H, false)]);
        assert_eq!(l.height, 3.0 * ROW_H);
    }

    #[test]
    fn dropping_below_a_single_group_starts_another() {
        let l = list_layout(&[vec![0, 1, 2]], &[]);
        assert_eq!(l.drop_at(10.0, 0, 3).0, Drop::Stay);
        assert_eq!(l.drop_at(3.0 * ROW_H + 40.0, 0, 3).0, Drop::New(1));
        // a lone file can't be split off from itself
        let l = list_layout(&[vec![0]], &[]);
        assert_eq!(l.drop_at(200.0, 0, 1).0, Drop::Stay);
    }

    #[test]
    fn groups_get_boxes_and_gaps_start_new_ones() {
        let l = list_layout(&[vec![0], vec![1, 2]], &[3]);
        let boxes: Vec<&Row> = l.rows.iter().filter(|r| r.kind == RowKind::GroupBox).collect();
        assert_eq!(boxes.len(), 2);
        let (first, second) = (boxes[0], boxes[1]);
        assert_eq!(first.y, GAP);
        assert_eq!(first.h, BOX_HEAD + ROW_H + BOX_FOOT);
        assert_eq!(second.y, first.y + first.h + GAP);
        assert!(l.rows.iter().any(|r| r.kind == RowKind::Caption));

        // into the second box from the first
        assert_eq!(l.drop_at(second.y + 5.0, 0, 2).0, Drop::Join(1));
        // into its own box: nothing
        assert_eq!(l.drop_at(second.y + 5.0, 1, 2).0, Drop::Stay);
        // between the boxes: a new group between them
        let (drop, marker) = l.drop_at(first.y + first.h + GAP / 2.0, 1, 2);
        assert_eq!(drop, Drop::New(1));
        assert_eq!(marker, second.y - GAP / 2.0);
        // above the first box
        assert_eq!(l.drop_at(2.0, 1, 2).0, Drop::New(0));
        // below the last box
        assert_eq!(l.drop_at(second.y + second.h + 5.0, 0, 2).0, Drop::New(2));
    }

    const COL: f32 = 300.0;
    const BAND: f32 = 500.0;

    fn layout(t: &Tiling) -> Vec<(usize, usize, usize, bool)> {
        t.tiles.iter().map(|t| (t.col, t.row, t.span, t.tall)).collect()
    }

    #[test]
    fn tiles_fill_columns_of_two_from_four() {
        let t = tiling(&[1, 1], 1);
        assert_eq!((t.cols, t.rows), (3, 1));
        let t = tiling(&[1; 4], 0);
        assert_eq!((t.cols, t.rows), (2, 2));
        assert_eq!(layout(&t), [(0, 0, 1, false), (0, 1, 1, false), (1, 0, 1, false), (1, 1, 1, false)]);
        // the fifth stands on its own, full height
        let t = tiling(&[1; 4], 1);
        assert_eq!((t.cols, t.rows), (3, 2));
        assert_eq!(t.tiles[4], Tile { col: 2, row: 0, span: 1, tall: true, group: None });
        let t = tiling(&[1; 6], 0);
        assert_eq!((t.cols, t.rows), (3, 2));
        // more than three columns: the area scrolls
        assert_eq!(tiling(&[1; 7], 0).cols, 4);
    }

    #[test]
    fn a_full_card_grows_down_then_sideways() {
        // the second card outgrows its half: it takes its column's full
        // height, and the card above it does too, alone in its column
        let t = tiling(&[1, HALF_HOLDS + 1, 1, 1], 0);
        assert_eq!(layout(&t), [(0, 0, 1, true), (1, 0, 1, true), (2, 0, 1, false), (2, 1, 1, false)]);
        // past a column's worth, it takes another column
        let t = tiling(&[1, COLUMN_HOLDS + 1, 1, 1], 0);
        assert_eq!(layout(&t), [(0, 0, 1, true), (1, 0, 2, true), (3, 0, 1, false), (3, 1, 1, false)]);
        assert_eq!(t.cols, 4);
        // side by side already at full height: straight to a second column
        let t = tiling(&[COLUMN_HOLDS + 1, 1], 0);
        assert_eq!(layout(&t), [(0, 0, 2, true), (2, 0, 1, true)]);
    }

    #[test]
    fn a_wide_card_is_one_drop_target() {
        let t = tiling(&[COLUMN_HOLDS + 1, 1], 0);
        // where its two columns meet is the middle of the card, not a gutter
        assert_eq!(tile_drop(&t, 2, (COL + 5.0, 100.0), (COL, BAND), 1, 1).0, Drop::Join(0));
        // after it, a gutter
        assert_eq!(tile_drop(&t, 2, (2.0 * COL + 5.0, 100.0), (COL, BAND), 0, 9).0, Drop::New(1));
    }

    #[test]
    fn a_single_group_splits_at_the_sides() {
        let t = tiling(&[3], 1);
        let w = 800.0;
        assert_eq!(tile_drop(&t, 1, (400.0, 0.0), (w, BAND), 0, 3), (Drop::Stay, None));
        assert_eq!(tile_drop(&t, 1, (780.0, 0.0), (w, BAND), 0, 3), (Drop::New(1), Some(Split::Column(400.0))));
        assert_eq!(tile_drop(&t, 1, (20.0, 0.0), (w, BAND), 0, 3).0, Drop::New(0));
    }

    #[test]
    fn dropping_into_a_tile_joins_its_group() {
        let t = tiling(&[3, 1], 1);
        assert_eq!(tile_drop(&t, 2, (COL * 1.5, 100.0), (COL, BAND), 0, 3).0, Drop::Join(1));
        // onto the packages: a group of its own
        assert_eq!(tile_drop(&t, 2, (COL * 2.5, 100.0), (COL, BAND), 0, 3).0, Drop::New(2));
        // two rows: the bottom tile of the second column
        let t = tiling(&[3, 1, 1, 1], 0);
        assert_eq!(tile_drop(&t, 4, (COL * 1.5, BAND * 0.8), (COL, BAND), 0, 3).0, Drop::Join(3));
    }

    #[test]
    fn a_gutter_starts_a_group_there() {
        let t = tiling(&[1, 1, 2], 0);
        // in the gutter between the first and second column
        assert_eq!(tile_drop(&t, 3, (COL + 10.0, 100.0), (COL, BAND), 2, 2), (Drop::New(1), Some(Split::Column(COL))));
        // at the left edge
        assert_eq!(tile_drop(&t, 3, (5.0, 100.0), (COL, BAND), 2, 2).0, Drop::New(0));
        // a lone item next to its own tile stays put
        assert_eq!(tile_drop(&t, 3, (COL * 2.0 + 5.0, 100.0), (COL, BAND), 2, 1), (Drop::Stay, None));
        // in the gutter between two rows
        let t = tiling(&[3, 1, 1, 1], 0);
        assert_eq!(tile_drop(&t, 4, (COL * 1.5, BAND / 2.0), (COL, BAND), 0, 3), (Drop::New(3), Some(Split::Row(1))));
    }
}
