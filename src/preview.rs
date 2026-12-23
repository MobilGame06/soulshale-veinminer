//! The mining preview: which blocks to highlight for which player.
//!
//! [`Preview`] only plans (SDK-free, unit tested): it keeps what each player currently sees and
//! answers with a minimal [`PreviewDiff`]. The [`draw`] module applies a diff through the SDK:
//! per-player fake block changes (`PlayerView::blocks`, the world is not changed) with the
//! configured `highlight_block`, or particles when it is empty or unusable.

use std::collections::{HashMap, HashSet};

use crate::engine::PlayerId;
use crate::model::PreviewConfig;
use crate::vein::Pos;

/// Per-player preview state: what is currently shown and the per-player on/off.
#[derive(Debug, Default)]
pub struct Preview {
    shown: HashMap<PlayerId, Vec<Pos>>,
    off: HashSet<PlayerId>,
    last_update: HashMap<PlayerId, u64>,
}

/// What the host adapter must do after [`Preview::update`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewDiff {
    /// Positions to highlight now.
    pub show: Vec<Pos>,
    /// Positions to restore to their real block.
    pub hide: Vec<Pos>,
}

impl PreviewDiff {
    /// Nothing to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.show.is_empty() && self.hide.is_empty()
    }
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

    /// What `player` currently sees highlighted.
    #[must_use]
    pub fn shown(&self, player: PlayerId) -> &[Pos] {
        self.shown.get(&player).map_or(&[], Vec::as_slice)
    }

    /// Computes the diff between what is shown and `vein` (empty = hide everything), truncated to
    /// `config.max_blocks`. Respects `config.enabled` and the per-player switch.
    pub fn update(
        &mut self,
        config: &PreviewConfig,
        player: PlayerId,
        vein: &[Pos],
    ) -> PreviewDiff {
        let wanted: Vec<Pos> = if config.enabled && self.is_enabled(player) {
            let limit = usize::try_from(config.max_blocks).unwrap_or(usize::MAX);
            let mut seen = HashSet::new();
            vein.iter()
                .copied()
                .filter(|p| seen.insert(*p))
                .take(limit)
                .collect()
        } else {
            Vec::new()
        };
        let old = self.shown.remove(&player).unwrap_or_default();
        let wanted_set: HashSet<Pos> = wanted.iter().copied().collect();
        let old_set: HashSet<Pos> = old.iter().copied().collect();
        let diff = PreviewDiff {
            show: wanted
                .iter()
                .copied()
                .filter(|p| !old_set.contains(p))
                .collect(),
            hide: old
                .iter()
                .copied()
                .filter(|p| !wanted_set.contains(p))
                .collect(),
        };
        if !wanted.is_empty() {
            self.shown.insert(player, wanted);
        }
        diff
    }

    /// Rate-limited [`update`](Self::update): returns `None` (and changes nothing) when less than
    /// `config.interval_ticks` ticks have passed since the last update of `player` and the
    /// preview is not being cleared. Clearing (an empty `vein`, the preview switched off for the
    /// player or in the config) while something is shown always goes through, so highlights
    /// never linger.
    pub fn update_at(
        &mut self,
        config: &PreviewConfig,
        player: PlayerId,
        now: u64,
        vein: &[Pos],
    ) -> Option<PreviewDiff> {
        let wanted = config.enabled && self.is_enabled(player) && !vein.is_empty();
        let clearing = !wanted && self.shown.contains_key(&player);
        let due = self
            .last_update
            .get(&player)
            .is_none_or(|last| now.saturating_sub(*last) >= u64::from(config.interval_ticks));
        if !clearing && !due {
            return None;
        }
        self.last_update.insert(player, now);
        Some(self.update(config, player, vein))
    }

    /// Forgets a player (quit, world change); returns the positions to restore.
    pub fn clear(&mut self, player: PlayerId) -> Vec<Pos> {
        self.last_update.remove(&player);
        self.shown.remove(&player).unwrap_or_default()
    }

    /// Forgets everything shown (disable, reload); returns `(player, positions)` to restore.
    pub fn clear_all(&mut self) -> Vec<(PlayerId, Vec<Pos>)> {
        self.last_update.clear();
        self.shown.drain().collect()
    }
}

/// The SDK drawing glue. Every function must run on the owner of the player (a task on
/// `Owner::Entity(player)` or a handler for that player); errors are swallowed because a
/// preview is cosmetic.
pub mod draw {
    use soulshale_plugin::prelude::*;
    use soulshale_plugin::{BlockState, PlayerView};

    use super::{Pos, PreviewConfig, PreviewDiff};
    use crate::host::block_center;

    /// How the preview is drawn.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Mode {
        /// Fake block changes sent to the viewer only.
        Blocks(BlockState),
        /// Particles at the block centres (needs a redraw every interval).
        Particles,
    }

    /// Picks the drawing mode of a config: the highlight block when it parses, else particles.
    #[must_use]
    pub fn mode_of(config: &PreviewConfig) -> Mode {
        let text = config.highlight_block.trim();
        if text.is_empty() {
            return Mode::Particles;
        }
        BlockState::parse(text).map_or(Mode::Particles, Mode::Blocks)
    }

    fn bp(p: Pos) -> BlockPos {
        BlockPos {
            x: p.x,
            y: p.y,
            z: p.z,
        }
    }

    /// Applies `diff` for `player` in `world`. `shown` is everything currently highlighted (for
    /// the particle mode, which redraws all of it).
    pub fn apply(
        ctx: &Ctx<'_>,
        player: Uuid,
        world: WorldHandle,
        config: &PreviewConfig,
        diff: &PreviewDiff,
        shown: &[Pos],
    ) {
        let view = PlayerView::of(player);
        match mode_of(config) {
            Mode::Blocks(state) => {
                if !diff.show.is_empty() {
                    let changes: Vec<(BlockPos, BlockState)> =
                        diff.show.iter().map(|p| (bp(*p), state)).collect();
                    let _ = view.blocks(&changes);
                }
                restore(ctx, &view, world, &diff.hide);
            }
            Mode::Particles => particles(player, shown),
        }
    }

    /// Sends the real blocks at `positions` back to the viewer.
    fn restore(ctx: &Ctx<'_>, view: &PlayerView<'_>, world: WorldHandle, positions: &[Pos]) {
        if positions.is_empty() {
            return;
        }
        let w = ctx.world(world);
        let real: Vec<(BlockPos, BlockState)> = positions
            .iter()
            .filter_map(|p| {
                let at = bp(*p);
                let state = w.block(at).ok()?;
                (state.0 != soulshale_plugin::abi::block_state::NONE).then_some((at, state))
            })
            .collect();
        if !real.is_empty() {
            let _ = view.blocks(&real);
        }
    }

    fn particles(player: Uuid, positions: &[Pos]) {
        let viewer = Player::new(player);
        for p in positions {
            let (x, y, z) = block_center(*p);
            let _ = viewer.particles(
                "minecraft:end_rod",
                Vec3 { x, y, z },
                Vec3 {
                    x: 0.3,
                    y: 0.3,
                    z: 0.3,
                },
                0.0,
                1,
            );
        }
    }

    /// Removes a player's highlights (sneak released, quit, world change): restores `positions`
    /// when blocks were faked; particles need no cleanup. Pass the positions
    /// [`Preview::clear`](super::Preview::clear) returned.
    pub fn remove(
        ctx: &Ctx<'_>,
        player: Uuid,
        world: WorldHandle,
        config: &PreviewConfig,
        positions: &[Pos],
    ) {
        if matches!(mode_of(config), Mode::Blocks(_)) {
            restore(ctx, &PlayerView::of(player), world, positions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(max: u32) -> PreviewConfig {
        PreviewConfig {
            enabled: true,
            interval_ticks: 5,
            max_blocks: max,
            highlight_block: "minecraft:glass".to_owned(),
        }
    }

    fn line(n: i32) -> Vec<Pos> {
        (0..n).map(|i| Pos::new(i, 64, 0)).collect()
    }

    #[test]
    fn first_update_shows_everything() {
        let mut p = Preview::default();
        let d = p.update(&cfg(64), 1, &line(3));
        assert_eq!(d.show, line(3));
        assert!(d.hide.is_empty());
        assert_eq!(p.shown(1), line(3).as_slice());
    }

    #[test]
    fn same_vein_is_a_noop() {
        let mut p = Preview::default();
        p.update(&cfg(64), 1, &line(5));
        let d = p.update(&cfg(64), 1, &line(5));
        assert!(d.is_empty());
    }

    #[test]
    fn diff_is_minimal() {
        let mut p = Preview::default();
        p.update(&cfg(64), 1, &line(4)); // 0..3
        let next: Vec<Pos> = (2..6).map(|i| Pos::new(i, 64, 0)).collect();
        let d = p.update(&cfg(64), 1, &next);
        assert_eq!(d.show, vec![Pos::new(4, 64, 0), Pos::new(5, 64, 0)]);
        assert_eq!(d.hide, vec![Pos::new(0, 64, 0), Pos::new(1, 64, 0)]);
    }

    #[test]
    fn empty_vein_hides_all() {
        let mut p = Preview::default();
        p.update(&cfg(64), 1, &line(3));
        let d = p.update(&cfg(64), 1, &[]);
        assert!(d.show.is_empty());
        assert_eq!(d.hide, line(3));
        assert!(p.shown(1).is_empty());
        assert!(p.update(&cfg(64), 1, &[]).is_empty());
    }

    #[test]
    fn truncates_to_max_blocks() {
        let mut p = Preview::default();
        let d = p.update(&cfg(2), 1, &line(10));
        assert_eq!(d.show, line(2));
        assert_eq!(p.shown(1).len(), 2);
        // growing the limit later shows the rest
        let d = p.update(&cfg(4), 1, &line(10));
        assert_eq!(
            d.show,
            (2..4).map(|i| Pos::new(i, 64, 0)).collect::<Vec<_>>()
        );
        // shrinking hides the tail
        let d = p.update(&cfg(1), 1, &line(10));
        assert_eq!(d.hide.len(), 3);
        assert!(d.show.is_empty());
    }

    #[test]
    fn zero_max_shows_nothing() {
        let mut p = Preview::default();
        assert!(p.update(&cfg(0), 1, &line(5)).is_empty());
    }

    #[test]
    fn duplicates_are_shown_once() {
        let mut p = Preview::default();
        let v = vec![Pos::new(1, 1, 1), Pos::new(1, 1, 1), Pos::new(2, 1, 1)];
        let d = p.update(&cfg(64), 1, &v);
        assert_eq!(d.show, vec![Pos::new(1, 1, 1), Pos::new(2, 1, 1)]);
        // duplicates do not eat the limit
        let d = p.update(&cfg(2), 2, &v);
        assert_eq!(d.show.len(), 2);
    }

    #[test]
    fn disabled_config_hides_and_shows_nothing() {
        let mut p = Preview::default();
        p.update(&cfg(64), 1, &line(3));
        let mut off = cfg(64);
        off.enabled = false;
        let d = p.update(&off, 1, &line(3));
        assert!(d.show.is_empty());
        assert_eq!(d.hide, line(3));
        assert!(p.update(&off, 1, &line(3)).is_empty());
    }

    #[test]
    fn per_player_switch() {
        let mut p = Preview::default();
        assert!(p.is_enabled(1));
        p.update(&cfg(64), 1, &line(3));
        assert!(!p.set_enabled(1, false));
        assert!(!p.is_enabled(1));
        let d = p.update(&cfg(64), 1, &line(3));
        assert_eq!(d.hide, line(3));
        assert!(d.show.is_empty());
        // another player is unaffected
        assert_eq!(p.update(&cfg(64), 2, &line(2)).show.len(), 2);
        assert!(p.set_enabled(1, true));
        assert_eq!(p.update(&cfg(64), 1, &line(3)).show, line(3));
    }

    #[test]
    fn players_are_independent_and_clear_works() {
        let mut p = Preview::default();
        p.update(&cfg(64), 1, &line(3));
        p.update(&cfg(64), 2, &line(5));
        assert_eq!(p.clear(1), line(3));
        assert!(p.clear(1).is_empty());
        assert_eq!(p.shown(2).len(), 5);
        let all = p.clear_all();
        assert_eq!(all.len(), 1);
        assert!(p.shown(2).is_empty());
    }

    #[test]
    fn rate_limit() {
        let mut p = Preview::default();
        assert!(p.update_at(&cfg(64), 1, 100, &line(3)).is_some());
        assert!(p.update_at(&cfg(64), 1, 102, &line(4)).is_none());
        assert_eq!(p.shown(1).len(), 3, "a skipped update changes nothing");
        assert!(p.update_at(&cfg(64), 1, 105, &line(4)).is_some());
        // other players have their own clock
        assert!(p.update_at(&cfg(64), 2, 105, &line(1)).is_some());
    }

    #[test]
    fn clearing_bypasses_rate_limit_only_when_something_shown() {
        let mut p = Preview::default();
        p.update_at(&cfg(64), 1, 100, &line(3));
        let d = p
            .update_at(&cfg(64), 1, 101, &[])
            .expect("clear goes through");
        assert_eq!(d.hide.len(), 3);
        // nothing shown any more: an empty update is rate limited like any other
        assert!(p.update_at(&cfg(64), 1, 102, &[]).is_none());
    }

    #[test]
    fn rate_limit_survives_clock_going_backwards() {
        let mut p = Preview::default();
        p.update_at(&cfg(64), 1, 100, &line(1));
        assert!(p.update_at(&cfg(64), 1, 50, &line(2)).is_none());
    }

    #[test]
    fn simulation_matches_naive_model() {
        let mut rng = 0x9E37_79B9_u64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut p = Preview::default();
        let mut screen: HashSet<Pos> = HashSet::new(); // what the client sees
        for _ in 0..300 {
            let n = (next() % 12) as i32;
            let vein: Vec<Pos> = (0..n)
                .map(|_| Pos::new((next() % 6) as i32, 0, (next() % 3) as i32))
                .collect();
            let max = (next() % 8) as u32;
            let d = p.update(&cfg(max), 7, &vein);
            for h in &d.hide {
                assert!(screen.remove(h), "hid something not shown");
            }
            for s in &d.show {
                assert!(screen.insert(*s), "showed something already shown");
            }
            let mut want: Vec<Pos> = Vec::new();
            for v in &vein {
                if !want.contains(v) && want.len() < max as usize {
                    want.push(*v);
                }
            }
            let want: HashSet<Pos> = want.into_iter().collect();
            assert_eq!(screen, want);
        }
    }
}
