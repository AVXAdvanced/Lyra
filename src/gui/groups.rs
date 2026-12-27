//! Files to encrypt start out in one group, which becomes one package. Moving
//! some away from the others starts another group; each becomes a package of
//! its own. Moving them all back together returns to a single group.
//!
//! This is the geometry of the list on Home: where its rows go, and what a
//! drop at some height means. Every row sits on a string of the instrument
//! behind the list, so all of them are the same height and a space between
//! groups is a row too: a string left free. It knows nothing about the UI
//! toolkit.

/// Height of a row, which is how far apart the strings are; the same as
/// `Stave.pitch` in `ui/theme.slint`.
pub const ROW_H: f32 = 44.0;
/// There's no free row above the first group, so a drop this close to the top
/// goes before it, as does one further up.
const ABOVE_FIRST: f32 = ROW_H / 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Item = 0,
    /// A group's name; only with several groups.
    Name = 1,
    /// "Packages", between files to encrypt and packages.
    Caption = 2,
    /// Nothing. A drop here starts a new group.
    Gap = 3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    pub y: f32,
    /// The staged item, for an item's row.
    pub item: usize,
    /// The group it's in, or the one a gap comes after.
    pub group: usize,
}

/// What dropping dragged items does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Drop {
    /// Nothing changes.
    #[default]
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
    /// Each group's rows, top and bottom.
    groups: Vec<(f32, f32)>,
}

/// `groups` holds each group's items (indexes into the staged items), in
/// order; `packages` the staged packages.
pub fn list_layout(groups: &[Vec<usize>], packages: &[usize]) -> ListLayout {
    let mut layout = ListLayout::default();
    for (g, members) in groups.iter().enumerate() {
        if g > 0 {
            layout.push(RowKind::Gap, 0, g - 1);
        }
        let top = layout.height();
        if groups.len() > 1 {
            layout.push(RowKind::Name, 0, g);
        }
        for &i in members {
            layout.push(RowKind::Item, i, g);
        }
        layout.groups.push((top, layout.height()));
    }
    if !packages.is_empty() && !groups.is_empty() {
        layout.push(RowKind::Gap, 0, groups.len() - 1);
        layout.push(RowKind::Caption, 0, 0);
    }
    for &i in packages {
        layout.push(RowKind::Item, i, 0);
    }
    layout
}

impl ListLayout {
    fn push(&mut self, kind: RowKind, item: usize, group: usize) {
        self.rows.push(Row { kind, y: self.height(), item, group });
    }

    pub fn height(&self) -> f32 {
        self.rows.len() as f32 * ROW_H
    }

    /// What a drop at height `y` does, and the row a new group would start
    /// on. `from` is the group all the dragged items are in, if it's just
    /// one, and `whole` whether they're everything in it.
    pub fn drop_at(&self, y: f32, from: Option<usize>, whole: bool) -> (Drop, f32) {
        let end = self.groups.last().map_or(0.0, |&(_, bottom)| bottom);
        let drop = if self.groups.len() <= 1 {
            if y < end + ROW_H / 2.0 { Drop::Stay } else { Drop::New(1) }
        } else if y < ABOVE_FIRST {
            Drop::New(0)
        } else if let Some(g) = self.groups.iter().position(|&(top, bottom)| (top..=bottom).contains(&y)) {
            Drop::Join(g)
        } else {
            Drop::New(self.groups.iter().position(|&(top, _)| top > y).unwrap_or(self.groups.len()))
        };
        // drops that wouldn't change anything
        let drop = match (drop, from) {
            (Drop::Join(g), Some(from)) if g == from => Drop::Stay,
            (Drop::New(at), Some(from)) if whole && (at == from || at == from + 1) => Drop::Stay,
            _ => drop,
        };
        let marker = match drop {
            Drop::New(at) if at > 0 => self.groups[at - 1].1,
            _ => 0.0,
        };
        (drop, marker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(l: &ListLayout) -> Vec<RowKind> {
        l.rows.iter().map(|r| r.kind).collect()
    }

    #[test]
    fn one_group_is_a_plain_list() {
        use RowKind::*;
        let l = list_layout(&[vec![0, 2]], &[]);
        let ys: Vec<(usize, f32)> = l.rows.iter().map(|r| (r.item, r.y)).collect();
        assert_eq!(ys, [(0, 0.0), (2, ROW_H)]);
        assert_eq!(l.height(), 2.0 * ROW_H);
        // only packages: no caption needed
        assert_eq!(kinds(&list_layout(&[], &[0, 1])), [Item, Item]);
        // both: a caption between them, apart from the files
        assert_eq!(kinds(&list_layout(&[vec![0]], &[1])), [Item, Gap, Caption, Item]);
    }

    #[test]
    fn groups_are_named_and_a_row_apart() {
        use RowKind::*;
        let l = list_layout(&[vec![0], vec![1, 2]], &[3]);
        assert_eq!(kinds(&l), [Name, Item, Gap, Name, Item, Item, Gap, Caption, Item]);
        // each on the next string
        assert!(l.rows.iter().enumerate().all(|(k, r)| r.y == k as f32 * ROW_H));
    }

    #[test]
    fn dropping_below_a_single_group_starts_another() {
        let l = list_layout(&[vec![0, 1, 2]], &[]);
        assert_eq!(l.drop_at(10.0, Some(0), false).0, Drop::Stay);
        assert_eq!(l.drop_at(3.0 * ROW_H + 40.0, Some(0), false), (Drop::New(1), 3.0 * ROW_H));
        // everything there is can't be split off from itself
        assert_eq!(l.drop_at(400.0, Some(0), true).0, Drop::Stay);
    }

    #[test]
    fn groups_take_drops_and_gaps_start_new_ones() {
        let l = list_layout(&[vec![0], vec![1, 2]], &[3]);
        let (gap, second, end) = (2.0 * ROW_H, 3.0 * ROW_H, 6.0 * ROW_H);

        assert_eq!(l.drop_at(second + 5.0, Some(0), true).0, Drop::Join(1));
        assert_eq!(l.drop_at(second + 5.0, Some(1), false).0, Drop::Stay);
        // items from both groups, onto one of them
        assert_eq!(l.drop_at(second + 5.0, None, false).0, Drop::Join(1));
        assert_eq!(l.drop_at(ROW_H / 2.0, Some(1), false).0, Drop::Join(0));
        // between the groups, above the first and below the last
        assert_eq!(l.drop_at(gap + 20.0, Some(1), false), (Drop::New(1), gap));
        assert_eq!(l.drop_at(2.0, Some(1), false), (Drop::New(0), 0.0));
        assert_eq!(l.drop_at(-30.0, Some(1), false), (Drop::New(0), 0.0));
        assert_eq!(l.drop_at(end + 5.0, Some(0), true), (Drop::New(2), end));
        // a whole group next to where it already is
        assert_eq!(l.drop_at(gap + 20.0, Some(0), true).0, Drop::Stay);
    }
}
