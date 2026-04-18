use bevy::prelude::*;

use crate::palette;
use crate::player::Player;

pub const TILE_SIZE: f32 = 16.0;
pub const MAP_WIDTH: i32 = 30;
pub const MAP_HEIGHT: i32 = 20;

pub const VISION_RADIUS_TILES: f32 = 2.0;
pub const VISION_FADE_TILES: f32 = 1.0;

pub const PLAYER_START: IVec2 = IVec2::new(15, 10);

pub const ENEMY_SPAWNS: &[IVec2] = &[
    IVec2::new(24, 6),
    IVec2::new(23, 14),
    IVec2::new(11, 15),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileKind {
    Rock,
    Dirt,
    Ore,
    Floor,
}

impl TileKind {
    pub fn is_mineable(self) -> bool {
        matches!(self, TileKind::Dirt | TileKind::Ore)
    }

    pub fn is_passable(self) -> bool {
        matches!(self, TileKind::Floor)
    }

    pub fn color(self) -> Color {
        match self {
            TileKind::Rock | TileKind::Dirt | TileKind::Ore => palette::bg(),
            TileKind::Floor => palette::mid(),
        }
    }
}

#[derive(Component)]
pub struct TileCoord {
    pub x: i32,
    pub y: i32,
}

// Sprites that fade with vision. Use alpha (not color lerp) — opaque sprites above pulse z=0.3
// punch silhouettes into the wave behind them, so any new child/decoration above that layer
// also needs alpha-fading (see enemy_eye_fog for the pattern).
#[derive(Component)]
pub struct FogTarget {
    pub base_color: Color,
}

#[derive(Resource)]
pub struct GameMap {
    tiles: Vec<TileKind>,
}

impl GameMap {
    pub fn new() -> Self {
        let mut map = Self {
            tiles: vec![TileKind::Dirt; (MAP_WIDTH * MAP_HEIGHT) as usize],
        };

        for x in 0..MAP_WIDTH {
            map.set(x, 0, TileKind::Rock);
            map.set(x, MAP_HEIGHT - 1, TileKind::Rock);
        }
        for y in 0..MAP_HEIGHT {
            map.set(0, y, TileKind::Rock);
            map.set(MAP_WIDTH - 1, y, TileKind::Rock);
        }

        for dx in -1..=1 {
            for dy in -1..=1 {
                map.set(PLAYER_START.x + dx, PLAYER_START.y + dy, TileKind::Floor);
            }
        }

        for spawn in ENEMY_SPAWNS {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    map.set(spawn.x + dx, spawn.y + dy, TileKind::Floor);
                }
            }
        }

        for &(x, y) in &[
            (8, 4),
            (20, 18),
            (26, 9),
            (3, 16),
            (13, 3),
            (27, 2),
            (2, 5),
        ] {
            map.set(x, y, TileKind::Ore);
        }

        map
    }

    fn idx(x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= MAP_WIDTH || y >= MAP_HEIGHT {
            None
        } else {
            Some((y * MAP_WIDTH + x) as usize)
        }
    }

    pub fn get(&self, x: i32, y: i32) -> Option<TileKind> {
        Self::idx(x, y).map(|i| self.tiles[i])
    }

    pub fn set(&mut self, x: i32, y: i32, kind: TileKind) {
        if let Some(i) = Self::idx(x, y) {
            self.tiles[i] = kind;
        }
    }
}

pub fn tile_world_pos(x: i32, y: i32) -> Vec3 {
    let half_w = (MAP_WIDTH as f32 - 1.0) * TILE_SIZE / 2.0;
    let half_h = (MAP_HEIGHT as f32 - 1.0) * TILE_SIZE / 2.0;
    Vec3::new(
        x as f32 * TILE_SIZE - half_w,
        y as f32 * TILE_SIZE - half_h,
        0.0,
    )
}

pub fn world_to_grid(world: Vec2) -> IVec2 {
    let half_w = (MAP_WIDTH as f32 - 1.0) * TILE_SIZE / 2.0;
    let half_h = (MAP_HEIGHT as f32 - 1.0) * TILE_SIZE / 2.0;
    IVec2::new(
        ((world.x + half_w) / TILE_SIZE).round() as i32,
        ((world.y + half_h) / TILE_SIZE).round() as i32,
    )
}

pub fn has_line_of_sight(from: IVec2, to: IVec2, map: &GameMap) -> bool {
    if from == to {
        return true;
    }
    let dx = (to.x - from.x).abs();
    let dy = (to.y - from.y).abs();
    let sx: i32 = if to.x > from.x { 1 } else { -1 };
    let sy: i32 = if to.y > from.y { 1 } else { -1 };
    let mut x = from.x;
    let mut y = from.y;
    let mut err = dx - dy;
    loop {
        let e2 = 2 * err;
        let step_x = e2 > -dy;
        let step_y = e2 < dx;

        if step_x && step_y {
            let side1_blocked = map
                .get(x + sx, y)
                .map(|k| !k.is_passable())
                .unwrap_or(true);
            let side2_blocked = map
                .get(x, y + sy)
                .map(|k| !k.is_passable())
                .unwrap_or(true);
            if side1_blocked && side2_blocked {
                return false;
            }
        }

        if step_x {
            err -= dy;
            x += sx;
        }
        if step_y {
            err += dx;
            y += sy;
        }

        if x == to.x && y == to.y {
            return true;
        }
        if let Some(kind) = map.get(x, y) {
            if !kind.is_passable() {
                return false;
            }
        }
    }
}

pub struct TilePlugin;

impl Plugin for TilePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(GameMap::new())
            .add_systems(Startup, spawn_tiles)
            .add_systems(Update, (update_tile_visibility, update_fog_targets));
    }
}

pub fn fog_visibility(
    target_world: Vec2,
    target_grid: IVec2,
    player_world: Vec2,
    player_grid: IVec2,
    map: &GameMap,
) -> f32 {
    let dist_tiles = target_world.distance(player_world) / TILE_SIZE;
    let outer = VISION_RADIUS_TILES + VISION_FADE_TILES * 0.5;
    if dist_tiles >= outer {
        return 0.0;
    }
    if !has_line_of_sight(player_grid, target_grid, map) {
        return 0.0;
    }
    let inner = VISION_RADIUS_TILES - VISION_FADE_TILES * 0.5;
    if dist_tiles <= inner {
        1.0
    } else {
        1.0 - (dist_tiles - inner) / VISION_FADE_TILES
    }
}

fn spawn_tiles(mut commands: Commands, map: Res<GameMap>) {
    for y in 0..MAP_HEIGHT {
        for x in 0..MAP_WIDTH {
            let kind = map.get(x, y).unwrap();
            commands.spawn((
                TileCoord { x, y },
                Sprite::from_color(kind.color(), Vec2::splat(TILE_SIZE)),
                Transform::from_translation(tile_world_pos(x, y)),
            ));
        }
    }
}

fn update_tile_visibility(
    map: Res<GameMap>,
    players: Query<(&Player, &Transform)>,
    mut query: Query<(&TileCoord, &mut Sprite)>,
) {
    let Ok((player, player_tf)) = players.single() else {
        return;
    };
    let player_world = Vec2::new(player_tf.translation.x, player_tf.translation.y);
    let player_grid = player.grid_pos;
    let bg = palette::bg();
    for (coord, mut sprite) in &mut query {
        let Some(kind) = map.get(coord.x, coord.y) else {
            continue;
        };
        let tile_pos = tile_world_pos(coord.x, coord.y).truncate();
        let target_grid = IVec2::new(coord.x, coord.y);
        let vis = fog_visibility(tile_pos, target_grid, player_world, player_grid, &map);
        sprite.color = palette::lerp(bg, kind.color(), vis);
    }
}

fn update_fog_targets(
    map: Res<GameMap>,
    players: Query<(&Player, &Transform)>,
    mut targets: Query<(&FogTarget, &Transform, &mut Sprite), Without<Player>>,
) {
    let Ok((player, player_tf)) = players.single() else {
        return;
    };
    let player_world = Vec2::new(player_tf.translation.x, player_tf.translation.y);
    let player_grid = player.grid_pos;
    for (fog, tf, mut sprite) in &mut targets {
        let pos = Vec2::new(tf.translation.x, tf.translation.y);
        let target_grid = world_to_grid(pos);
        let vis = fog_visibility(pos, target_grid, player_world, player_grid, &map);
        sprite.color = fog.base_color.with_alpha(vis);
    }
}
