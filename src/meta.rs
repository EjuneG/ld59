use bevy::prelude::*;

// Run-scoped life pool. Player can take (max - 1) hits before the next one
// ends the run. Knockback + i-frames give breathing room between hits.
#[derive(Resource, Clone, Copy)]
pub struct PlayerLives {
    pub current: u8,
    pub max: u8,
}

impl Default for PlayerLives {
    fn default() -> Self {
        Self { current: 3, max: 3 }
    }
}

// Run-scoped perks: reset at the start of each run, earned via in-run draft
// (see GameState::PerkChoice + DRAFT_THRESHOLDS in main.rs).
#[derive(Resource, Default, Clone, Copy)]
pub struct Perks {
    pub speed: u8,
    pub drill: u8,
    pub backstab: bool,
    pub analyzer: bool,
    pub vision_front: u8,
    pub vision_back: u8,
}

impl Perks {
    pub fn move_duration(&self) -> f32 {
        match self.speed {
            0 => 0.30,
            1 => 0.25,
            _ => 0.20,
        }
    }

    pub fn hits_dirt(&self) -> u8 {
        match self.drill {
            0 => 3,
            _ => 2,
        }
    }

    pub fn hits_ore(&self) -> u8 {
        match self.drill {
            0 => 6,
            _ => 4,
        }
    }

    // Vision radii in tiles. Base values match VISION_RADIUS_{FRONT,BACK} in tile.rs;
    // each tier adds a full tile out to +2. Forward extension matters even with the
    // wall-penetration below — without the extra radius there'd be no room past the
    // first wall to actually render the exposed tile.
    pub fn vision_front_tiles(&self) -> f32 {
        2.0 + self.vision_front as f32
    }

    pub fn vision_back_tiles(&self) -> f32 {
        1.0 + self.vision_back as f32
    }

    // Forward Sight now means "peer through N walls ahead". Plain radius extension was
    // near-worthless: the tile directly ahead is almost always unmined rock, so LOS cut
    // off one step in and the extra reach never fired.
    pub fn vision_front_penetration(&self) -> u32 {
        self.vision_front as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerkSlot {
    SpeedI,
    SpeedII,
    Drill,
    Backstab,
    Analyzer,
    VisionFrontI,
    VisionBackI,
    VisionBackII,
    // Consumable: restores 1 life (capped at max). Only eligible for the draft
    // pool when the player is currently below max lives.
    Heal,
}

impl PerkSlot {
    pub const ALL: [PerkSlot; 9] = [
        PerkSlot::SpeedI,
        PerkSlot::SpeedII,
        PerkSlot::Drill,
        PerkSlot::Backstab,
        PerkSlot::Analyzer,
        PerkSlot::VisionFrontI,
        PerkSlot::VisionBackI,
        PerkSlot::VisionBackII,
        PerkSlot::Heal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PerkSlot::SpeedI => "Speed I",
            PerkSlot::SpeedII => "Speed II",
            PerkSlot::Drill => "Drill",
            PerkSlot::Backstab => "Backstab Drill",
            PerkSlot::Analyzer => "Signal Analyzer",
            PerkSlot::VisionFrontI => "Forward Sight",
            PerkSlot::VisionBackI => "Rear Sight I",
            PerkSlot::VisionBackII => "Rear Sight II",
            PerkSlot::Heal => "Signal Patch",
        }
    }

    // Shown in the draft card so the miner knows what they're picking.
    pub fn description(self) -> &'static str {
        match self {
            PerkSlot::SpeedI => "step quicker  ·  0.30 >> 0.25s",
            PerkSlot::SpeedII => "step quicker still  ·  >> 0.20s",
            PerkSlot::Drill => "dirt 3 >> 2 hits  ·  ore 6 >> 4 hits",
            PerkSlot::Backstab => "drill an unaware enemy from behind",
            PerkSlot::Analyzer => "enemy signal becomes a triple-tap burst",
            PerkSlot::VisionFrontI => "peer through one wall ahead",
            PerkSlot::VisionBackI => "one more tile behind you  ·  1 >> 2",
            PerkSlot::VisionBackII => "watch your back further  ·  >> 3",
            PerkSlot::Heal => "mend one signal  ·  +1 life",
        }
    }

    pub fn owned(self, perks: &Perks) -> bool {
        match self {
            PerkSlot::SpeedI => perks.speed >= 1,
            PerkSlot::SpeedII => perks.speed >= 2,
            PerkSlot::Drill => perks.drill >= 1,
            PerkSlot::Backstab => perks.backstab,
            PerkSlot::Analyzer => perks.analyzer,
            PerkSlot::VisionFrontI => perks.vision_front >= 1,
            PerkSlot::VisionBackI => perks.vision_back >= 1,
            PerkSlot::VisionBackII => perks.vision_back >= 2,
            // Consumable — always re-offerable, gated by lives via `eligible`.
            PerkSlot::Heal => false,
        }
    }

    // Tier II requires tier I — hide from the draft until tier I is taken.
    pub fn locked(self, perks: &Perks) -> bool {
        match self {
            PerkSlot::SpeedII => perks.speed < 1,
            PerkSlot::VisionBackII => perks.vision_back < 1,
            _ => false,
        }
    }

    // Per-draft eligibility including state outside Perks (e.g. current lives).
    // Heal only shows when the miner is actually hurt — no point offering a
    // top-up at full health.
    pub fn eligible(self, perks: &Perks, lives: &PlayerLives) -> bool {
        if self.owned(perks) || self.locked(perks) {
            return false;
        }
        match self {
            PerkSlot::Heal => lives.current < lives.max,
            _ => true,
        }
    }

    pub fn apply(self, perks: &mut Perks, lives: &mut PlayerLives) {
        match self {
            PerkSlot::SpeedI => perks.speed = perks.speed.max(1),
            PerkSlot::SpeedII => perks.speed = perks.speed.max(2),
            PerkSlot::Drill => perks.drill = 1,
            PerkSlot::Backstab => perks.backstab = true,
            PerkSlot::Analyzer => perks.analyzer = true,
            PerkSlot::VisionFrontI => perks.vision_front = perks.vision_front.max(1),
            PerkSlot::VisionBackI => perks.vision_back = perks.vision_back.max(1),
            PerkSlot::VisionBackII => perks.vision_back = perks.vision_back.max(2),
            PerkSlot::Heal => {
                lives.current = (lives.current + 1).min(lives.max);
            }
        }
    }
}
