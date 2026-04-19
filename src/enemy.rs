use bevy::prelude::*;

use crate::palette;
use crate::player::{Facing, Player, KNOCKBACK_BUMP_FRAC};
use crate::tile::{has_line_of_sight, tile_world_pos, FogTarget, GameMap, TILE_SIZE};
use crate::GameState;

const ENEMY_MOVE_DURATION: f32 = 0.55;
const ENEMY_TURN_DURATION: f32 = 0.25;
const RE_ALERT_LOST_THRESHOLD: f32 = 0.5;
const ENEMY_EYE_SIZE: f32 = 3.0;
const ENEMY_EYE_OFFSET: f32 = 3.0;
const ENEMY_BODY_SIZE: f32 = 12.0;
const PATROL_RADIUS: i32 = 2;
const ENEMY_VISION_TILES: f32 = 2.0;
const ALERT_DELAY: f32 = 0.6;
const LOSE_SIGHT_DURATION: f32 = 2.0;

pub enum EnemyActivity {
    Idle,
    Turning {
        new_facing: Facing,
        queued_to: IVec2,
        timer: Timer,
    },
    Moving {
        from: IVec2,
        to: IVec2,
        timer: Timer,
    },
    // Pushed back by a player collision — mirrors PlayerActivity::Knockback.
    // Wall-blocked enemies stay put and just bump visually (bumped = true).
    Knockback {
        from: IVec2,
        to: IVec2,
        push: Vec2,
        bumped: bool,
        timer: Timer,
    },
}

pub enum EnemyMode {
    Patrol,
    Alerted { timer: Timer },
    Alert,
    Returning,
}

#[derive(Component)]
pub struct Enemy {
    pub grid_pos: IVec2,
    pub home_pos: IVec2,
    pub patrol_radius: i32,
    pub facing: Facing,
    pub activity: EnemyActivity,
    pub mode: EnemyMode,
    pub lost_sight_for: f32,
    pub rng: u32,
}

#[derive(Component)]
pub struct EnemyEye;

pub struct EnemyPlugin;

impl Plugin for EnemyPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                (enemy_pick_direction, enemy_move)
                    .chain()
                    .run_if(in_state(GameState::Playing)),
                enemy_alert_visual,
                enemy_update_eye,
                enemy_eye_fog,
            ),
        );
    }
}

pub fn spawn_all_enemies(commands: &mut Commands, map: &GameMap) {
    for (i, spawn) in map.enemy_spawns.iter().enumerate() {
        let pos = tile_world_pos(spawn.x, spawn.y) + Vec3::new(0.0, 0.0, 0.4);
        let seed = (spawn.x as u32).wrapping_mul(73856093)
            ^ (spawn.y as u32).wrapping_mul(19349663)
            ^ (i as u32).wrapping_mul(83492791);
        commands
            .spawn((
                Enemy {
                    grid_pos: *spawn,
                    home_pos: *spawn,
                    patrol_radius: PATROL_RADIUS,
                    facing: Facing::Down,
                    activity: EnemyActivity::Idle,
                    mode: EnemyMode::Patrol,
                    lost_sight_for: 0.0,
                    rng: seed | 1,
                },
                Sprite::from_color(palette::accent(), Vec2::splat(ENEMY_BODY_SIZE)),
                FogTarget {
                    base_color: palette::accent(),
                },
                Transform::from_translation(pos),
            ))
            .with_children(|parent| {
                // Eye color is mirrored to parent's fog alpha by enemy_eye_fog —
                // without that, this opaque BG sprite would silhouette through pulse waves.
                parent.spawn((
                    EnemyEye,
                    Sprite::from_color(palette::bg(), Vec2::splat(ENEMY_EYE_SIZE)),
                    Transform::from_xyz(0.0, -ENEMY_EYE_OFFSET, 0.1),
                ));
            });
    }
}

fn lcg_next(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    *state
}

fn random_facing(rng: &mut u32) -> Facing {
    match lcg_next(rng) % 4 {
        0 => Facing::Up,
        1 => Facing::Down,
        2 => Facing::Left,
        _ => Facing::Right,
    }
}

fn in_patrol_box(pos: IVec2, spawn: IVec2, radius: i32) -> bool {
    (pos.x - spawn.x).abs() <= radius && (pos.y - spawn.y).abs() <= radius
}

fn facing_from_delta(delta: IVec2) -> Facing {
    match (delta.x.signum(), delta.y.signum()) {
        (0, 1) => Facing::Up,
        (0, -1) => Facing::Down,
        (-1, 0) => Facing::Left,
        (1, 0) => Facing::Right,
        _ => Facing::Down,
    }
}

fn enemy_pick_direction(
    time: Res<Time>,
    map: Res<GameMap>,
    players: Query<(&Player, &Transform)>,
    mut enemies: Query<(Entity, &mut Enemy, &Transform), Without<Player>>,
) {
    let player_data = players
        .single()
        .ok()
        .map(|(p, tf)| (p.grid_pos, Vec2::new(tf.translation.x, tf.translation.y)));

    let snapshots: Vec<(Entity, IVec2, Option<IVec2>)> = enemies
        .iter()
        .map(|(e, enemy, _)| {
            let target = if let EnemyActivity::Moving { to, .. } = &enemy.activity {
                Some(*to)
            } else {
                None
            };
            (e, enemy.grid_pos, target)
        })
        .collect();

    for (entity, mut enemy, enemy_tf) in &mut enemies {
        if !matches!(enemy.activity, EnemyActivity::Idle) {
            continue;
        }
        let ew = Vec2::new(enemy_tf.translation.x, enemy_tf.translation.y);

        if let EnemyMode::Alerted { timer } = &mut enemy.mode {
            timer.tick(time.delta());
            if timer.is_finished() {
                enemy.mode = EnemyMode::Alert;
            }
        }

        if let Some((player_grid, pw)) = player_data {
            let dist_tiles = pw.distance(ew) / TILE_SIZE;
            let visible = dist_tiles <= ENEMY_VISION_TILES
                && has_line_of_sight(enemy.grid_pos, player_grid, &map);

            let detect_phase = matches!(enemy.mode, EnemyMode::Patrol)
                || matches!(enemy.mode, EnemyMode::Returning);
            if detect_phase && visible {
                enemy.mode = EnemyMode::Alerted {
                    timer: Timer::from_seconds(ALERT_DELAY, TimerMode::Once),
                };
                enemy.lost_sight_for = 0.0;
            } else if matches!(enemy.mode, EnemyMode::Alert) {
                if visible {
                    if enemy.lost_sight_for >= RE_ALERT_LOST_THRESHOLD {
                        enemy.mode = EnemyMode::Alerted {
                            timer: Timer::from_seconds(ALERT_DELAY, TimerMode::Once),
                        };
                    }
                    enemy.lost_sight_for = 0.0;
                } else {
                    enemy.lost_sight_for += time.delta_secs();
                    if enemy.lost_sight_for >= LOSE_SIGHT_DURATION {
                        enemy.mode = EnemyMode::Returning;
                    }
                }
            }
        }

        if matches!(enemy.mode, EnemyMode::Returning) && enemy.grid_pos == enemy.home_pos {
            enemy.mode = EnemyMode::Patrol;
            enemy.lost_sight_for = 0.0;
        }

        let occupied: Vec<IVec2> = snapshots
            .iter()
            .filter(|(e, _, _)| *e != entity)
            .flat_map(|(_, gp, target)| {
                let mut v = vec![*gp];
                if let Some(t) = target {
                    v.push(*t);
                }
                v
            })
            .collect();

        let from = enemy.grid_pos;
        let chosen = match &enemy.mode {
            EnemyMode::Alerted { .. } => None,
            EnemyMode::Alert => player_data
                .map(|(g, _)| g)
                .and_then(|tg| pick_chase_step(&map, from, tg, &occupied)),
            EnemyMode::Returning => pick_chase_step(&map, from, enemy.home_pos, &occupied),
            EnemyMode::Patrol => pick_patrol_step(
                &map,
                from,
                enemy.home_pos,
                enemy.patrol_radius,
                &occupied,
                &mut enemy.rng,
            ),
        };

        if let Some(to) = chosen {
            let new_facing = facing_from_delta(to - from);
            if enemy.facing == new_facing {
                enemy.activity = EnemyActivity::Moving {
                    from,
                    to,
                    timer: Timer::from_seconds(ENEMY_MOVE_DURATION, TimerMode::Once),
                };
            } else {
                enemy.activity = EnemyActivity::Turning {
                    new_facing,
                    queued_to: to,
                    timer: Timer::from_seconds(ENEMY_TURN_DURATION, TimerMode::Once),
                };
            }
        }
    }
}

fn enemy_alert_visual(time: Res<Time>, mut enemies: Query<(&Enemy, &mut Transform)>) {
    let pulse = ((time.elapsed_secs() * 9.0).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
    for (enemy, mut tf) in &mut enemies {
        let scale = if matches!(enemy.mode, EnemyMode::Alerted { .. }) {
            1.0 + 0.45 * pulse
        } else {
            1.0
        };
        tf.scale = Vec3::new(scale, scale, 1.0);
    }
}

fn pick_patrol_step(
    map: &GameMap,
    from: IVec2,
    spawn: IVec2,
    radius: i32,
    occupied: &[IVec2],
    rng: &mut u32,
) -> Option<IVec2> {
    for _ in 0..6 {
        let f = random_facing(rng);
        let to = from + f.delta();
        if !in_patrol_box(to, spawn, radius) {
            continue;
        }
        if occupied.contains(&to) {
            continue;
        }
        if let Some(kind) = map.get(to.x, to.y) {
            if kind.is_passable() {
                return Some(to);
            }
        }
    }
    None
}

fn pick_chase_step(
    map: &GameMap,
    from: IVec2,
    target: IVec2,
    occupied: &[IVec2],
) -> Option<IVec2> {
    let dirs = [Facing::Up, Facing::Down, Facing::Left, Facing::Right];
    let mut best: Option<(i32, IVec2)> = None;
    for f in dirs {
        let to = from + f.delta();
        if occupied.contains(&to) {
            continue;
        }
        let Some(kind) = map.get(to.x, to.y) else {
            continue;
        };
        if !kind.is_passable() {
            continue;
        }
        let dx = to.x - target.x;
        let dy = to.y - target.y;
        let score = dx * dx + dy * dy;
        match best {
            Some((s, _)) if s <= score => {}
            _ => best = Some((score, to)),
        }
    }
    best.map(|(_, to)| to)
}

fn enemy_move(time: Res<Time>, mut enemies: Query<(&mut Enemy, &mut Transform)>) {
    for (mut enemy, mut transform) in &mut enemies {
        let from = enemy.grid_pos;
        match &mut enemy.activity {
            EnemyActivity::Turning { new_facing, queued_to, timer } => {
                timer.tick(time.delta());
                if timer.is_finished() {
                    let nf = *new_facing;
                    let qt = *queued_to;
                    enemy.facing = nf;
                    enemy.activity = EnemyActivity::Moving {
                        from,
                        to: qt,
                        timer: Timer::from_seconds(ENEMY_MOVE_DURATION, TimerMode::Once),
                    };
                }
            }
            EnemyActivity::Moving { from: f, to, timer } => {
                timer.tick(time.delta());
                let from_val = *f;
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
                if timer.is_finished() {
                    enemy.grid_pos = to_val;
                    enemy.activity = EnemyActivity::Idle;
                }
            }
            EnemyActivity::Knockback { from: f, to, push, bumped, timer } => {
                timer.tick(time.delta());
                let from_val = *f;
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
                if timer.is_finished() {
                    enemy.grid_pos = to_val;
                    enemy.activity = EnemyActivity::Idle;
                }
            }
            _ => continue,
        }
    }
}

fn enemy_update_eye(
    enemies: Query<(&Enemy, &Children)>,
    mut eyes: Query<&mut Transform, With<EnemyEye>>,
) {
    for (enemy, children) in &enemies {
        for child in children.iter() {
            if let Ok(mut tf) = eyes.get_mut(child) {
                let offset = enemy.facing.eye_offset();
                tf.translation.x = offset.x;
                tf.translation.y = offset.y;
            }
        }
    }
}

fn enemy_eye_fog(
    enemies: Query<(&Sprite, &Children), With<Enemy>>,
    mut eyes: Query<&mut Sprite, (With<EnemyEye>, Without<Enemy>)>,
) {
    for (enemy_sprite, children) in &enemies {
        let alpha = enemy_sprite.color.alpha();
        for child in children.iter() {
            if let Ok(mut eye_sprite) = eyes.get_mut(child) {
                eye_sprite.color = palette::bg().with_alpha(alpha);
            }
        }
    }
}
