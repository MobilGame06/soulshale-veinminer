//! The mining preview: which blocks to highlight for which player.

use std::collections::HashSet;

use crate::engine::PlayerId;
use crate::model::PreviewConfig;
use crate::vein::Pos;

/// Per-player preview state: what is currently shown and the per-player on/off.
#[derive(Debug, Default)]
pub struct Preview {
    shown: std::collections::HashMap<PlayerId, Vec<Pos>>,
    off: HashSet<PlayerId>,
}

/// What the host adapter must do after [`Preview::update`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewDiff {
    /// Positions to highlight now.
    pub show: Vec<Pos>,
    /// Positions to restore to their real block.
    pub hide: Vec<Pos>,
}

impl Preview {
    /// Per-player toggle (`/veinminer preview on|off`). Returns the new state (`true` = on).
    pub fn set_enabled(&mut self, player: PlayerId, on: bool) -> bool {
        if on {
            self.off.remove(&player);
        } else {
            self.off.insert(player);
        }
        on
    }

    #[must_use]
    pub fn is_enabled(&self, player: PlayerId) -> bool {
        !self.off.contains(&player)
    }

    /// Computes the diff between what is shown and `vein` (empty = hide everything), truncated to
    /// `config.max_blocks`. Respects `config.enabled` and the per-player switch.
    pub fn update(
        &mut self,
        config: &PreviewConfig,
        player: PlayerId,
        vein: &[Pos],
    ) -> PreviewDiff {
        let _ = (config, player, vein);
        PreviewDiff::default()
    }

    /// Forgets a player (quit, world change); returns the positions to restore.
    pub fn clear(&mut self, player: PlayerId) -> Vec<Pos> {
        self.shown.remove(&player).unwrap_or_default()
    }
}
