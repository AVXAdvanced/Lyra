//! Files to encrypt start out in one group, which becomes one package. Moving
//! some away from the others starts another group; each becomes a package of
//! its own. Moving them all back together returns to a single group.
//!
//! This is the geometry of the list on Home: where its rows go, and what a
//! drop at some height means. It knows nothing about the UI toolkit.

/// Height of an item's row.
pub const ROW_H: f32 = 44.0;
/// Space around the groups' cards. A drop here starts a new group.
const GAP: f32 = 20.0;
/// A card above its rows: the package's name.
const CARD_HEAD: f32 = 54.0;
/// A card below its rows: its Encrypt button.
const CARD_FOOT: f32 = 58.0;
/// The "Packages" caption, between files to encrypt and packages.
const CAPTION_H: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Item = 0,
    Card = 1,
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
    /// Drawn inside a group's card.
    pub inset: bool,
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
    pub height: f32,
    /// Each group's card, top and bottom; empty while there's only one group.
    cards: Vec<(f32, f32)>,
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
    } else {
        y = GAP / 2.0;
        for (g, members) in groups.iter().enumerate() {
            let h = CARD_HEAD + members.len() as f32 * ROW_H + CARD_FOOT;
            layout.rows.push(Row { kind: RowKind::Card, y, h, item: 0, group: g, inset: false });
            for (k, &i) in members.iter().enumerate() {
                layout.rows.push(item(i, g, y + CARD_HEAD + k as f32 * ROW_H, true));
            }
            layout.cards.push((y, y + h));
            y += h + GAP;
        }
    }
    if !packages.is_empty() {
        if !groups.is_empty() {
            layout.rows.push(Row { kind: RowKind::Caption, y, h: CAPTION_H, item: 0, group: 0, inset: false });
            y += CAPTION_H;
        }
        for &i in packages {
            layout.rows.push(item(i, 0, y, false));
            y += ROW_H;
        }
    }
    layout.height = y;
    layout
}

impl ListLayout {
    /// What a drop at height `y` does, and where the marker for a new group
    /// goes. `from` is the group all the dragged items are in, if it's just
    /// one, and `whole` whether they're everything in it.
    pub fn drop_at(&self, y: f32, from: Option<usize>, whole: bool) -> (Drop, f32) {
        let drop = if self.cards.is_empty() {
            if y < self.plain_end + ROW_H / 2.0 { Drop::Stay } else { Drop::New(1) }
        } else if let Some(g) = self.cards.iter().position(|&(top, bottom)| (top..=bottom).contains(&y)) {
            Drop::Join(g)
        } else {
            Drop::New(self.cards.iter().position(|&(top, _)| top > y).unwrap_or(self.cards.len()))
        };
        // drops that wouldn't change anything
        let drop = match (drop, from) {
            (Drop::Join(g), Some(from)) if g == from => Drop::Stay,
            (Drop::New(at), Some(from)) if whole && (at == from || at == from + 1) => Drop::Stay,
            _ => drop,
        };
        let marker = match drop {
            Drop::New(_) if self.cards.is_empty() => self.plain_end + 32.0,
            Drop::New(at) => match self.cards.get(at) {
                Some(&(top, _)) => top - GAP / 2.0,
                None => self.cards.last().map_or(0.0, |&(_, bottom)| bottom + 32.0),
            },
            _ => 0.0,
        };
        (drop, marker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_group_is_a_plain_list() {
        let l = list_layout(&[vec![0, 2]], &[]);
        let ys: Vec<(usize, f32, bool)> = l.rows.iter().map(|r| (r.item, r.y, r.inset)).collect();
        assert_eq!(ys, [(0, 0.0, false), (2, ROW_H, false)]);
        assert_eq!(l.height, 2.0 * ROW_H);
        // only packages: no caption needed
        let l = list_layout(&[], &[0, 1]);
        assert!(l.rows.iter().all(|r| r.kind == RowKind::Item));
        // both: a caption between them
        let l = list_layout(&[vec![0]], &[1]);
        let kinds: Vec<RowKind> = l.rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [RowKind::Item, RowKind::Caption, RowKind::Item]);
    }

    #[test]
    fn dropping_below_a_single_group_starts_another() {
        let l = list_layout(&[vec![0, 1, 2]], &[]);
        assert_eq!(l.drop_at(10.0, Some(0), false).0, Drop::Stay);
        assert_eq!(l.drop_at(3.0 * ROW_H + 40.0, Some(0), false).0, Drop::New(1));
        // everything there is can't be split off from itself
        assert_eq!(l.drop_at(400.0, Some(0), true).0, Drop::Stay);
    }

    #[test]
    fn cards_take_drops_and_gaps_start_new_groups() {
        let l = list_layout(&[vec![0], vec![1, 2]], &[3]);
        let cards: Vec<&Row> = l.rows.iter().filter(|r| r.kind == RowKind::Card).collect();
        let (first, second) = (cards[0], cards[1]);
        assert_eq!(second.y, first.y + first.h + GAP);

        assert_eq!(l.drop_at(second.y + 5.0, Some(0), true).0, Drop::Join(1));
        assert_eq!(l.drop_at(second.y + 5.0, Some(1), false).0, Drop::Stay);
        // items from both groups, onto one of them
        assert_eq!(l.drop_at(second.y + 5.0, None, false).0, Drop::Join(1));
        // between the cards, above the first and below the last
        let between = first.y + first.h + GAP / 2.0;
        assert_eq!(l.drop_at(between, Some(1), false), (Drop::New(1), second.y - GAP / 2.0));
        assert_eq!(l.drop_at(2.0, Some(1), false).0, Drop::New(0));
        assert_eq!(l.drop_at(second.y + second.h + 5.0, Some(0), true).0, Drop::New(2));
        // a whole group next to where it already is
        assert_eq!(l.drop_at(between, Some(0), true).0, Drop::Stay);
    }
}
