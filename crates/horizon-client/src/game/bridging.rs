//! Bridging Assist (Touch Controls, singleplayer and the player's own worlds): with a full
//! block in the main hand, a use whose pick finds nothing, or would place the block into the
//! player, places it under the player's feet instead: below them when they hang over an edge,
//! else the next block towards where they walk (backwards off an edge, as on Bedrock). The
//! block goes against a solid neighbour, so the server sees an ordinary click on its face.

use super::{Game, Hit};

impl Game<'_> {
    /// Whether this tick's uses may bridge: the setting, touch in use, a world of the player's
    /// own, walking (not flying), a full block in hand.
    pub(super) fn bridging_ready(&self) -> bool {
        if !self.settings.controller.touch_bridging
            || !self.touch_shown()
            || self.external_server()
            || self.lan_acting.is_some()
        {
            return false;
        }
        let Some(p) = self.player.as_ref() else {
            return false;
        };
        if p.flying || p.spectator {
            return false;
        }
        let Some(stack) = self.stack_in(self.selected) else {
            return false;
        };
        let Some(state) = self.pack.assets.registry.default_state(&stack.item) else {
            return false;
        };
        let facts = self.res.facts().get(state);
        facts.full_collision && !facts.replaceable
    }

    /// The bridge's click, when `hit` (the plain pick) would not place anything.
    pub(super) fn bridge_hit(&self, hit: Option<&Hit>) -> Option<Hit> {
        let p = self.player.as_ref()?;
        let feet = [p.position.x, p.position.y, p.position.z];
        if let Some(hit) = hit {
            let place: [i32; 3] = std::array::from_fn(|i| hit.pos[i] + hit.face[i]);
            if !inside_player(place, feet) {
                return None;
            }
        }
        // Where the player walks; standing still, where they look.
        let (vx, vz) = (p.velocity.x, p.velocity.z);
        let (dx, dz) = if vx * vx + vz * vz > 0.0004 {
            let len = (vx * vx + vz * vz).sqrt();
            (vx / len, vz / len)
        } else {
            let yaw = f64::from(self.yaw).to_radians();
            (-yaw.sin(), yaw.cos())
        };
        let y = (feet[1] - 0.5).floor() as i32;
        // Only while standing at (or just above) a block's top: not mid-fall.
        if feet[1] - f64::from(y + 1) > 0.6 || feet[1] < f64::from(y + 1) - 0.01 {
            return None;
        }
        let eye = self.eye_position()?;
        let candidates = [
            [feet[0].floor() as i32, y, feet[2].floor() as i32],
            [
                (feet[0] + dx * 0.9).floor() as i32,
                y,
                (feet[2] + dz * 0.9).floor() as i32,
            ],
        ];
        for cell in candidates {
            if !self.bridge_free(cell) {
                continue;
            }
            // Against the neighbour nearest the player first, then the sides, then below.
            let back = if dx.abs() >= dz.abs() {
                [-(dx.signum() as i32), 0, 0]
            } else {
                [0, 0, -(dz.signum() as i32)]
            };
            let sides = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]];
            for off in std::iter::once(back).chain(sides) {
                let n = [cell[0] + off[0], cell[1] + off[1], cell[2] + off[2]];
                if !self.bridge_solid(n) {
                    continue;
                }
                let face = [-off[0], -off[1], -off[2]];
                let point: [f64; 3] =
                    std::array::from_fn(|i| f64::from(n[i]) + 0.5 + f64::from(face[i]) * 0.5);
                let d2: f64 = (0..3).map(|i| (point[i] - eye[i]).powi(2)).sum();
                if d2 > self.block_reach.powi(2) {
                    continue;
                }
                return Some(Hit {
                    pos: n,
                    face,
                    point,
                });
            }
        }
        None
    }

    fn bridge_free(&self, at: [i32; 3]) -> bool {
        let state = self.world.block(at[0], at[1], at[2]);
        self.res.facts().get(state).replaceable
    }

    fn bridge_solid(&self, at: [i32; 3]) -> bool {
        let state = self.world.block(at[0], at[1], at[2]);
        let facts = self.res.facts().get(state);
        !facts.replaceable && facts.full_collision
    }
}

/// A block at `cell` would overlap the player's box (0.6 wide, 1.8 high) standing at `feet`.
fn inside_player(cell: [i32; 3], feet: [f64; 3]) -> bool {
    const HALF: f64 = 0.3;
    const HEIGHT: f64 = 1.8;
    let (x, y, z) = (f64::from(cell[0]), f64::from(cell[1]), f64::from(cell[2]));
    feet[0] + HALF > x
        && feet[0] - HALF < x + 1.0
        && feet[2] + HALF > z
        && feet[2] - HALF < z + 1.0
        && feet[1] + HEIGHT > y
        && feet[1] < y + 1.0
}

#[cfg(test)]
mod tests {
    use super::inside_player;

    #[test]
    fn a_block_at_the_feet_is_inside_and_one_below_is_not() {
        let feet = [0.5, 64.0, 0.5];
        assert!(inside_player([0, 64, 0], feet));
        assert!(inside_player([0, 65, 0], feet));
        assert!(!inside_player([0, 63, 0], feet));
        assert!(!inside_player([1, 64, 0], feet));
        // Hanging over the edge: the box still reaches the next block.
        assert!(inside_player([1, 64, 0], [0.8, 64.0, 0.5]));
    }
}
