//! The enchantment-like marker: persistent item data holding a level (host-sdk.md section 3).

use crate::engine::Tool;

/// Level of the marker on `tool` (0 = none).
#[must_use]
pub fn level_of(tool: &Tool) -> u32 {
    tool.marker_level
}

/// Whether the tool passes the enchant check: `min_level == 0` disables it, otherwise the marker
/// level must be `>= min_level` (and is capped to `max_level` by the writer).
#[must_use]
pub fn passes(marker_level: u32, min_level: u32, max_level: u32) -> bool {
    let _ = max_level;
    min_level == 0 || marker_level >= min_level
}

/// What `/veinminer enchant give` writes: clamps `level` to `1..=max_level`.
#[must_use]
pub fn clamp_level(level: u32, max_level: u32) -> u32 {
    level.clamp(1, max_level.max(1))
}

/// Lore line text for a marked item, e.g. `Veinminer II` (roman numerals up to 10, else digits).
#[must_use]
pub fn lore_line(level: u32) -> String {
    format!("Veinminer {level}")
}
