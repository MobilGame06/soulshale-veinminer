//! Read-only vein search.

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

/// Finds the vein around `source`: a BFS over blocks accepted by `accept` that are connected
/// through the Chebyshev neighbourhood of `radius` (1..=5). Nearest first (distance, then
/// `y`, `x`, `z`), deterministic, at most `max_chain` positions, `source` itself excluded (it is
/// being broken by the player already). Never reads or enters unloaded chunks.
#[must_use]
pub fn find_vein(
    world: &dyn World,
    source: Pos,
    accept: &dyn Fn(&str) -> bool,
    max_chain: u32,
    radius: u32,
) -> Vec<Pos> {
    let _ = (world, source, accept, max_chain, radius);
    Vec::new()
}
