use bevy::prelude::*;

#[derive(Clone, Copy, Debug)]
pub enum SfxKind {
    HitRock,
    HitOre,
    GainScore,
    Hurt,
}

impl SfxKind {
    fn path(self) -> &'static str {
        match self {
            SfxKind::HitRock => "sfx/stoneHit.wav",
            SfxKind::HitOre => "sfx/oreHit.wav",
            SfxKind::GainScore => "sfx/gainScore.wav",
            SfxKind::Hurt => "sfx/hitHurt.wav",
        }
    }
}

#[derive(Message)]
pub struct PlaySfx {
    pub kind: SfxKind,
    pub speed: f32,
    pub volume: f32,
}

impl PlaySfx {
    pub fn new(kind: SfxKind) -> Self {
        Self {
            kind,
            speed: 1.0,
            volume: 1.0,
        }
    }

    pub fn with_speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self
    }

    pub fn with_volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }
}

#[derive(Resource, Default)]
struct SfxCache {
    hit_rock: Option<Handle<AudioSource>>,
    hit_ore: Option<Handle<AudioSource>>,
    gain_score: Option<Handle<AudioSource>>,
    hurt: Option<Handle<AudioSource>>,
}

// Player-tunable audio settings. `volume` is the master multiplier
// (0.0–1.0); `sfx_enabled` short-circuits to silence when off so toggling
// preserves the slider value.
#[derive(Resource)]
pub struct AudioSettings {
    pub volume: f32,
    pub sfx_enabled: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            volume: 0.7,
            sfx_enabled: true,
        }
    }
}

impl AudioSettings {
    pub fn effective_volume(&self) -> f32 {
        if self.sfx_enabled {
            self.volume.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

pub struct AudioFxPlugin;

impl Plugin for AudioFxPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<PlaySfx>()
            .init_resource::<SfxCache>()
            .init_resource::<AudioSettings>()
            .add_systems(PreStartup, load_sfx)
            .add_systems(Update, play_sfx);
    }
}

fn load_sfx(asset_server: Res<AssetServer>, mut cache: ResMut<SfxCache>) {
    cache.hit_rock = Some(asset_server.load(SfxKind::HitRock.path()));
    cache.hit_ore = Some(asset_server.load(SfxKind::HitOre.path()));
    cache.gain_score = Some(asset_server.load(SfxKind::GainScore.path()));
    cache.hurt = Some(asset_server.load(SfxKind::Hurt.path()));
}

fn play_sfx(
    mut commands: Commands,
    mut messages: MessageReader<PlaySfx>,
    cache: Res<SfxCache>,
    settings: Res<AudioSettings>,
) {
    let master = settings.effective_volume();
    for msg in messages.read() {
        let final_volume = msg.volume * master;
        if final_volume <= 0.0 {
            continue;
        }
        let handle = match msg.kind {
            SfxKind::HitRock => cache.hit_rock.clone(),
            SfxKind::HitOre => cache.hit_ore.clone(),
            SfxKind::GainScore => cache.gain_score.clone(),
            SfxKind::Hurt => cache.hurt.clone(),
        };
        let Some(handle) = handle else { continue };
        commands.spawn((
            AudioPlayer::new(handle),
            PlaybackSettings {
                speed: msg.speed,
                volume: bevy::audio::Volume::Linear(final_volume),
                ..PlaybackSettings::DESPAWN
            },
        ));
    }
}
