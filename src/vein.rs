//! Read-only vein search.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// A block position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Pos {
    #[must_use]
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }
}

/// The blocks of the player's world.
pub trait World {
    /// The block id at `pos`, or `None` when the chunk is not loaded (the search never enters it).
    fn block_at(&self, pos: Pos) -> Option<String>;
}

/// Absolute upper bound for `max_chain`, whatever the config says (a hostile `u32::MAX` must not
/// make the search allocate or run for ages).
pub const HARD_MAX_CHAIN: u32 = 4096;
/// Largest search radius.
pub const MAX_RADIUS: u32 = 5;

/// Ordering key: squared distance to the source, then `y`, `x`, `z`.
type Key = (i64, i32, i32, i32);

/// Most block lookups one search may make (a lookup is one `block_at` call). A lattice of accepted
/// blocks with a large radius would otherwise cost millions of lookups on the world thread.
pub const DEFAULT_LOOKUP_BUDGET: usize = 20_000;

/// The outcome of [`find_vein_report`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VeinResult {
    /// The positions, nearest first.
    pub positions: Vec<Pos>,
    /// The block id found at each position (same order and length as `positions`).
    pub ids: Vec<String>,
    /// The search stopped because the (effective) chain cap or the lookup budget was reached;
    /// more blocks may exist.
    pub capped: bool,
    /// The requested `max_chain` exceeded [`HARD_MAX_CHAIN`] and was lowered to it.
    pub hard_capped: bool,
    /// The lookup budget ran out (`capped` is set as well).
    pub budget_hit: bool,
    /// Block lookups made.
    pub lookups: usize,
}

/// Finds the vein around `source`: a search over blocks accepted by `accept` that are connected
/// through the Chebyshev neighbourhood of `radius` (clamped to 1..=5). Nearest first (squared
/// Euclidean distance to `source`, then `y`, `x`, `z`), deterministic, at most
/// `min(max_chain, HARD_MAX_CHAIN)` positions, `source` itself excluded (it is being broken by
/// the player already). Never enters unloaded chunks (`block_at` = `None` acts as a wall).
///
/// The order is a best-first expansion: the closest not-yet-taken accepted block that is linked
/// to the vein so far is always next, so every block's position in the list is at least as near
/// as any block still waiting that is already linked. Every position is looked up at most once,
/// and at most [`DEFAULT_LOOKUP_BUDGET`] lookups are made in total.
#[must_use]
pub fn find_vein(
    world: &dyn World,
    source: Pos,
    accept: &dyn Fn(&str) -> bool,
    max_chain: u32,
    radius: u32,
) -> Vec<Pos> {
    find_vein_report(world, source, accept, max_chain, radius).positions
}

/// Like [`find_vein`] but also reports whether a cap cut the result.
#[must_use]
pub fn find_vein_report(
    world: &dyn World,
    source: Pos,
    accept: &dyn Fn(&str) -> bool,
    max_chain: u32,
    radius: u32,
) -> VeinResult {
    find_vein_budget(
        world,
        source,
        accept,
        max_chain,
        radius,
        DEFAULT_LOOKUP_BUDGET,
    )
}

/// [`find_vein_report`] with an explicit lookup budget. When the budget runs out the search
/// stops looking at new positions, still emits the blocks it has already linked (nearest first)
/// and reports `capped` and `budget_hit`.
#[must_use]
pub fn find_vein_budget(
    world: &dyn World,
    source: Pos,
    accept: &dyn Fn(&str) -> bool,
    max_chain: u32,
    radius: u32,
    lookup_budget: usize,
) -> VeinResult {
    let hard_capped = max_chain > HARD_MAX_CHAIN;
    let limit = max_chain.min(HARD_MAX_CHAIN) as usize;
    let radius = i32::try_from(radius.clamp(1, MAX_RADIUS)).unwrap_or(1);
    let mut out = VeinResult {
        hard_capped,
        ..VeinResult::default()
    };
    if limit == 0 {
        return out;
    }

    let key = |p: Pos| -> Key {
        let dx = i64::from(p.x) - i64::from(source.x);
        let dy = i64::from(p.y) - i64::from(source.y);
        let dz = i64::from(p.z) - i64::from(source.z);
        (dx * dx + dy * dy + dz * dz, p.y, p.x, p.z)
    };

    let mut seen: HashSet<Pos> = HashSet::new();
    seen.insert(source);
    // Frontier: linked, accepted blocks not yet emitted; `source` is the seed.
    let mut heap: BinaryHeap<Reverse<(Key, Pos)>> = BinaryHeap::new();
    let mut found: HashMap<Pos, String> = HashMap::new();
    heap.push(Reverse((key(source), source)));

    while let Some(Reverse((_, cur))) = heap.pop() {
        if cur != source {
            if out.positions.len() == limit {
                out.capped = true;
                break;
            }
            out.positions.push(cur);
            out.ids.push(found.remove(&cur).unwrap_or_default());
        }
        if out.budget_hit {
            // No more lookups: only drain what is already linked.
            continue;
        }
        'scan: for dy in -radius..=radius {
            let Some(y) = cur.y.checked_add(dy) else {
                continue;
            };
            for dx in -radius..=radius {
                let Some(x) = cur.x.checked_add(dx) else {
                    continue;
                };
                for dz in -radius..=radius {
                    let Some(z) = cur.z.checked_add(dz) else {
                        continue;
                    };
                    let p = Pos::new(x, y, z);
                    if !seen.insert(p) {
                        continue;
                    }
                    if out.lookups >= lookup_budget {
                        out.budget_hit = true;
                        out.capped = true;
                        break 'scan;
                    }
                    out.lookups += 1;
                    if let Some(id) = world.block_at(p)
                        && accept(&id)
                    {
                        found.insert(p, id);
                        heap.push(Reverse((key(p), p)));
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::HashMap;

    /// A fake world: listed positions hold blocks, everything else is unloaded unless `air` is
    /// set (then unknown positions are loaded air).
    #[derive(Default)]
    struct Grid {
        blocks: HashMap<Pos, String>,
        air: bool,
        lookups: Cell<u64>,
    }

    impl Grid {
        fn new(air: bool) -> Self {
            Self {
                air,
                ..Self::default()
            }
        }
        fn put(&mut self, x: i32, y: i32, z: i32, id: &str) {
            self.blocks.insert(Pos::new(x, y, z), id.to_owned());
        }
    }

    impl World for Grid {
        fn block_at(&self, pos: Pos) -> Option<String> {
            self.lookups.set(self.lookups.get() + 1);
            match self.blocks.get(&pos) {
                Some(b) => Some(b.clone()),
                None if self.air => Some("air".to_owned()),
                None => None,
            }
        }
    }

    fn ore(id: &str) -> bool {
        id == "ore"
    }

    fn line(n: i32, gap: i32) -> Grid {
        let mut g = Grid::new(true);
        for i in 0..=n {
            g.put(i * gap, 0, 0, "ore");
        }
        g
    }

    #[test]
    fn empty_and_isolated() {
        let mut g = Grid::new(true);
        g.put(0, 0, 0, "ore");
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1).is_empty());
        g.put(5, 0, 0, "ore");
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1).is_empty());
    }

    #[test]
    fn excludes_source_and_orders_nearest_first() {
        let mut g = Grid::new(true);
        for (x, y, z) in [(0, 0, 0), (1, 0, 0), (2, 0, 0), (3, 0, 0), (-1, 0, 0)] {
            g.put(x, y, z, "ore");
        }
        let v = find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1);
        assert_eq!(
            v,
            vec![
                Pos::new(-1, 0, 0),
                Pos::new(1, 0, 0),
                Pos::new(2, 0, 0),
                Pos::new(3, 0, 0)
            ]
        );
        assert!(!v.contains(&Pos::new(0, 0, 0)));
    }

    #[test]
    fn tie_break_is_y_then_x_then_z() {
        let mut g = Grid::new(true);
        g.put(0, 0, 0, "ore");
        // all at squared distance 1
        for (x, y, z) in [
            (0, 0, 1),
            (1, 0, 0),
            (0, 1, 0),
            (-1, 0, 0),
            (0, -1, 0),
            (0, 0, -1),
        ] {
            g.put(x, y, z, "ore");
        }
        let v = find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1);
        assert_eq!(
            v,
            vec![
                Pos::new(0, -1, 0),
                Pos::new(-1, 0, 0),
                Pos::new(0, 0, -1),
                Pos::new(0, 0, 1),
                Pos::new(1, 0, 0),
                Pos::new(0, 1, 0),
            ]
        );
    }

    #[test]
    fn diagonal_links_with_radius_one() {
        let mut g = Grid::new(true);
        // a staircase of purely diagonal (corner-touching) blocks
        for i in 0..=4 {
            g.put(i, i, i, "ore");
        }
        let v = find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1);
        assert_eq!(v.len(), 4);
        assert_eq!(v[0], Pos::new(1, 1, 1));
        assert_eq!(v[3], Pos::new(4, 4, 4));
    }

    #[test]
    fn gap_needs_radius_two() {
        let g = line(3, 2); // x = 0, 2, 4, 6
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1).is_empty());
        let v = find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 2);
        assert_eq!(
            v,
            vec![Pos::new(2, 0, 0), Pos::new(4, 0, 0), Pos::new(6, 0, 0)]
        );
        // a gap of three needs radius 3
        let g = line(2, 3);
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 2).is_empty());
        assert_eq!(find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 3).len(), 2);
        // gap of five needs radius 5, six is never reachable
        assert_eq!(
            find_vein(&line(1, 5), Pos::new(0, 0, 0), &ore, 100, 5).len(),
            1
        );
        assert!(find_vein(&line(1, 6), Pos::new(0, 0, 0), &ore, 100, 5).is_empty());
    }

    #[test]
    fn radius_is_clamped() {
        let g = line(1, 5);
        assert_eq!(find_vein(&g, Pos::new(0, 0, 0), &ore, 10, 99).len(), 1);
        assert_eq!(
            find_vein(&g, Pos::new(0, 0, 0), &ore, 10, u32::MAX).len(),
            1
        );
        // radius 0 behaves like 1
        let g = line(3, 1);
        assert_eq!(find_vein(&g, Pos::new(0, 0, 0), &ore, 10, 0).len(), 3);
    }

    #[test]
    fn unloaded_is_a_wall() {
        let mut g = Grid::new(false);
        g.put(0, 0, 0, "ore");
        g.put(1, 0, 0, "ore");
        // (2,0,0) unloaded, (3,0,0) is ore but only reachable through the unloaded hole at r=1
        g.put(3, 0, 0, "ore");
        assert_eq!(find_vein(&g, Pos::new(0, 0, 0), &ore, 10, 1).len(), 1);
        // with radius 2 the hole can be jumped (it is not entered, just not a block)
        assert_eq!(find_vein(&g, Pos::new(0, 0, 0), &ore, 10, 2).len(), 2);
        // an entirely unloaded surrounding yields nothing
        let g = Grid::new(false);
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 10, 5).is_empty());
    }

    #[test]
    fn accept_filter_applies() {
        let mut g = Grid::new(true);
        g.put(0, 0, 0, "ore");
        g.put(1, 0, 0, "dirt");
        g.put(2, 0, 0, "ore");
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 10, 1).is_empty());
        let any = |_: &str| true;
        // air counts as accepted here, so the cap decides
        assert_eq!(find_vein(&g, Pos::new(0, 0, 0), &any, 5, 1).len(), 5);
    }

    #[test]
    fn max_chain_caps_nearest_first() {
        let g = line(10, 1);
        let v = find_vein(&g, Pos::new(0, 0, 0), &ore, 3, 1);
        assert_eq!(
            v,
            vec![Pos::new(1, 0, 0), Pos::new(2, 0, 0), Pos::new(3, 0, 0)]
        );
        assert!(find_vein(&g, Pos::new(0, 0, 0), &ore, 0, 1).is_empty());
        let r = find_vein_report(&g, Pos::new(0, 0, 0), &ore, 3, 1);
        assert!(r.capped && !r.hard_capped);
        let r = find_vein_report(&g, Pos::new(0, 0, 0), &ore, 10, 1);
        assert!(!r.capped, "exactly 10 neighbours fit the cap of 10");
        assert_eq!(r.positions.len(), 10);
        let r = find_vein_report(&g, Pos::new(0, 0, 0), &ore, 11, 1);
        assert!(!r.capped);
    }

    #[test]
    fn hostile_max_chain_is_capped() {
        // a huge open field of ore: 40x40x40 = 64000 blocks
        let mut g = Grid::new(false);
        for x in 0..40 {
            for y in 0..40 {
                for z in 0..40 {
                    g.put(x, y, z, "ore");
                }
            }
        }
        let r = find_vein_report(&g, Pos::new(20, 20, 20), &ore, u32::MAX, 5);
        assert_eq!(r.positions.len(), HARD_MAX_CHAIN as usize);
        assert!(r.capped && r.hard_capped);
        let r = find_vein_report(&g, Pos::new(20, 20, 20), &ore, HARD_MAX_CHAIN + 1, 1);
        assert!(r.hard_capped);
        let r = find_vein_report(&g, Pos::new(20, 20, 20), &ore, HARD_MAX_CHAIN, 1);
        assert!(r.capped && !r.hard_capped);
    }

    #[test]
    fn open_field_is_a_ball_around_the_source() {
        let mut g = Grid::new(false);
        for x in -10..=10 {
            for y in -10..=10 {
                for z in -10..=10 {
                    g.put(x, y, z, "ore");
                }
            }
        }
        let v = find_vein(&g, Pos::new(0, 0, 0), &ore, 100, 1);
        assert_eq!(v.len(), 100);
        let d = |p: &Pos| p.x * p.x + p.y * p.y + p.z * p.z;
        // non-decreasing distance in a convex field
        for w in v.windows(2) {
            assert!(d(&w[0]) <= d(&w[1]));
        }
        // all 6 face neighbours come before any edge neighbour
        assert!(v[..6].iter().all(|p| d(p) == 1));
    }

    #[test]
    fn no_duplicates_and_each_position_read_once() {
        let mut g = Grid::new(false);
        for x in 0..8 {
            for y in 0..8 {
                for z in 0..8 {
                    g.put(x, y, z, "ore");
                }
            }
        }
        let v = find_vein(&g, Pos::new(4, 4, 4), &ore, 4096, 2);
        let set: HashSet<_> = v.iter().collect();
        assert_eq!(set.len(), v.len());
        assert_eq!(v.len(), 511);
        // 8^3 loaded blocks plus a shell of unloaded positions within radius 2: bounded
        assert!(g.lookups.get() <= 12 * 12 * 12);
    }

    #[test]
    fn deterministic_and_world_hash_order_independent() {
        let mut state: u64 = 0xDEAD_BEEF_1234_5678;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..30 {
            let mut cells = Vec::new();
            for _ in 0..200 {
                let c = (
                    (next() % 9) as i32 - 4,
                    (next() % 9) as i32 - 4,
                    (next() % 9) as i32 - 4,
                );
                cells.push(c);
            }
            let build = |order: &[(i32, i32, i32)]| {
                let mut g = Grid::new(false);
                for &(x, y, z) in order {
                    g.put(x, y, z, "ore");
                }
                g
            };
            let mut rev = cells.clone();
            rev.reverse();
            let radius = (next() % 5 + 1) as u32;
            let cap = (next() % 150 + 1) as u32;
            let a = find_vein(&build(&cells), Pos::new(0, 0, 0), &ore, cap, radius);
            let b = find_vein(&build(&rev), Pos::new(0, 0, 0), &ore, cap, radius);
            assert_eq!(a, b);
            assert!(a.len() <= cap as usize);
            // every result is within the loaded set and not the source
            let set: HashSet<_> = cells.iter().map(|&(x, y, z)| Pos::new(x, y, z)).collect();
            assert!(a.iter().all(|p| set.contains(p) && *p != Pos::new(0, 0, 0)));
            // every result is linked: it has a result/source within the radius
            for p in &a {
                let linked = a
                    .iter()
                    .chain(std::iter::once(&Pos::new(0, 0, 0)))
                    .any(|q| {
                        q != p
                            && (p.x - q.x)
                                .abs()
                                .max((p.y - q.y).abs())
                                .max((p.z - q.z).abs())
                                <= radius as i32
                    });
                assert!(linked);
            }
        }
    }

    #[test]
    fn coordinate_extremes_do_not_overflow() {
        let mut g = Grid::new(false);
        g.put(i32::MAX, i32::MAX, i32::MAX, "ore");
        g.put(i32::MAX - 1, i32::MAX, i32::MAX, "ore");
        g.put(i32::MIN, i32::MIN, i32::MIN, "ore");
        g.put(i32::MIN + 1, i32::MIN, i32::MIN, "ore");
        assert_eq!(
            find_vein(&g, Pos::new(i32::MAX, i32::MAX, i32::MAX), &ore, 10, 5),
            vec![Pos::new(i32::MAX - 1, i32::MAX, i32::MAX)]
        );
        assert_eq!(
            find_vein(&g, Pos::new(i32::MIN, i32::MIN, i32::MIN), &ore, 10, 5),
            vec![Pos::new(i32::MIN + 1, i32::MIN, i32::MIN)]
        );
    }

    #[test]
    #[ignore = "benchmark: run with --ignored --nocapture"]
    fn bench_4096_blocks_radius_5() {
        let mut g = Grid::new(false);
        for x in 0..20 {
            for y in 0..20 {
                for z in 0..20 {
                    g.put(x, y, z, "ore");
                }
            }
        }
        let t = std::time::Instant::now();
        let r = find_vein_report(&g, Pos::new(10, 10, 10), &ore, 4096, 5);
        println!(
            "found {} blocks (capped: {}) in {:?}, {} lookups",
            r.positions.len(),
            r.capped,
            t.elapsed(),
            g.lookups.get()
        );
        assert_eq!(r.positions.len(), 4096);
    }
}
