use bevy::prelude::*;
use rand::seq::SliceRandom;
use rand::Rng;

use crate::meta::Perks;
use crate::palette;
use crate::player::{Facing, Player, PlayerActivity};

pub const TILE_SIZE: f32 = 16.0;
const ROCK_VARIANTS: usize = 3;
// mineral.png is a 3-frame strip — frames 0/1/2 map to Ore / RichOre / GoldOre tiers.
const MINERAL_TIERS: usize = 3;
pub const MAP_WIDTH: i32 = 60;
pub const MAP_HEIGHT: i32 = 60;

// Asymmetric vision: front-arc sees further than back. Smooth teardrop via dot product —
// radius(dot) = lerp(BACK, FRONT, (dot+1)/2). Sides land at the midpoint.
// Runtime radii come from Perks::vision_{front,back}_tiles() — base values live there.
pub const VISION_FADE_TILES: f32 = 1.0;

// Downwell-style descent: player starts near the top, "deeper" = lower grid.y.
// A player on row y has descended (PLAYER_START.y - y) rows.
pub const PLAYER_START: IVec2 = IVec2::new(30, 57);

// Depth layers by grid.y (smaller y = deeper). Layer_top/bottom refer to the band
// of y values where ore/enemies of that tier spawn.
//   Layer 0 (depth 0-8):   starter area,   very light,     no enemies.
//   Layer 1 (depth 8-22):  shallow,        tier 1 ore,     sparse enemies.
//   Layer 2 (depth 22-38): mid,            tier 1+2 ore,   medium enemies.
//   Layer 3 (depth 38+):   deep / goal,    tier 2+3 ore,   dense enemies + GoldOre.
const LAYER_0_BOT: i32 = 49; // y in [49, 56] → depth 1..=8
const LAYER_1_BOT: i32 = 35; // y in [35, 49]
const LAYER_2_BOT: i32 = 19; // y in [19, 35]
const LAYER_3_BOT: i32 = 2; // y in [2, 19]

// Ore / enemy distribution per layer (counts). Moving deeper exposes higher tiers
// and denser enemies.
const LAYER_0_ORE: u32 = 2;

const LAYER_1_ORE: u32 = 10;

const LAYER_2_ORE: u32 = 6;
const LAYER_2_RICH: u32 = 6;

const LAYER_3_ORE: u32 = 3;
const LAYER_3_RICH: u32 = 10;
const LAYER_3_GOLD: u32 = 3;

const LAYER_1_ENEMIES: u32 = 2;
const LAYER_2_ENEMIES: u32 = 5;
const LAYER_3_ENEMIES: u32 = 8;

// Three mineral tiers map to mineral.png atlas frames 0/1/2:
//   Ore      — tier 0, 6-gold chunks. Common in shallow + filler in mid/deep rings.
//   RichOre  — tier 1, 12-gold chunks. Mid ring onward.
//   GoldOre  — tier 2, 24-gold chunks + triggers Victory. Deep ring exclusive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileKind {
    Rock,
    Dirt,
    Ore,
    RichOre,
    GoldOre,
    Floor,
}

impl TileKind {
    pub fn is_mineable(self) -> bool {
        matches!(
            self,
            TileKind::Dirt | TileKind::Ore | TileKind::RichOre | TileKind::GoldOre
        )
    }

    pub fn is_ore(self) -> bool {
        matches!(
            self,
            TileKind::Ore | TileKind::RichOre | TileKind::GoldOre
        )
    }

    pub fn is_passable(self) -> bool {
        matches!(self, TileKind::Floor)
    }

    pub fn color(self) -> Color {
        match self {
            TileKind::Rock
            | TileKind::Dirt
            | TileKind::Ore
            | TileKind::RichOre
            | TileKind::GoldOre => palette::bg(),
            TileKind::Floor => palette::mid(),
        }
    }
}

#[derive(Component)]
pub struct TileCoord {
    pub x: i32,
    pub y: i32,
}

// Tracks what the tile's sprite currently looks like so we can swap between the
// rock texture and a solid-fill floor when GameMap mutates (mining / restart).
#[derive(Component)]
pub struct TileRender {
    pub kind: TileKind,
    pub variant: usize,
}

#[derive(Resource)]
pub struct RockAssets {
    image: Handle<Image>,
    layout: Handle<TextureAtlasLayout>,
}

#[derive(Resource)]
pub struct MineralAssets {
    image: Handle<Image>,
    layout: Handle<TextureAtlasLayout>,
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
    // Generated at map construction; consumed by the enemy plugin when it spawns entities.
    pub enemy_spawns: Vec<IVec2>,
}

impl GameMap {
    pub fn new() -> Self {
        let mut map = Self {
            tiles: vec![TileKind::Dirt; (MAP_WIDTH * MAP_HEIGHT) as usize],
            enemy_spawns: Vec::new(),
        };

        for x in 0..MAP_WIDTH {
            map.set(x, 0, TileKind::Rock);
            map.set(x, MAP_HEIGHT - 1, TileKind::Rock);
        }
        for y in 0..MAP_HEIGHT {
            map.set(0, y, TileKind::Rock);
            map.set(MAP_WIDTH - 1, y, TileKind::Rock);
        }

        // Player spawn chamber (center).
        for dx in -1..=1 {
            for dy in -1..=1 {
                map.set(PLAYER_START.x + dx, PLAYER_START.y + dy, TileKind::Floor);
            }
        }

        let mut rng = rand::thread_rng();

        // Ore scatter by depth layer — y band sets the tier mix. Deeper = rarer / richer.
        place_ore(&mut map, &mut rng, LAYER_0_ORE, LAYER_0_BOT, MAP_HEIGHT - 2, TileKind::Ore);
        place_ore(&mut map, &mut rng, LAYER_1_ORE, LAYER_1_BOT, LAYER_0_BOT, TileKind::Ore);
        place_ore(&mut map, &mut rng, LAYER_2_ORE, LAYER_2_BOT, LAYER_1_BOT, TileKind::Ore);
        place_ore(&mut map, &mut rng, LAYER_2_RICH, LAYER_2_BOT, LAYER_1_BOT, TileKind::RichOre);
        place_ore(&mut map, &mut rng, LAYER_3_ORE, LAYER_3_BOT, LAYER_2_BOT, TileKind::Ore);
        place_ore(&mut map, &mut rng, LAYER_3_RICH, LAYER_3_BOT, LAYER_2_BOT, TileKind::RichOre);
        place_ore(&mut map, &mut rng, LAYER_3_GOLD, LAYER_3_BOT, LAYER_2_BOT, TileKind::GoldOre);

        // Enemies — carve a 3x3 Floor chamber at each spawn so they can patrol inside.
        let enemy_spawns = pick_enemy_spawns(&mut rng);
        for spawn in &enemy_spawns {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    map.set(spawn.x + dx, spawn.y + dy, TileKind::Floor);
                }
            }
        }
        map.enemy_spawns = enemy_spawns;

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

// Returns (PLAYER_START.y - grid.y) — how many rows a given tile is below the start.
pub fn depth_at(grid: IVec2) -> i32 {
    (PLAYER_START.y - grid.y).max(0)
}

fn band_tile(rng: &mut impl Rng, y_min: i32, y_max: i32) -> Option<IVec2> {
    // y in [y_min, y_max) — clamp to the interior so we never pick a border Rock cell.
    // One-shot sample; callers re-roll when placement constraints (Dirt / spacing) fail.
    let y_lo = y_min.max(2);
    let y_hi = y_max.min(MAP_HEIGHT - 2);
    if y_lo >= y_hi {
        return None;
    }
    let x = rng.gen_range(2..MAP_WIDTH - 2);
    let y = rng.gen_range(y_lo..y_hi);
    Some(IVec2::new(x, y))
}

// Split the layer's x-range into vertical stripes and round-robin placements across
// them. Pure uniform random can bunch every ore in one corner and leave entire sides
// barren; striping guarantees horizontal coverage so any descent direction hits
// something within a reasonable distance.
fn place_ore(
    map: &mut GameMap,
    rng: &mut impl Rng,
    count: u32,
    y_min: i32,
    y_max: i32,
    kind: TileKind,
) {
    let y_lo = y_min.max(2);
    let y_hi = y_max.min(MAP_HEIGHT - 2);
    if count == 0 || y_lo >= y_hi {
        return;
    }
    let x_lo = 2;
    let x_hi = MAP_WIDTH - 2;
    let stripes = count.min(4);
    let stripe_width = (x_hi - x_lo) as f32 / stripes as f32;

    // Quota: floor(count / stripes) to every stripe, then drop the `count % stripes`
    // remainders into randomly chosen stripes so the "extra" ore doesn't always land
    // in the same columns across runs.
    let base = count / stripes;
    let extras = (count % stripes) as usize;
    let mut shuffled: Vec<u32> = (0..stripes).collect();
    shuffled.shuffle(rng);
    let extra_stripes = &shuffled[..extras];

    for s in 0..stripes {
        let quota = base + if extra_stripes.contains(&s) { 1 } else { 0 };
        let bx_lo = x_lo + (s as f32 * stripe_width) as i32;
        let bx_hi = (x_lo + ((s + 1) as f32 * stripe_width) as i32).min(x_hi);
        if bx_lo >= bx_hi {
            continue;
        }
        for _ in 0..quota {
            for _ in 0..40 {
                let x = rng.gen_range(bx_lo..bx_hi);
                let y = rng.gen_range(y_lo..y_hi);
                if matches!(map.get(x, y), Some(TileKind::Dirt)) {
                    map.set(x, y, kind);
                    break;
                }
            }
        }
    }
}

fn pick_enemy_spawns(rng: &mut impl Rng) -> Vec<IVec2> {
    let plan = [
        (LAYER_1_ENEMIES, LAYER_1_BOT, LAYER_0_BOT),
        (LAYER_2_ENEMIES, LAYER_2_BOT, LAYER_1_BOT),
        (LAYER_3_ENEMIES, LAYER_3_BOT, LAYER_2_BOT),
    ];
    let mut spawns: Vec<IVec2> = Vec::new();
    for (count, y_min, y_max) in plan {
        let mut placed = 0u32;
        for _ in 0..(count * 8) {
            if placed >= count {
                break;
            }
            let Some(pos) = band_tile(rng, y_min, y_max) else {
                continue;
            };
            // Spacing: keep at least 4 tiles between enemy spawns so chambers don't overlap
            // and patrols don't immediately collide.
            let too_close = spawns
                .iter()
                .any(|other| (*other - pos).as_vec2().length() < 4.0);
            if too_close {
                continue;
            }
            // Avoid dropping enemies on top of the player start chamber.
            if (pos - PLAYER_START).as_vec2().length() < 4.0 {
                continue;
            }
            spawns.push(pos);
            placed += 1;
        }
    }
    spawns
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
    has_line_of_sight_penetrating(from, to, map, 0)
}

// Like `has_line_of_sight`, but permits the ray to cross up to `penetration` non-passable
// cells before being blocked. Used by the Forward Sight perk so the player can peer through
// rock/ore layers in their facing direction. Enemy detection keeps penetration = 0.
pub fn has_line_of_sight_penetrating(
    from: IVec2,
    to: IVec2,
    map: &GameMap,
    mut penetration: u32,
) -> bool {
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
                if penetration == 0 {
                    return false;
                }
                penetration -= 1;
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
                if penetration == 0 {
                    return false;
                }
                penetration -= 1;
            }
        }
    }
}

pub struct TilePlugin;

impl Plugin for TilePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(GameMap::new())
            .add_systems(PreStartup, (load_rock_assets, load_mineral_assets))
            .add_systems(Startup, spawn_tiles)
            .add_systems(Update, (update_tile_visibility, update_fog_targets));
    }
}

fn load_rock_assets(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut layouts: ResMut<Assets<TextureAtlasLayout>>,
) {
    let image = asset_server.load("sprites/rock.png");
    let layout = layouts.add(TextureAtlasLayout::from_grid(
        UVec2::splat(TILE_SIZE as u32),
        ROCK_VARIANTS as u32,
        1,
        None,
        None,
    ));
    commands.insert_resource(RockAssets { image, layout });
}

fn load_mineral_assets(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut layouts: ResMut<Assets<TextureAtlasLayout>>,
) {
    let image = asset_server.load("sprites/mineral.png");
    let layout = layouts.add(TextureAtlasLayout::from_grid(
        UVec2::splat(TILE_SIZE as u32),
        MINERAL_TIERS as u32,
        1,
        None,
        None,
    ));
    commands.insert_resource(MineralAssets { image, layout });
}

fn rock_sprite(rock: &RockAssets, variant: usize) -> Sprite {
    Sprite {
        image: rock.image.clone(),
        texture_atlas: Some(TextureAtlas {
            layout: rock.layout.clone(),
            index: variant,
        }),
        custom_size: Some(Vec2::splat(TILE_SIZE)),
        ..default()
    }
}

fn mineral_sprite(mineral: &MineralAssets, tier: usize) -> Sprite {
    Sprite {
        image: mineral.image.clone(),
        texture_atlas: Some(TextureAtlas {
            layout: mineral.layout.clone(),
            index: tier,
        }),
        custom_size: Some(Vec2::splat(TILE_SIZE)),
        ..default()
    }
}

// During Bumping the player's transform oscillates ±BUMP_NUDGE_DIST around its grid cell.
// Fog/LOS/camera should treat the player as anchored at the grid cell — otherwise the bump
// nudge propagates into vision cone fade and camera jitter, making the screen flicker.
pub fn player_logical_world(player: &Player, player_tf: &Transform) -> Vec2 {
    if matches!(player.activity, PlayerActivity::Bumping { .. }) {
        let pos = tile_world_pos(player.grid_pos.x, player.grid_pos.y);
        Vec2::new(pos.x, pos.y)
    } else {
        Vec2::new(player_tf.translation.x, player_tf.translation.y)
    }
}

pub fn fog_visibility(
    target_world: Vec2,
    target_grid: IVec2,
    player_world: Vec2,
    player_grid: IVec2,
    player_facing: Facing,
    map: &GameMap,
    radius_front: f32,
    radius_back: f32,
    penetration_forward: u32,
) -> f32 {
    let offset = target_world - player_world;
    let dist_tiles = offset.length() / TILE_SIZE;

    // Direction-dependent radius: front = radius_front, back = radius_back, smooth lerp via dot.
    // When target == player, dir is zero → dot=0 → midpoint, but dist_tiles=0 means we
    // return 1.0 below regardless.
    let facing_vec = player_facing.delta().as_vec2();
    let dir = offset.try_normalize().unwrap_or(Vec2::ZERO);
    let dot = dir.dot(facing_vec);
    let t = (dot + 1.0) * 0.5;
    let radius = radius_back + (radius_front - radius_back) * t;

    let outer = radius + VISION_FADE_TILES * 0.5;
    if dist_tiles >= outer {
        return 0.0;
    }
    // Forward Sight perk: peer through N layers of rock, but only for targets in the forward
    // half-plane (dot > 0). Otherwise the perk becomes an omnidirectional x-ray, which neither
    // matches its name nor the intended trade-off (turn to look, commit to a direction).
    let penetration = if dot > 0.0 { penetration_forward } else { 0 };
    if !has_line_of_sight_penetrating(player_grid, target_grid, map, penetration) {
        return 0.0;
    }
    let inner = radius - VISION_FADE_TILES * 0.5;
    if dist_tiles <= inner {
        1.0
    } else {
        1.0 - (dist_tiles - inner) / VISION_FADE_TILES
    }
}

fn spawn_tiles(
    mut commands: Commands,
    map: Res<GameMap>,
    rock: Res<RockAssets>,
    mineral: Res<MineralAssets>,
) {
    let mut rng = rand::thread_rng();
    for y in 0..MAP_HEIGHT {
        for x in 0..MAP_WIDTH {
            let kind = map.get(x, y).unwrap();
            let variant = rng.gen_range(0..ROCK_VARIANTS);
            let sprite = sprite_for_tile(kind, variant, &rock, &mineral);
            commands.spawn((
                TileCoord { x, y },
                TileRender { kind, variant },
                sprite,
                Transform::from_translation(tile_world_pos(x, y)),
            ));
        }
    }
}

fn sprite_for_tile(
    kind: TileKind,
    variant: usize,
    rock: &RockAssets,
    mineral: &MineralAssets,
) -> Sprite {
    match kind {
        TileKind::Floor | TileKind::Rock => {
            Sprite::from_color(kind.color(), Vec2::splat(TILE_SIZE))
        }
        TileKind::Ore => mineral_sprite(mineral, 0),
        TileKind::RichOre => mineral_sprite(mineral, 1.min(MINERAL_TIERS - 1)),
        TileKind::GoldOre => mineral_sprite(mineral, 2.min(MINERAL_TIERS - 1)),
        TileKind::Dirt => rock_sprite(rock, variant),
    }
}

fn update_tile_visibility(
    map: Res<GameMap>,
    rock: Res<RockAssets>,
    mineral: Res<MineralAssets>,
    perks: Res<Perks>,
    players: Query<(&Player, &Transform)>,
    mut query: Query<(&TileCoord, &mut TileRender, &mut Sprite, &mut Visibility)>,
) {
    let Ok((player, player_tf)) = players.single() else {
        return;
    };
    let player_world = player_logical_world(player, player_tf);
    let player_grid = player.grid_pos;
    let player_facing = player.facing;
    let radius_front = perks.vision_front_tiles();
    let radius_back = perks.vision_back_tiles();
    let penetration_forward = perks.vision_front_penetration();
    let bg = palette::bg();
    for (coord, mut render, mut sprite, mut visibility) in &mut query {
        let Some(kind) = map.get(coord.x, coord.y) else {
            continue;
        };
        if render.kind != kind {
            *sprite = sprite_for_tile(kind, render.variant, &rock, &mineral);
            render.kind = kind;
        }
        let tile_pos = tile_world_pos(coord.x, coord.y).truncate();
        let target_grid = IVec2::new(coord.x, coord.y);
        let vis = fog_visibility(
            tile_pos,
            target_grid,
            player_world,
            player_grid,
            player_facing,
            &map,
            radius_front,
            radius_back,
            penetration_forward,
        );
        // Hide fully out-of-vision tiles entirely — rock texture has pure-black
        // pixels that stay #000000 even when tinted to BG, punching holes darker
        // than clear_color and betraying floor/wall layout outside the sight cone.
        if vis <= 0.0 {
            *visibility = Visibility::Hidden;
            continue;
        }
        *visibility = Visibility::Visible;
        // Undug tiles: tint texture between BG (edge fade) and WHITE (full colors).
        // Floor and Rock are solid fills — lerp their own color (mid / bg).
        // Ore tiers 1/2 render with plain WHITE tint — their sprite frames (1/2/3 red
        // dots) communicate the rank. GoldOre gets the endgame gold tint.
        let visible_tint = match kind {
            TileKind::Floor | TileKind::Rock => kind.color(),
            TileKind::GoldOre => Color::srgb(1.0, 0.82, 0.32),
            _ => Color::WHITE,
        };
        sprite.color = palette::lerp(bg, visible_tint, vis);
    }
}

fn update_fog_targets(
    map: Res<GameMap>,
    perks: Res<Perks>,
    players: Query<(&Player, &Transform)>,
    mut targets: Query<(&FogTarget, &Transform, &mut Sprite), Without<Player>>,
) {
    let Ok((player, player_tf)) = players.single() else {
        return;
    };
    let player_world = player_logical_world(player, player_tf);
    let player_grid = player.grid_pos;
    let player_facing = player.facing;
    let radius_front = perks.vision_front_tiles();
    let radius_back = perks.vision_back_tiles();
    let penetration_forward = perks.vision_front_penetration();
    for (fog, tf, mut sprite) in &mut targets {
        let pos = Vec2::new(tf.translation.x, tf.translation.y);
        let target_grid = world_to_grid(pos);
        let vis = fog_visibility(
            pos,
            target_grid,
            player_world,
            player_grid,
            player_facing,
            &map,
            radius_front,
            radius_back,
            penetration_forward,
        );
        sprite.color = fog.base_color.with_alpha(vis);
    }
}
