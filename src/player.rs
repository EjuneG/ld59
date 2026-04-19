use bevy::prelude::*;
use rand::Rng;

use crate::audio::{PlaySfx, SfxKind};
use crate::enemy::{Enemy, EnemyMode};
use crate::gold::{OreMined, GOLD_ORE_PARTICLES, ORE_PARTICLES, RICH_ORE_PARTICLES};
use crate::meta::Perks;
use crate::palette;
use crate::tile::{tile_world_pos, GameMap, TileKind, PLAYER_START, TILE_SIZE};
use crate::{GameState, ScreenShake};

// Move speed and mining hit counts now live on the Perks resource.
// See meta.rs for base (0.24, 3/6) and upgrade tiers.
const BUMP_DURATION: f32 = 0.32;
const BUMP_NUDGE_DIST: f32 = 3.0;
// Used by Facing::eye_offset() — enemies still indicate facing via a child eye sprite.
const EYE_OFFSET: f32 = 3.0;

const HIT_PARTICLE_COUNT: usize = 4;
const HIT_PARTICLE_COUNT_BREAK: usize = 14;
const HIT_PARTICLE_SIZE: f32 = 2.0;
const HIT_PARTICLE_LIFETIME: f32 = 0.32;
const HIT_PARTICLE_LIFETIME_BREAK: f32 = 0.48;
const HIT_PARTICLE_SPEED: f32 = 34.0;
const HIT_PARTICLE_SPEED_BREAK: f32 = 62.0;
const HIT_PARTICLE_SPREAD: f32 = 0.7;
const HIT_FLASH_LIFETIME: f32 = 0.22;
const HIT_FLASH_LIFETIME_BREAK: f32 = 0.34;
const HIT_FLASH_ALPHA: f32 = 0.9;
const HIT_FLASH_SIZE: f32 = TILE_SIZE;
const HIT_FLASH_SIZE_BREAK: f32 = TILE_SIZE * 1.5;

const TRAUMA_HIT: f32 = 0.28;
const TRAUMA_BREAK_ROCK: f32 = 0.48;
const TRAUMA_BREAK_ORE: f32 = 0.65;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    Up,
    Down,
    Left,
    Right,
}

impl Facing {
    pub fn delta(self) -> IVec2 {
        match self {
            Self::Up => IVec2::new(0, 1),
            Self::Down => IVec2::new(0, -1),
            Self::Left => IVec2::new(-1, 0),
            Self::Right => IVec2::new(1, 0),
        }
    }

    pub fn eye_offset(self) -> Vec2 {
        match self {
            Self::Up => Vec2::new(0.0, EYE_OFFSET),
            Self::Down => Vec2::new(0.0, -EYE_OFFSET),
            Self::Left => Vec2::new(-EYE_OFFSET, 0.0),
            Self::Right => Vec2::new(EYE_OFFSET, 0.0),
        }
    }

    // Sprite art is drawn pointing Up, so Up is the zero rotation.
    pub fn rotation_radians(self) -> f32 {
        match self {
            Self::Up => 0.0,
            Self::Left => std::f32::consts::FRAC_PI_2,
            Self::Down => std::f32::consts::PI,
            Self::Right => -std::f32::consts::FRAC_PI_2,
        }
    }
}

pub enum PlayerActivity {
    Idle,
    Moving {
        from: IVec2,
        to: IVec2,
        timer: Timer,
    },
    Bumping {
        target: IVec2,
        timer: Timer,
    },
    // Triggered by enemy collision. `to == from` when the knockback direction
    // was wall-blocked (bumped = true → ping-pong visual, no grid change).
    Knockback {
        from: IVec2,
        to: IVec2,
        push: Vec2,
        bumped: bool,
        timer: Timer,
    },
}

// Knockback feel: short sharp recoil. Longer than this and the player feels
// like they've lost control; shorter and the hit doesn't read.
pub const KNOCKBACK_DURATION: f32 = 0.18;
// Fraction of a tile the bump-only knockback actually displaces — just enough
// to sell the impact without looking like a full step.
pub const KNOCKBACK_BUMP_FRAC: f32 = 0.4;
// 2s of mercy after a hit — long enough for a pinned player to pivot and dig
// an escape line, short enough that re-engaging mid-run still matters.
pub const INVULN_DURATION: f32 = 2.0;

#[derive(Component)]
pub struct Player {
    pub grid_pos: IVec2,
    pub facing: Facing,
    pub activity: PlayerActivity,
    pub mining_progress: Option<(IVec2, u8)>,
    // Ticks down during i-frames after a hit. Collision is ignored while
    // unfinished, body sprite blinks to signal the state.
    pub invuln: Timer,
}

#[derive(Component)]
pub struct PlayerBody;

#[derive(Component)]
pub struct MiningParticle {
    vel: Vec2,
    age: f32,
    lifetime: f32,
}

#[derive(Component)]
pub struct MiningFlash {
    age: f32,
    lifetime: f32,
    peak_alpha: f32,
}

pub struct PlayerPlugin;

// Build a timer that's already finished — used as the "no invuln" initial
// state so we don't have to wrap it in an Option.
pub fn finished_timer() -> Timer {
    let mut t = Timer::from_seconds(INVULN_DURATION, TimerMode::Once);
    t.tick(std::time::Duration::from_secs_f32(INVULN_DURATION + 1.0));
    t
}

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_player).add_systems(
            Update,
            (
                (player_input, player_move, player_bump_tick)
                    .chain()
                    .run_if(in_state(GameState::Playing)),
                (
                    update_player_facing,
                    update_mining_particles,
                    update_mining_flashes,
                    tick_player_invuln,
                    blink_player_invuln,
                ),
            ),
        );
    }
}

fn spawn_player(mut commands: Commands, asset_server: Res<AssetServer>) {
    let start = PLAYER_START;
    let start_world = tile_world_pos(start.x, start.y) + Vec3::Z;
    let body_image = asset_server.load("sprites/player.png");

    commands
        .spawn((
            Player {
                grid_pos: start,
                facing: Facing::Down,
                activity: PlayerActivity::Idle,
                mining_progress: None,
                invuln: finished_timer(),
            },
            Transform::from_translation(start_world),
            Visibility::default(),
        ))
        .with_children(|parent| {
            parent.spawn((
                PlayerBody,
                Sprite::from_image(body_image),
                Transform::default(),
            ));
        });
}

fn player_input(
    input: Res<ButtonInput<KeyCode>>,
    mut query: Query<&mut Player>,
    map: Res<GameMap>,
    perks: Res<Perks>,
    enemies: Query<(Entity, &Enemy)>,
    mut commands: Commands,
    mut sfx_messages: MessageWriter<PlaySfx>,
) {
    let Ok(mut player) = query.single_mut() else {
        return;
    };

    let dir_held = if input.pressed(KeyCode::KeyW) || input.pressed(KeyCode::ArrowUp) {
        Some(Facing::Up)
    } else if input.pressed(KeyCode::KeyS) || input.pressed(KeyCode::ArrowDown) {
        Some(Facing::Down)
    } else if input.pressed(KeyCode::KeyA) || input.pressed(KeyCode::ArrowLeft) {
        Some(Facing::Left)
    } else if input.pressed(KeyCode::KeyD) || input.pressed(KeyCode::ArrowRight) {
        Some(Facing::Right)
    } else {
        None
    };

    if !matches!(player.activity, PlayerActivity::Idle) {
        return;
    }

    let Some(f) = dir_held else {
        return;
    };
    player.facing = f;
    let target = player.grid_pos + f.delta();
    let Some(kind) = map.get(target.x, target.y) else {
        return;
    };

    if kind.is_passable() {
        // Backstab drill: if the floor tile has an enemy whose back is turned (same
        // facing as the player) and is unaware (Patrol or Returning), the drill kills
        // them as you step in. Without the perk, stepping in = collision = game over.
        if perks.backstab {
            if let Some((enemy_entity, _)) = enemies.iter().find(|(_, e)| {
                e.grid_pos == target
                    && e.facing == f
                    && matches!(e.mode, EnemyMode::Patrol | EnemyMode::Returning)
            }) {
                commands.entity(enemy_entity).despawn();
                sfx_messages.write(PlaySfx::new(SfxKind::HitOre).with_speed(1.4));
            }
        }
        player.mining_progress = None;
        player.activity = PlayerActivity::Moving {
            from: player.grid_pos,
            to: target,
            timer: Timer::from_seconds(perks.move_duration(), TimerMode::Once),
        };
    } else if kind.is_mineable() {
        player.activity = PlayerActivity::Bumping {
            target,
            timer: Timer::from_seconds(BUMP_DURATION, TimerMode::Once),
        };
    }
}

fn player_move(time: Res<Time>, mut query: Query<(&mut Player, &mut Transform)>) {
    let Ok((mut player, mut transform)) = query.single_mut() else {
        return;
    };

    let (new_pos, completed) = match &mut player.activity {
        PlayerActivity::Moving { from, to, timer } => {
            timer.tick(time.delta());
            let from_val = *from;
            let to_val = *to;
            let dur = timer.duration().as_secs_f32();
            let t = if dur > 0.0 {
                (timer.elapsed_secs() / dur).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let from_world = tile_world_pos(from_val.x, from_val.y);
            let to_world = tile_world_pos(to_val.x, to_val.y);
            let pos = from_world.lerp(to_world, t);
            transform.translation.x = pos.x;
            transform.translation.y = pos.y;
            (to_val, timer.is_finished())
        }
        PlayerActivity::Knockback { from, to, push, bumped, timer } => {
            timer.tick(time.delta());
            let from_val = *from;
            let to_val = *to;
            let push_val = *push;
            let bumped_val = *bumped;
            let dur = timer.duration().as_secs_f32();
            let t = if dur > 0.0 {
                (timer.elapsed_secs() / dur).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let from_world = tile_world_pos(from_val.x, from_val.y);
            if bumped_val {
                // Wall-blocked: ping-pong against the wall — peak displacement
                // mid-animation, snap back to origin. sin(πt) is 0→1→0 over [0,1].
                let bump = (t * std::f32::consts::PI).sin();
                let offset = push_val * (TILE_SIZE * KNOCKBACK_BUMP_FRAC) * bump;
                transform.translation.x = from_world.x + offset.x;
                transform.translation.y = from_world.y + offset.y;
            } else {
                let to_world = tile_world_pos(to_val.x, to_val.y);
                let pos = from_world.lerp(to_world, t);
                transform.translation.x = pos.x;
                transform.translation.y = pos.y;
            }
            (to_val, timer.is_finished())
        }
        _ => return,
    };

    if completed {
        player.grid_pos = new_pos;
        player.activity = PlayerActivity::Idle;
    }
}

fn tick_player_invuln(time: Res<Time>, mut players: Query<&mut Player>) {
    for mut player in &mut players {
        if !player.invuln.is_finished() {
            player.invuln.tick(time.delta());
        }
    }
}

// Blink the body sprite at ~7 Hz during i-frames so the mercy window reads
// clearly. Sprite color returns to full mid() once invuln finishes.
fn blink_player_invuln(
    time: Res<Time>,
    players: Query<(&Player, &Children)>,
    mut bodies: Query<&mut Sprite, With<PlayerBody>>,
) {
    for (player, children) in &players {
        let alpha = if player.invuln.is_finished() {
            1.0
        } else {
            // Square-wave blink — hard on/off reads sharper than a sine fade.
            let phase = (time.elapsed_secs() * 14.0).sin();
            if phase > 0.0 { 1.0 } else { 0.25 }
        };
        for child in children.iter() {
            if let Ok(mut sprite) = bodies.get_mut(child) {
                sprite.color = Color::WHITE.with_alpha(alpha);
            }
        }
    }
}

fn player_bump_tick(
    time: Res<Time>,
    mut players: Query<(&mut Player, &mut Transform)>,
    mut map: ResMut<GameMap>,
    mut commands: Commands,
    mut ore_messages: MessageWriter<OreMined>,
    mut sfx_messages: MessageWriter<PlaySfx>,
    mut shake: ResMut<ScreenShake>,
    perks: Res<Perks>,
) {
    let Ok((mut player, mut transform)) = players.single_mut() else {
        return;
    };

    let (target, completed) = match &mut player.activity {
        PlayerActivity::Bumping { target, timer } => {
            timer.tick(time.delta());
            (*target, timer.is_finished())
        }
        _ => return,
    };

    let from_world = tile_world_pos(player.grid_pos.x, player.grid_pos.y);
    let to_world = tile_world_pos(target.x, target.y);
    let dir = (Vec2::new(to_world.x - from_world.x, to_world.y - from_world.y))
        .normalize_or_zero();

    if !completed {
        let progress = match &player.activity {
            PlayerActivity::Bumping { timer, .. } => {
                let dur = timer.duration().as_secs_f32();
                if dur > 0.0 {
                    (timer.elapsed_secs() / dur).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            _ => 1.0,
        };
        let nudge_factor = 1.0 - (1.0 - progress).powi(3);
        let nudge = nudge_factor * BUMP_NUDGE_DIST;
        transform.translation.x = from_world.x + dir.x * nudge;
        transform.translation.y = from_world.y + dir.y * nudge;
        return;
    }

    transform.translation.x = from_world.x;
    transform.translation.y = from_world.y;

    let new_hits = match player.mining_progress {
        Some((tg, h)) if tg == target => h + 1,
        _ => 1,
    };

    let impact = Vec2::new(
        from_world.x + dir.x * (TILE_SIZE * 0.5),
        from_world.y + dir.y * (TILE_SIZE * 0.5),
    );
    let tile_center = Vec2::new(to_world.x, to_world.y);
    let target_kind = map.get(target.x, target.y);
    let threshold = match target_kind {
        Some(TileKind::Dirt) => perks.hits_dirt(),
        // All ore tiers share the same threshold — drill upgrades apply equally.
        Some(k) if k.is_ore() => perks.hits_ore(),
        _ => perks.hits_dirt(),
    };
    let is_break = new_hits >= threshold;
    let is_ore = target_kind.map(|k| k.is_ore()).unwrap_or(false);
    let sfx = if is_ore {
        SfxKind::HitOre
    } else {
        SfxKind::HitRock
    };

    let mut rng = rand::thread_rng();
    let speed = if is_break {
        rng.gen_range(1.18..=1.32)
    } else {
        rng.gen_range(0.94..=1.06)
    };
    sfx_messages.write(PlaySfx::new(sfx).with_speed(speed));

    if is_break {
        spawn_hit_flash_break(&mut commands, tile_center);
        spawn_hit_particles_break(&mut commands, tile_center, is_ore);
        shake.add(if is_ore {
            TRAUMA_BREAK_ORE
        } else {
            TRAUMA_BREAK_ROCK
        });
    } else {
        spawn_hit_flash(&mut commands, tile_center);
        spawn_hit_particles(&mut commands, impact, -dir);
        shake.add(TRAUMA_HIT);
    }

    if is_break {
        if let Some(kind) = target_kind {
            match kind {
                TileKind::Dirt => {
                    map.set(target.x, target.y, TileKind::Floor);
                }
                TileKind::Ore => {
                    map.set(target.x, target.y, TileKind::Floor);
                    ore_messages.write(OreMined {
                        world_pos: tile_center,
                        particles: ORE_PARTICLES,
                        is_gold: false,
                    });
                }
                TileKind::RichOre => {
                    map.set(target.x, target.y, TileKind::Floor);
                    ore_messages.write(OreMined {
                        world_pos: tile_center,
                        particles: RICH_ORE_PARTICLES,
                        is_gold: false,
                    });
                }
                TileKind::GoldOre => {
                    map.set(target.x, target.y, TileKind::Floor);
                    ore_messages.write(OreMined {
                        world_pos: tile_center,
                        particles: GOLD_ORE_PARTICLES,
                        is_gold: true,
                    });
                }
                _ => {}
            }
        }
        player.mining_progress = None;
    } else {
        player.mining_progress = Some((target, new_hits));
    }


    player.activity = PlayerActivity::Idle;
}

fn spawn_hit_flash(commands: &mut Commands, pos: Vec2) {
    commands.spawn((
        MiningFlash {
            age: 0.0,
            lifetime: HIT_FLASH_LIFETIME,
            peak_alpha: HIT_FLASH_ALPHA,
        },
        Sprite::from_color(
            palette::mid().with_alpha(HIT_FLASH_ALPHA),
            Vec2::splat(HIT_FLASH_SIZE),
        ),
        Transform::from_xyz(pos.x, pos.y, 0.45),
    ));
}

fn spawn_hit_flash_break(commands: &mut Commands, pos: Vec2) {
    commands.spawn((
        MiningFlash {
            age: 0.0,
            lifetime: HIT_FLASH_LIFETIME_BREAK,
            peak_alpha: 1.0,
        },
        Sprite::from_color(
            palette::mid(),
            Vec2::splat(HIT_FLASH_SIZE_BREAK),
        ),
        Transform::from_xyz(pos.x, pos.y, 0.45),
    ));
}

fn spawn_hit_particles(commands: &mut Commands, origin: Vec2, dir_away: Vec2) {
    let base_angle = dir_away.y.atan2(dir_away.x);
    for i in 0..HIT_PARTICLE_COUNT {
        let t = if HIT_PARTICLE_COUNT > 1 {
            (i as f32) / (HIT_PARTICLE_COUNT as f32 - 1.0) * 2.0 - 1.0
        } else {
            0.0
        };
        let angle = base_angle + t * HIT_PARTICLE_SPREAD;
        let vel = Vec2::new(angle.cos(), angle.sin()) * HIT_PARTICLE_SPEED;
        commands.spawn((
            MiningParticle {
                vel,
                age: 0.0,
                lifetime: HIT_PARTICLE_LIFETIME,
            },
            Sprite::from_color(palette::mid(), Vec2::splat(HIT_PARTICLE_SIZE)),
            Transform::from_xyz(origin.x, origin.y, 0.55),
        ));
    }
}

fn spawn_hit_particles_break(commands: &mut Commands, origin: Vec2, is_ore: bool) {
    let mut rng = rand::thread_rng();
    let color = if is_ore {
        palette::accent()
    } else {
        palette::mid()
    };
    for i in 0..HIT_PARTICLE_COUNT_BREAK {
        let base = (i as f32) / (HIT_PARTICLE_COUNT_BREAK as f32)
            * std::f32::consts::TAU;
        let jitter: f32 = rng.gen_range(-0.25..=0.25);
        let angle = base + jitter;
        let speed_mul: f32 = rng.gen_range(0.75..=1.15);
        let vel = Vec2::new(angle.cos(), angle.sin()) * HIT_PARTICLE_SPEED_BREAK * speed_mul;
        commands.spawn((
            MiningParticle {
                vel,
                age: 0.0,
                lifetime: HIT_PARTICLE_LIFETIME_BREAK,
            },
            Sprite::from_color(color, Vec2::splat(HIT_PARTICLE_SIZE)),
            Transform::from_xyz(origin.x, origin.y, 0.55),
        ));
    }
}

fn update_player_facing(
    players: Query<(&Player, &Children)>,
    mut bodies: Query<&mut Transform, With<PlayerBody>>,
) {
    for (player, children) in &players {
        for child in children.iter() {
            if let Ok(mut tf) = bodies.get_mut(child) {
                tf.rotation = Quat::from_rotation_z(player.facing.rotation_radians());
            }
        }
    }
}

fn update_mining_particles(
    time: Res<Time>,
    mut commands: Commands,
    mut particles: Query<(Entity, &mut MiningParticle, &mut Transform, &mut Sprite)>,
) {
    let dt = time.delta_secs();
    for (entity, mut p, mut tf, mut sprite) in &mut particles {
        p.age += dt;
        if p.age >= p.lifetime {
            commands.entity(entity).despawn();
            continue;
        }
        p.vel *= (0.86_f32).powf(60.0 * dt);
        tf.translation.x += p.vel.x * dt;
        tf.translation.y += p.vel.y * dt;
        let alpha = 1.0 - (p.age / p.lifetime).clamp(0.0, 1.0);
        sprite.color = sprite.color.with_alpha(alpha);
    }
}

fn update_mining_flashes(
    time: Res<Time>,
    mut commands: Commands,
    mut flashes: Query<(Entity, &mut MiningFlash, &mut Sprite)>,
) {
    let dt = time.delta_secs();
    for (entity, mut flash, mut sprite) in &mut flashes {
        flash.age += dt;
        if flash.age >= flash.lifetime {
            commands.entity(entity).despawn();
            continue;
        }
        let t = (flash.age / flash.lifetime).clamp(0.0, 1.0);
        let alpha = (1.0 - t) * flash.peak_alpha;
        sprite.color = palette::mid().with_alpha(alpha);
    }
}
