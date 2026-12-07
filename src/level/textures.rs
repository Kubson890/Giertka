//! Procedural 64x64 pixel-art retro textures + optional custom PNG, Quake WAD2/WAD3 and ZIP pack loader from `assets/textures/`.

#[cfg(feature = "client")]
use std::fs;
#[cfg(feature = "client")]
use std::io::Read;
#[cfg(feature = "client")]
use std::path::Path;

pub const TEX_SIZE: u32 = 64;
pub const MAX_TEXTURE_LAYERS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureCategory {
    Stone,
    MetalTech,
    WoodGothic,
    FloorsTerrain,
    EmissiveHazards,
    SkinsPickups,
    CustomPng,
    WadPacks,
}

impl TextureCategory {
    pub const ALL: [TextureCategory; 8] = [
        TextureCategory::Stone,
        TextureCategory::MetalTech,
        TextureCategory::WoodGothic,
        TextureCategory::FloorsTerrain,
        TextureCategory::EmissiveHazards,
        TextureCategory::SkinsPickups,
        TextureCategory::CustomPng,
        TextureCategory::WadPacks,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TextureCategory::Stone => "Kamień i Mury",
            TextureCategory::MetalTech => "Metal i Tech",
            TextureCategory::WoodGothic => "Drewno i Gotyk",
            TextureCategory::FloorsTerrain => "Podłogi i Teren",
            TextureCategory::EmissiveHazards => "Świecące i Zagrożenia",
            TextureCategory::SkinsPickups => "Skórki i Przedmioty",
            TextureCategory::CustomPng => "Własne (.png / modele)",
            TextureCategory::WadPacks => "Pakiety WAD / ZIP",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextureEntry {
    pub name: String,
    pub category: TextureCategory,
    pub group: String,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureKind {
    StoneBrick = 0,
    DarkStone = 1,
    RustMetal = 2,
    TechTrim = 3,
    HazardFloor = 4,
    Lava = 5,
    MossStone = 6,
    BloodBrick = 7,
    WoodPlanks = 8,
    GothicRune = 9,
    MetalGrate = 10,
    ToxicSlime = 11,
    Slipgate = 12,
    GruntArmor = 13,
    FiendHide = 14,
    Cobblestone = 15,
    CarvedBasalt = 16,
    Sandstone = 17,
    MarbleVein = 18,
    Obsidian = 19,
    CryptSlate = 20,
    SteelPlates = 21,
    CopperPipe = 22,
    BrassTrim = 23,
    RivetedIron = 24,
    VentLouver = 25,
    HexMesh = 26,
    ControlPanel = 27,
    DarkOak = 28,
    Bookshelf = 29,
    StainedGlass = 30,
    CathedralArch = 31,
    BoneWall = 32,
    FleshWall = 33,
    CheckerTile = 34,
    CatwalkGrid = 35,
    SandGrit = 36,
    GrassTurf = 37,
    DirtPath = 38,
    IceCrystal = 39,
    CautionStripe = 40,
    PlasmaCore = 41,
    MagmaCracks = 42,
    NeonTech = 43,
    GoldRune = 44,
    CrimsonPortal = 45,
    MedkitCross = 46,
    ArmorShard = 47,
    OgreHide = 48,
    ShamblerFur = 49,
    GraniteAshlar = 50,
    HellSlate = 51,
    TempleLimestone = 52,
    RunedObsidian = 53,
    ButtonConsole = 54,
    GunmetalBrushed = 55,
    GunBarrelHeat = 56,
    TitaniumRibs = 57,
    PipeConduit = 58,
    GunWoodGrip = 59,
    CarvedMahogany = 60,
    IronPortcullis = 61,
    DiamondPlate = 62,
    MosaicFloor = 63,
    SnowyRock = 64,
    ButtonPadGreen = 65,
    ButtonPadAmber = 66,
    PlasmaViolet = 67,
    CyborgPlating = 68,
    DemonChitin = 69,
    WaterSurface = 70,
    SwampMurk = 71,
}

impl TextureKind {
    pub const ALL: [TextureKind; 72] = [
        TextureKind::StoneBrick,
        TextureKind::DarkStone,
        TextureKind::RustMetal,
        TextureKind::TechTrim,
        TextureKind::HazardFloor,
        TextureKind::Lava,
        TextureKind::MossStone,
        TextureKind::BloodBrick,
        TextureKind::WoodPlanks,
        TextureKind::GothicRune,
        TextureKind::MetalGrate,
        TextureKind::ToxicSlime,
        TextureKind::Slipgate,
        TextureKind::GruntArmor,
        TextureKind::FiendHide,
        TextureKind::Cobblestone,
        TextureKind::CarvedBasalt,
        TextureKind::Sandstone,
        TextureKind::MarbleVein,
        TextureKind::Obsidian,
        TextureKind::CryptSlate,
        TextureKind::SteelPlates,
        TextureKind::CopperPipe,
        TextureKind::BrassTrim,
        TextureKind::RivetedIron,
        TextureKind::VentLouver,
        TextureKind::HexMesh,
        TextureKind::ControlPanel,
        TextureKind::DarkOak,
        TextureKind::Bookshelf,
        TextureKind::StainedGlass,
        TextureKind::CathedralArch,
        TextureKind::BoneWall,
        TextureKind::FleshWall,
        TextureKind::CheckerTile,
        TextureKind::CatwalkGrid,
        TextureKind::SandGrit,
        TextureKind::GrassTurf,
        TextureKind::DirtPath,
        TextureKind::IceCrystal,
        TextureKind::CautionStripe,
        TextureKind::PlasmaCore,
        TextureKind::MagmaCracks,
        TextureKind::NeonTech,
        TextureKind::GoldRune,
        TextureKind::CrimsonPortal,
        TextureKind::MedkitCross,
        TextureKind::ArmorShard,
        TextureKind::OgreHide,
        TextureKind::ShamblerFur,
        TextureKind::GraniteAshlar,
        TextureKind::HellSlate,
        TextureKind::TempleLimestone,
        TextureKind::RunedObsidian,
        TextureKind::ButtonConsole,
        TextureKind::GunmetalBrushed,
        TextureKind::GunBarrelHeat,
        TextureKind::TitaniumRibs,
        TextureKind::PipeConduit,
        TextureKind::GunWoodGrip,
        TextureKind::CarvedMahogany,
        TextureKind::IronPortcullis,
        TextureKind::DiamondPlate,
        TextureKind::MosaicFloor,
        TextureKind::SnowyRock,
        TextureKind::ButtonPadGreen,
        TextureKind::ButtonPadAmber,
        TextureKind::PlasmaViolet,
        TextureKind::CyborgPlating,
        TextureKind::DemonChitin,
        TextureKind::WaterSurface,
        TextureKind::SwampMurk,
    ];

    pub fn name(self) -> &'static str {
        match self {
            TextureKind::StoneBrick => "Stone Brick",
            TextureKind::DarkStone => "Dark Stone",
            TextureKind::RustMetal => "Rust Metal",
            TextureKind::TechTrim => "Tech Trim",
            TextureKind::HazardFloor => "Hazard Tile",
            TextureKind::Lava => "Lava",
            TextureKind::MossStone => "Moss Stone",
            TextureKind::BloodBrick => "Blood Brick",
            TextureKind::WoodPlanks => "Wood Crate",
            TextureKind::GothicRune => "Gothic Rune",
            TextureKind::MetalGrate => "Metal Grate",
            TextureKind::ToxicSlime => "Toxic Slime",
            TextureKind::Slipgate => "Slipgate",
            TextureKind::GruntArmor => "Grunt Armor",
            TextureKind::FiendHide => "Fiend Hide",
            TextureKind::Cobblestone => "Cobblestone",
            TextureKind::CarvedBasalt => "Carved Basalt",
            TextureKind::Sandstone => "Sandstone",
            TextureKind::MarbleVein => "White Marble",
            TextureKind::Obsidian => "Obsidian",
            TextureKind::CryptSlate => "Crypt Slate",
            TextureKind::SteelPlates => "Steel Plates",
            TextureKind::CopperPipe => "Copper Trim",
            TextureKind::BrassTrim => "Brass Trim",
            TextureKind::RivetedIron => "Riveted Iron",
            TextureKind::VentLouver => "Vent Grate",
            TextureKind::HexMesh => "Hex Mesh",
            TextureKind::ControlPanel => "Control Panel",
            TextureKind::DarkOak => "Dark Oak",
            TextureKind::Bookshelf => "Bookshelf",
            TextureKind::StainedGlass => "Stained Glass",
            TextureKind::CathedralArch => "Cathedral Stone",
            TextureKind::BoneWall => "Bone Wall",
            TextureKind::FleshWall => "Demon Flesh",
            TextureKind::CheckerTile => "Checker Tile",
            TextureKind::CatwalkGrid => "Catwalk Grid",
            TextureKind::SandGrit => "Sand",
            TextureKind::GrassTurf => "Grass",
            TextureKind::DirtPath => "Dirt",
            TextureKind::IceCrystal => "Ice Crystal",
            TextureKind::CautionStripe => "Caution Stripe",
            TextureKind::PlasmaCore => "Plasma Core",
            TextureKind::MagmaCracks => "Magma Veins",
            TextureKind::NeonTech => "Neon Circuit",
            TextureKind::GoldRune => "Gold Rune",
            TextureKind::CrimsonPortal => "Crimson Rift",
            TextureKind::MedkitCross => "Medkit Cross",
            TextureKind::ArmorShard => "Armor Coat",
            TextureKind::OgreHide => "Ogre Hide",
            TextureKind::ShamblerFur => "Shambler Fur",
            TextureKind::GraniteAshlar => "Granite Ashlar",
            TextureKind::HellSlate => "Hell Slate",
            TextureKind::TempleLimestone => "Temple Limestone",
            TextureKind::RunedObsidian => "Runed Obsidian",
            TextureKind::ButtonConsole => "Button Console",
            TextureKind::GunmetalBrushed => "Brushed Gunmetal",
            TextureKind::GunBarrelHeat => "Tempered Steel",
            TextureKind::TitaniumRibs => "Titanium Ribs",
            TextureKind::PipeConduit => "Industrial Pipes",
            TextureKind::GunWoodGrip => "Walnut Stock",
            TextureKind::CarvedMahogany => "Carved Mahogany",
            TextureKind::IronPortcullis => "Iron Portcullis",
            TextureKind::DiamondPlate => "Diamond Plate",
            TextureKind::MosaicFloor => "Ancient Mosaic",
            TextureKind::SnowyRock => "Frosted Rock",
            TextureKind::ButtonPadGreen => "Button Core (Ready)",
            TextureKind::ButtonPadAmber => "Button Core (Active)",
            TextureKind::PlasmaViolet => "Violet Plasma",
            TextureKind::CyborgPlating => "Cyborg Plating",
            TextureKind::DemonChitin => "Demon Chitin",
            TextureKind::WaterSurface => "Water Ripples",
            TextureKind::SwampMurk => "Swamp Water",
        }
    }

    pub fn category(self) -> TextureCategory {
        match self {
            TextureKind::StoneBrick
            | TextureKind::DarkStone
            | TextureKind::MossStone
            | TextureKind::BloodBrick
            | TextureKind::Cobblestone
            | TextureKind::CarvedBasalt
            | TextureKind::Sandstone
            | TextureKind::MarbleVein
            | TextureKind::Obsidian
            | TextureKind::CryptSlate
            | TextureKind::GraniteAshlar
            | TextureKind::HellSlate
            | TextureKind::TempleLimestone
            | TextureKind::RunedObsidian => TextureCategory::Stone,

            TextureKind::RustMetal
            | TextureKind::TechTrim
            | TextureKind::MetalGrate
            | TextureKind::SteelPlates
            | TextureKind::CopperPipe
            | TextureKind::BrassTrim
            | TextureKind::RivetedIron
            | TextureKind::VentLouver
            | TextureKind::HexMesh
            | TextureKind::ControlPanel
            | TextureKind::ButtonConsole
            | TextureKind::GunmetalBrushed
            | TextureKind::GunBarrelHeat
            | TextureKind::TitaniumRibs
            | TextureKind::PipeConduit => TextureCategory::MetalTech,

            TextureKind::WoodPlanks
            | TextureKind::GothicRune
            | TextureKind::DarkOak
            | TextureKind::Bookshelf
            | TextureKind::StainedGlass
            | TextureKind::CathedralArch
            | TextureKind::BoneWall
            | TextureKind::FleshWall
            | TextureKind::GunWoodGrip
            | TextureKind::CarvedMahogany
            | TextureKind::IronPortcullis => TextureCategory::WoodGothic,

            TextureKind::HazardFloor
            | TextureKind::CheckerTile
            | TextureKind::CatwalkGrid
            | TextureKind::SandGrit
            | TextureKind::GrassTurf
            | TextureKind::DirtPath
            | TextureKind::IceCrystal
            | TextureKind::CautionStripe
            | TextureKind::DiamondPlate
            | TextureKind::MosaicFloor
            | TextureKind::SnowyRock
            | TextureKind::WaterSurface
            | TextureKind::SwampMurk => TextureCategory::FloorsTerrain,

            TextureKind::Lava
            | TextureKind::ToxicSlime
            | TextureKind::Slipgate
            | TextureKind::PlasmaCore
            | TextureKind::MagmaCracks
            | TextureKind::NeonTech
            | TextureKind::GoldRune
            | TextureKind::CrimsonPortal
            | TextureKind::ButtonPadGreen
            | TextureKind::ButtonPadAmber
            | TextureKind::PlasmaViolet => TextureCategory::EmissiveHazards,

            TextureKind::GruntArmor
            | TextureKind::FiendHide
            | TextureKind::MedkitCross
            | TextureKind::ArmorShard
            | TextureKind::OgreHide
            | TextureKind::ShamblerFur
            | TextureKind::CyborgPlating
            | TextureKind::DemonChitin => TextureCategory::SkinsPickups,
        }
    }

    #[allow(dead_code)]
    pub fn from_index(idx: u32) -> Self {
        Self::ALL
            .get(idx as usize)
            .copied()
            .unwrap_or(TextureKind::StoneBrick)
    }
}

/// Loads all built-in procedural textures plus `.png`/`.jpg`, `.wad` and `.zip` texture packs from `assets/textures/`.
pub fn load_all_textures() -> Vec<TextureEntry> {
    #[cfg_attr(not(feature = "client"), allow(unused_mut))]
    let mut entries: Vec<TextureEntry> = TextureKind::ALL
        .iter()
        .map(|&kind| TextureEntry {
            name: kind.name().to_string(),
            category: kind.category(),
            group: kind.category().label().to_string(),
            pixels: generate_texture(kind),
        })
        .collect();

    #[cfg(feature = "client")]
    {
        let tex_dir = Path::new("assets/textures");
        if let Ok(read_dir) = fs::read_dir(tex_dir) {
            let mut paths: Vec<_> = read_dir.flatten().map(|e| e.path()).collect();
            paths.sort();

            for path in &paths {
                if entries.len() >= MAX_TEXTURE_LAYERS {
                    break;
                }
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
                    if let Ok(img) = image::open(path) {
                        let resized = img
                            .resize_exact(TEX_SIZE, TEX_SIZE, image::imageops::FilterType::Nearest)
                            .to_rgba8();
                        let name = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("custom")
                            .to_string();
                        entries.push(TextureEntry {
                            name,
                            category: TextureCategory::CustomPng,
                            group: TextureCategory::CustomPng.label().to_string(),
                            pixels: resized.into_raw(),
                        });
                    }
                }
            }

            for path in &paths {
                if entries.len() >= MAX_TEXTURE_LAYERS {
                    break;
                }
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pack");
                if ext == "wad" {
                    if let Ok(bytes) = fs::read(path) {
                        for entry in decode_wad_textures(&bytes, stem) {
                            if entries.len() >= MAX_TEXTURE_LAYERS {
                                break;
                            }
                            entries.push(entry);
                        }
                    }
                } else if ext == "zip" {
                    if let Ok(bytes) = fs::read(path) {
                        for entry in load_zip_textures(&bytes, stem) {
                            if entries.len() >= MAX_TEXTURE_LAYERS {
                                break;
                            }
                            entries.push(entry);
                        }
                    }
                }
            }
        }
        if entries.len() < MAX_TEXTURE_LAYERS {
            if let Some(rgba) = crate::level::glb::active_model_texture_rgba() {
                let idx = entries.len() as u32;
                entries.push(TextureEntry {
                    name: format!("{} skin", crate::level::glb::active_model_name()),
                    category: TextureCategory::CustomPng,
                    group: TextureCategory::CustomPng.label().to_string(),
                    pixels: rgba,
                });
                crate::level::glb::set_glb_player_tex_index(idx);
            }
        }
        for (peer_hash, peer_name, peer_rgba) in crate::level::glb::peer_model_textures() {
            if entries.len() >= MAX_TEXTURE_LAYERS {
                break;
            }
            let idx = entries.len() as u32;
            entries.push(TextureEntry {
                name: format!("peer {peer_name}"),
                category: TextureCategory::CustomPng,
                group: TextureCategory::CustomPng.label().to_string(),
                pixels: peer_rgba,
            });
            crate::level::glb::set_peer_tex_index(peer_hash, idx);
        }
        for (slot, gun_name, gun_rgba) in crate::level::glb::weapon_model_textures() {
            if entries.len() >= MAX_TEXTURE_LAYERS {
                break;
            }
            let idx = entries.len() as u32;
            entries.push(TextureEntry {
                name: gun_name.to_string(),
                category: TextureCategory::CustomPng,
                group: TextureCategory::CustomPng.label().to_string(),
                pixels: gun_rgba,
            });
            crate::level::glb::set_weapon_tex_index(slot, idx);
        }
        for (slot, enemy_name, enemy_rgba) in crate::level::glb::enemy_model_textures() {
            if entries.len() >= MAX_TEXTURE_LAYERS {
                break;
            }
            let idx = entries.len() as u32;
            entries.push(TextureEntry {
                name: enemy_name.to_string(),
                category: TextureCategory::CustomPng,
                group: TextureCategory::CustomPng.label().to_string(),
                pixels: enemy_rgba,
            });
            crate::level::glb::set_enemy_tex_index(slot, idx);
        }
        for (kind_idx, sub_idx, item_name, item_rgba) in
            crate::level::quake_assets::item_model_textures()
        {
            if entries.len() >= MAX_TEXTURE_LAYERS {
                break;
            }
            let idx = entries.len() as u32;
            entries.push(TextureEntry {
                name: item_name,
                category: TextureCategory::CustomPng,
                group: TextureCategory::CustomPng.label().to_string(),
                pixels: item_rgba,
            });
            crate::level::quake_assets::set_item_tex_index(kind_idx, sub_idx, idx);
        }
    }

    entries
}

#[cfg(feature = "client")]
const QUAKE_PALETTE: [u8; 768] = [
    0x00, 0x00, 0x00, 0x0F, 0x0F, 0x0F, 0x1F, 0x1F, 0x1F, 0x2F, 0x2F, 0x2F,
    0x3F, 0x3F, 0x3F, 0x4B, 0x4B, 0x4B, 0x5B, 0x5B, 0x5B, 0x6B, 0x6B, 0x6B,
    0x7B, 0x7B, 0x7B, 0x8B, 0x8B, 0x8B, 0x9B, 0x9B, 0x9B, 0xAB, 0xAB, 0xAB,
    0xBB, 0xBB, 0xBB, 0xCB, 0xCB, 0xCB, 0xDB, 0xDB, 0xDB, 0xEB, 0xEB, 0xEB,
    0x0F, 0x0B, 0x07, 0x17, 0x0F, 0x0B, 0x1F, 0x17, 0x0B, 0x27, 0x1B, 0x0F,
    0x2F, 0x23, 0x13, 0x37, 0x2B, 0x17, 0x3F, 0x2F, 0x17, 0x4B, 0x37, 0x1B,
    0x53, 0x3B, 0x1B, 0x5B, 0x43, 0x1F, 0x63, 0x4B, 0x1F, 0x6B, 0x53, 0x1F,
    0x73, 0x57, 0x1F, 0x7B, 0x5F, 0x23, 0x83, 0x67, 0x23, 0x8F, 0x6F, 0x23,
    0x0B, 0x0B, 0x0F, 0x13, 0x13, 0x1B, 0x1B, 0x1B, 0x27, 0x27, 0x27, 0x33,
    0x2F, 0x2F, 0x3F, 0x37, 0x37, 0x4B, 0x3F, 0x3F, 0x57, 0x47, 0x47, 0x67,
    0x4F, 0x4F, 0x73, 0x5B, 0x5B, 0x7F, 0x63, 0x63, 0x8B, 0x6B, 0x6B, 0x97,
    0x73, 0x73, 0xA3, 0x7B, 0x7B, 0xAF, 0x83, 0x83, 0xBB, 0x8B, 0x8B, 0xCB,
    0x00, 0x00, 0x00, 0x07, 0x07, 0x00, 0x0B, 0x0B, 0x00, 0x13, 0x13, 0x00,
    0x1B, 0x1B, 0x00, 0x23, 0x23, 0x00, 0x2B, 0x2B, 0x07, 0x2F, 0x2F, 0x07,
    0x37, 0x37, 0x07, 0x3F, 0x3F, 0x07, 0x47, 0x47, 0x07, 0x4B, 0x4B, 0x0B,
    0x53, 0x53, 0x0B, 0x5B, 0x5B, 0x0B, 0x63, 0x63, 0x0B, 0x6B, 0x6B, 0x0F,
    0x07, 0x00, 0x00, 0x0F, 0x00, 0x00, 0x17, 0x00, 0x00, 0x1F, 0x00, 0x00,
    0x27, 0x00, 0x00, 0x2F, 0x00, 0x00, 0x37, 0x00, 0x00, 0x3F, 0x00, 0x00,
    0x47, 0x00, 0x00, 0x4F, 0x00, 0x00, 0x57, 0x00, 0x00, 0x5F, 0x00, 0x00,
    0x67, 0x00, 0x00, 0x6F, 0x00, 0x00, 0x77, 0x00, 0x00, 0x7F, 0x00, 0x00,
    0x13, 0x13, 0x00, 0x1B, 0x1B, 0x00, 0x23, 0x23, 0x00, 0x2F, 0x2B, 0x00,
    0x37, 0x2F, 0x00, 0x43, 0x37, 0x00, 0x4B, 0x3B, 0x07, 0x57, 0x43, 0x07,
    0x5F, 0x47, 0x07, 0x6B, 0x4B, 0x0B, 0x77, 0x53, 0x0F, 0x83, 0x57, 0x13,
    0x8B, 0x5B, 0x13, 0x97, 0x5F, 0x1B, 0xA3, 0x63, 0x1F, 0xAF, 0x67, 0x23,
    0x23, 0x13, 0x07, 0x2F, 0x17, 0x0B, 0x3B, 0x1F, 0x0F, 0x4B, 0x23, 0x13,
    0x57, 0x2B, 0x17, 0x63, 0x2F, 0x1F, 0x73, 0x37, 0x23, 0x7F, 0x3B, 0x2B,
    0x8F, 0x43, 0x33, 0x9F, 0x4F, 0x33, 0xAF, 0x63, 0x2F, 0xBF, 0x77, 0x2F,
    0xCF, 0x8F, 0x2B, 0xDF, 0xAB, 0x27, 0xEF, 0xCB, 0x1F, 0xFF, 0xF3, 0x1B,
    0x0B, 0x07, 0x00, 0x1B, 0x13, 0x00, 0x2B, 0x23, 0x0F, 0x37, 0x2B, 0x13,
    0x47, 0x33, 0x1B, 0x53, 0x37, 0x23, 0x63, 0x3F, 0x2B, 0x6F, 0x47, 0x33,
    0x7F, 0x53, 0x3F, 0x8B, 0x5F, 0x47, 0x9B, 0x6B, 0x53, 0xA7, 0x7B, 0x5F,
    0xB7, 0x87, 0x6B, 0xC3, 0x93, 0x7B, 0xD3, 0xA3, 0x8B, 0xE3, 0xB3, 0x97,
    0xAB, 0x8B, 0xA3, 0x9F, 0x7F, 0x97, 0x93, 0x73, 0x87, 0x8B, 0x67, 0x7B,
    0x7F, 0x5B, 0x6F, 0x77, 0x53, 0x63, 0x6B, 0x4B, 0x57, 0x5F, 0x3F, 0x4B,
    0x57, 0x37, 0x43, 0x4B, 0x2F, 0x37, 0x43, 0x27, 0x2F, 0x37, 0x1F, 0x23,
    0x2B, 0x17, 0x1B, 0x23, 0x13, 0x13, 0x17, 0x0B, 0x0B, 0x0F, 0x07, 0x07,
    0xBB, 0x73, 0x9F, 0xAF, 0x6B, 0x8F, 0xA3, 0x5F, 0x83, 0x97, 0x57, 0x77,
    0x8B, 0x4F, 0x6B, 0x7F, 0x4B, 0x5F, 0x73, 0x43, 0x53, 0x6B, 0x3B, 0x4B,
    0x5F, 0x33, 0x3F, 0x53, 0x2B, 0x37, 0x47, 0x23, 0x2B, 0x3B, 0x1F, 0x23,
    0x2F, 0x17, 0x1B, 0x23, 0x13, 0x13, 0x17, 0x0B, 0x0B, 0x0F, 0x07, 0x07,
    0xDB, 0xC3, 0xBB, 0xCB, 0xB3, 0xA7, 0xBF, 0xA3, 0x9B, 0xAF, 0x97, 0x8B,
    0xA3, 0x87, 0x7B, 0x97, 0x7B, 0x6F, 0x87, 0x6F, 0x5F, 0x7B, 0x63, 0x53,
    0x6B, 0x57, 0x47, 0x5F, 0x4B, 0x3B, 0x53, 0x3F, 0x33, 0x43, 0x33, 0x27,
    0x37, 0x2B, 0x1F, 0x27, 0x1F, 0x17, 0x1B, 0x13, 0x0F, 0x0F, 0x0B, 0x07,
    0x6F, 0x83, 0x7B, 0x67, 0x7B, 0x6F, 0x5F, 0x73, 0x67, 0x57, 0x6B, 0x5F,
    0x4F, 0x63, 0x57, 0x47, 0x5B, 0x4F, 0x3F, 0x53, 0x47, 0x37, 0x4B, 0x3F,
    0x2F, 0x43, 0x37, 0x2B, 0x3B, 0x2F, 0x23, 0x33, 0x27, 0x1F, 0x2B, 0x1F,
    0x17, 0x23, 0x17, 0x0F, 0x1B, 0x13, 0x0B, 0x13, 0x0B, 0x07, 0x0B, 0x07,
    0xFF, 0xF3, 0x1B, 0xEF, 0xDF, 0x17, 0xDB, 0xCB, 0x13, 0xCB, 0xB7, 0x0F,
    0xBB, 0xA7, 0x0F, 0xAB, 0x97, 0x0B, 0x9B, 0x83, 0x07, 0x8B, 0x73, 0x07,
    0x7B, 0x63, 0x07, 0x6B, 0x53, 0x00, 0x5B, 0x47, 0x00, 0x4B, 0x37, 0x00,
    0x3B, 0x2B, 0x00, 0x2B, 0x1F, 0x00, 0x1B, 0x0F, 0x00, 0x0B, 0x07, 0x00,
    0x00, 0x00, 0xFF, 0x0B, 0x0B, 0xEF, 0x13, 0x13, 0xDF, 0x1B, 0x1B, 0xCF,
    0x23, 0x23, 0xBF, 0x2B, 0x2B, 0xAF, 0x2F, 0x2F, 0x9F, 0x2F, 0x2F, 0x8F,
    0x2F, 0x2F, 0x7F, 0x2F, 0x2F, 0x6F, 0x2F, 0x2F, 0x5F, 0x2B, 0x2B, 0x4F,
    0x23, 0x23, 0x3F, 0x1B, 0x1B, 0x2F, 0x13, 0x13, 0x1F, 0x0B, 0x0B, 0x0F,
    0x2B, 0x00, 0x00, 0x3B, 0x00, 0x00, 0x4B, 0x07, 0x00, 0x5F, 0x07, 0x00,
    0x6F, 0x0F, 0x00, 0x7F, 0x17, 0x07, 0x93, 0x1F, 0x07, 0xA3, 0x27, 0x0B,
    0xB7, 0x33, 0x0F, 0xC3, 0x4B, 0x1B, 0xCF, 0x63, 0x2B, 0xDB, 0x7F, 0x3B,
    0xE3, 0x97, 0x4F, 0xE7, 0xAB, 0x5F, 0xEF, 0xBF, 0x77, 0xF7, 0xD3, 0x8B,
    0xA7, 0x7B, 0x3B, 0xB7, 0x9B, 0x37, 0xC7, 0xC3, 0x37, 0xE7, 0xE3, 0x57,
    0x7F, 0xBF, 0xFF, 0xAB, 0xE7, 0xFF, 0xD7, 0xFF, 0xFF, 0x67, 0x00, 0x00,
    0x8B, 0x00, 0x00, 0xB3, 0x00, 0x00, 0xD7, 0x00, 0x00, 0xFF, 0x00, 0x00,
    0xFF, 0xF3, 0x93, 0xFF, 0xF7, 0xC7, 0xFF, 0xFF, 0xFF, 0x9F, 0x5B, 0x53,
];

#[cfg(feature = "client")]
fn decode_wad_textures(wad: &[u8], pack_stem: &str) -> Vec<TextureEntry> {
    let mut out = Vec::new();
    if wad.len() < 12 {
        return out;
    }
    let magic = &wad[0..4];
    let is_wad2 = magic == b"WAD2";
    let is_wad3 = magic == b"WAD3";
    if !is_wad2 && !is_wad3 {
        return out;
    }
    let num_lumps = u32::from_le_bytes(wad[4..8].try_into().unwrap()) as usize;
    let dir_ofs = u32::from_le_bytes(wad[8..12].try_into().unwrap()) as usize;
    if dir_ofs >= wad.len() {
        return out;
    }

    let mut wad_pal = &QUAKE_PALETTE[..];
    for i in 0..num_lumps {
        let entry_ofs = dir_ofs + i * 32;
        if entry_ofs + 32 > wad.len() {
            break;
        }
        let filepos = u32::from_le_bytes(wad[entry_ofs..entry_ofs + 4].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(wad[entry_ofs + 8..entry_ofs + 12].try_into().unwrap()) as usize;
        let ltype = wad[entry_ofs + 12];
        if ltype == 0x40 && size >= 768 && filepos + 768 <= wad.len() {
            wad_pal = &wad[filepos..filepos + 768];
            break;
        }
    }

    let group = format!("WAD: {pack_stem}");
    for i in 0..num_lumps {
        let entry_ofs = dir_ofs + i * 32;
        if entry_ofs + 32 > wad.len() {
            break;
        }
        let filepos = u32::from_le_bytes(wad[entry_ofs..entry_ofs + 4].try_into().unwrap()) as usize;
        let disksize = u32::from_le_bytes(wad[entry_ofs + 4..entry_ofs + 8].try_into().unwrap()) as usize;
        let ltype = wad[entry_ofs + 12];
        let comp = wad[entry_ofs + 13];
        if (ltype != 0x44 && ltype != 0x43) || comp != 0 || filepos + 40 > wad.len() {
            continue;
        }
        let raw_name = &wad[entry_ofs + 16..entry_ofs + 32];
        let end_n = raw_name.iter().position(|&b| b == 0).unwrap_or(16);
        let lump_name = String::from_utf8_lossy(&raw_name[..end_n]).to_string();
        if lump_name.is_empty() {
            continue;
        }

        let width = u32::from_le_bytes(wad[filepos + 16..filepos + 20].try_into().unwrap());
        let height = u32::from_le_bytes(wad[filepos + 20..filepos + 24].try_into().unwrap());
        let ofs0 = u32::from_le_bytes(wad[filepos + 24..filepos + 28].try_into().unwrap()) as usize;
        if width == 0 || height == 0 || width > 2048 || height > 2048 {
            continue;
        }
        let pix_count = (width as usize) * (height as usize);
        let pix_start = filepos + ofs0;
        if pix_start + pix_count > wad.len() {
            continue;
        }

        let lump_pal = if is_wad3 {
            // WAD3 appends (mip0 + mip1 + mip2 + mip3 + u16 pal_count + 768 palette)
            let ofs3 = u32::from_le_bytes(wad[filepos + 36..filepos + 40].try_into().unwrap()) as usize;
            let mip3_sz = ((width / 8).max(1) * (height / 8).max(1)) as usize;
            let pal_hdr = filepos + ofs3 + mip3_sz;
            if pal_hdr + 2 + 768 <= wad.len().min(filepos + disksize) {
                &wad[pal_hdr + 2..pal_hdr + 2 + 768]
            } else {
                wad_pal
            }
        } else {
            wad_pal
        };

        let mut rgba = Vec::with_capacity(pix_count * 4);
        for &idx in &wad[pix_start..pix_start + pix_count] {
            let p = (idx as usize) * 3;
            rgba.push(lump_pal[p]);
            rgba.push(lump_pal[p + 1]);
            rgba.push(lump_pal[p + 2]);
            rgba.push(255);
        }

        let final_pixels = if width == TEX_SIZE && height == TEX_SIZE {
            rgba
        } else if let Some(img_buf) = image::RgbaImage::from_raw(width, height, rgba) {
            image::DynamicImage::ImageRgba8(img_buf)
                .resize_exact(TEX_SIZE, TEX_SIZE, image::imageops::FilterType::Nearest)
                .to_rgba8()
                .into_raw()
        } else {
            continue;
        };

        out.push(TextureEntry {
            name: lump_name,
            category: TextureCategory::WadPacks,
            group: group.clone(),
            pixels: final_pixels,
        });
    }
    out
}

#[cfg(feature = "client")]
fn load_zip_textures(zip_bytes: &[u8], zip_stem: &str) -> Vec<TextureEntry> {
    let mut out = Vec::new();
    // Locate End of Central Directory (PK\x05\x06) scanning backwards from tail
    let search_start = zip_bytes.len().saturating_sub(65_558);
    let mut eocd_ofs = None;
    for i in (search_start..=zip_bytes.len().saturating_sub(22)).rev() {
        if &zip_bytes[i..i + 4] == b"PK\x05\x06" {
            eocd_ofs = Some(i);
            break;
        }
    }
    let Some(eocd) = eocd_ofs else {
        return out;
    };
    let cd_count = u16::from_le_bytes(zip_bytes[eocd + 10..eocd + 12].try_into().unwrap()) as usize;
    let cd_ofs = u32::from_le_bytes(zip_bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;

    let mut cur = cd_ofs;
    for _ in 0..cd_count {
        if cur + 46 > zip_bytes.len() || &zip_bytes[cur..cur + 4] != b"PK\x01\x02" {
            break;
        }
        let method = u16::from_le_bytes(zip_bytes[cur + 10..cur + 12].try_into().unwrap());
        let comp_size = u32::from_le_bytes(zip_bytes[cur + 20..cur + 24].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes(zip_bytes[cur + 28..cur + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(zip_bytes[cur + 30..cur + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(zip_bytes[cur + 32..cur + 34].try_into().unwrap()) as usize;
        let lfh_ofs = u32::from_le_bytes(zip_bytes[cur + 42..cur + 46].try_into().unwrap()) as usize;
        if cur + 46 + name_len > zip_bytes.len() {
            break;
        }
        let fname = String::from_utf8_lossy(&zip_bytes[cur + 46..cur + 46 + name_len]).to_string();
        cur += 46 + name_len + extra_len + comment_len;

        let lower = fname.to_ascii_lowercase();
        let is_wad = lower.ends_with(".wad");
        let is_img = lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg");
        if (!is_wad && !is_img) || lfh_ofs + 30 > zip_bytes.len() || &zip_bytes[lfh_ofs..lfh_ofs + 4] != b"PK\x03\x04" {
            continue;
        }
        let lfh_nlen = u16::from_le_bytes(zip_bytes[lfh_ofs + 26..lfh_ofs + 28].try_into().unwrap()) as usize;
        let lfh_elen = u16::from_le_bytes(zip_bytes[lfh_ofs + 28..lfh_ofs + 30].try_into().unwrap()) as usize;
        let data_ofs = lfh_ofs + 30 + lfh_nlen + lfh_elen;
        if data_ofs + comp_size > zip_bytes.len() {
            continue;
        }
        let payload = &zip_bytes[data_ofs..data_ofs + comp_size];
        let decompressed: Vec<u8> = match method {
            0 => payload.to_vec(),
            8 => {
                let mut dec = flate2::read::DeflateDecoder::new(payload);
                let mut buf = Vec::new();
                if dec.read_to_end(&mut buf).is_err() {
                    continue;
                }
                buf
            }
            _ => continue,
        };

        if is_wad {
            let wad_stem = Path::new(&fname)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(zip_stem);
            out.extend(decode_wad_textures(&decompressed, wad_stem));
        } else if let Ok(img) = image::load_from_memory(&decompressed) {
            let resized = img
                .resize_exact(TEX_SIZE, TEX_SIZE, image::imageops::FilterType::Nearest)
                .to_rgba8();
            let tex_stem = Path::new(&fname)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("zip_tex")
                .to_string();
            out.push(TextureEntry {
                name: tex_stem,
                category: TextureCategory::WadPacks,
                group: format!("ZIP: {zip_stem}"),
                pixels: resized.into_raw(),
            });
        }
    }
    out
}

fn hash2d(x: u32, y: u32, seed: u32) -> u32 {
    let mut h = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_442_695_041));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

fn noise_i32(x: u32, y: u32, seed: u32, range: i32) -> i32 {
    let h = hash2d(x, y, seed);
    ((h % (range as u32 * 2 + 1)) as i32) - range
}

fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

fn generate_texture(kind: TextureKind) -> Vec<u8> {
    let mut data = vec![0u8; (TEX_SIZE * TEX_SIZE * 4) as usize];

    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let [r, g, b] = match kind {
                TextureKind::StoneBrick => gen_stone_brick(x, y),
                TextureKind::DarkStone => gen_dark_stone(x, y),
                TextureKind::RustMetal => gen_rust_metal(x, y),
                TextureKind::TechTrim => gen_tech_trim(x, y),
                TextureKind::HazardFloor => gen_hazard_floor(x, y),
                TextureKind::Lava => gen_lava(x, y),
                TextureKind::MossStone => gen_moss_stone(x, y),
                TextureKind::BloodBrick => gen_blood_brick(x, y),
                TextureKind::WoodPlanks => gen_wood_planks(x, y),
                TextureKind::GothicRune => gen_gothic_rune(x, y),
                TextureKind::MetalGrate => gen_metal_grate(x, y),
                TextureKind::ToxicSlime => gen_toxic_slime(x, y),
                TextureKind::Slipgate => gen_slipgate(x, y),
                TextureKind::GruntArmor => gen_grunt_armor(x, y),
                TextureKind::FiendHide => gen_fiend_hide(x, y),
                TextureKind::Cobblestone => gen_cobblestone(x, y),
                TextureKind::CarvedBasalt => gen_carved_basalt(x, y),
                TextureKind::Sandstone => gen_sandstone(x, y),
                TextureKind::MarbleVein => gen_marble_vein(x, y),
                TextureKind::Obsidian => gen_obsidian(x, y),
                TextureKind::CryptSlate => gen_crypt_slate(x, y),
                TextureKind::SteelPlates => gen_steel_plates(x, y),
                TextureKind::CopperPipe => gen_copper_pipe(x, y),
                TextureKind::BrassTrim => gen_brass_trim(x, y),
                TextureKind::RivetedIron => gen_riveted_iron(x, y),
                TextureKind::VentLouver => gen_vent_louver(x, y),
                TextureKind::HexMesh => gen_hex_mesh(x, y),
                TextureKind::ControlPanel => gen_control_panel(x, y),
                TextureKind::DarkOak => gen_dark_oak(x, y),
                TextureKind::Bookshelf => gen_bookshelf(x, y),
                TextureKind::StainedGlass => gen_stained_glass(x, y),
                TextureKind::CathedralArch => gen_cathedral_arch(x, y),
                TextureKind::BoneWall => gen_bone_wall(x, y),
                TextureKind::FleshWall => gen_flesh_wall(x, y),
                TextureKind::CheckerTile => gen_checker_tile(x, y),
                TextureKind::CatwalkGrid => gen_catwalk_grid(x, y),
                TextureKind::SandGrit => gen_sand_grit(x, y),
                TextureKind::GrassTurf => gen_grass_turf(x, y),
                TextureKind::DirtPath => gen_dirt_path(x, y),
                TextureKind::IceCrystal => gen_ice_crystal(x, y),
                TextureKind::CautionStripe => gen_caution_stripe(x, y),
                TextureKind::PlasmaCore => gen_plasma_core(x, y),
                TextureKind::MagmaCracks => gen_magma_cracks(x, y),
                TextureKind::NeonTech => gen_neon_tech(x, y),
                TextureKind::GoldRune => gen_gold_rune(x, y),
                TextureKind::CrimsonPortal => gen_crimson_portal(x, y),
                TextureKind::MedkitCross => gen_medkit_cross(x, y),
                TextureKind::ArmorShard => gen_armor_shard(x, y),
                TextureKind::OgreHide => gen_ogre_hide(x, y),
                TextureKind::ShamblerFur => gen_shambler_fur(x, y),
                TextureKind::GraniteAshlar => gen_granite_ashlar(x, y),
                TextureKind::HellSlate => gen_hell_slate(x, y),
                TextureKind::TempleLimestone => gen_temple_limestone(x, y),
                TextureKind::RunedObsidian => gen_runed_obsidian(x, y),
                TextureKind::ButtonConsole => gen_button_console(x, y),
                TextureKind::GunmetalBrushed => gen_gunmetal_brushed(x, y),
                TextureKind::GunBarrelHeat => gen_gun_barrel_heat(x, y),
                TextureKind::TitaniumRibs => gen_titanium_ribs(x, y),
                TextureKind::PipeConduit => gen_pipe_conduit(x, y),
                TextureKind::GunWoodGrip => gen_gun_wood_grip(x, y),
                TextureKind::CarvedMahogany => gen_carved_mahogany(x, y),
                TextureKind::IronPortcullis => gen_iron_portcullis(x, y),
                TextureKind::DiamondPlate => gen_diamond_plate(x, y),
                TextureKind::MosaicFloor => gen_mosaic_floor(x, y),
                TextureKind::SnowyRock => gen_snowy_rock(x, y),
                TextureKind::ButtonPadGreen => gen_button_pad_green(x, y),
                TextureKind::ButtonPadAmber => gen_button_pad_amber(x, y),
                TextureKind::PlasmaViolet => gen_plasma_violet(x, y),
                TextureKind::CyborgPlating => gen_cyborg_plating(x, y),
                TextureKind::DemonChitin => gen_demon_chitin(x, y),
                TextureKind::WaterSurface => gen_water_surface(x, y),
                TextureKind::SwampMurk => gen_swamp_murk(x, y),
            };
            let idx = ((y * TEX_SIZE + x) * 4) as usize;
            data[idx] = r;
            data[idx + 1] = g;
            data[idx + 2] = b;
            data[idx + 3] = 255;
        }
    }

    data
}

fn gen_stone_brick(x: u32, y: u32) -> [u8; 3] {
    let row = y / 16;
    let offset = if row % 2 == 1 { 16 } else { 0 };
    let bx = (x + offset) % 32;
    let by = y % 16;

    let mortar = bx == 0 || by == 0 || bx == 31 || by == 15;
    let n = noise_i32(x, y, 11, 14);
    let block_tint = noise_i32((x + offset) / 32, row, 99, 8);

    if mortar {
        let base = 36 + n / 2;
        [clamp_u8(base), clamp_u8(base - 2), clamp_u8(base - 4)]
    } else {
        let bevel = if by == 1 || bx == 1 {
            16
        } else if by == 14 || bx == 30 {
            -16
        } else {
            0
        };
        let base = 96 + n + block_tint + bevel;
        [
            clamp_u8(base + 4),
            clamp_u8(base - 2),
            clamp_u8(base - 10),
        ]
    }
}

fn gen_dark_stone(x: u32, y: u32) -> [u8; 3] {
    let n1 = noise_i32(x, y, 23, 12);
    let n2 = noise_i32(x / 2, y / 2, 47, 10);
    let border = x == 0 || y == 0 || x == 63 || y == 63;
    let base = if border { 42 } else { 64 } + n1 + n2;
    [clamp_u8(base - 2), clamp_u8(base), clamp_u8(base + 4)]
}

fn gen_rust_metal(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 31, 10);
    let rust_patch = ((hash2d(x / 4, y / 4, 71) % 10) < 3) as i32;
    let border = x < 2 || y < 2 || x >= 62 || y >= 62;
    let rivet = (x == 5 || x == 58) && (y == 5 || y == 58);

    if rivet {
        return [140, 130, 118];
    }

    let mut r = 82 + n;
    let mut g = 74 + n;
    let mut b = 68 + n;

    if rust_patch != 0 {
        r += 24;
        g += 4;
        b -= 10;
    }
    if border {
        r -= 20;
        g -= 20;
        b -= 20;
    }
    [clamp_u8(r), clamp_u8(g), clamp_u8(b)]
}

fn gen_tech_trim(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 53, 8);
    let stripe = (y >= 26 && y <= 37) || (y == 10 || y == 53);
    let frame = x == 0 || x == 63 || y == 0 || y == 63;
    if frame {
        return [35, 38, 42];
    }
    if stripe {
        let rib = (x % 8 < 2) as i32 * -18;
        [
            clamp_u8(115 + n + rib),
            clamp_u8(102 + n + rib),
            clamp_u8(74 + n + rib),
        ]
    } else {
        [
            clamp_u8(64 + n),
            clamp_u8(68 + n),
            clamp_u8(72 + n),
        ]
    }
}

fn gen_hazard_floor(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 61, 8);
    let border = x < 3 || y < 3 || x >= 61 || y >= 61;
    if border {
        let diag = ((x + y) / 6) % 2 == 0;
        if diag {
            [clamp_u8(175 + n), clamp_u8(135 + n), clamp_u8(32 + n)]
        } else {
            [clamp_u8(32 + n), clamp_u8(32 + n), clamp_u8(34 + n)]
        }
    } else {
        let grid = x % 16 == 0 || y % 16 == 0;
        let base = if grid { 46 } else { 72 } + n;
        [clamp_u8(base), clamp_u8(base + 2), clamp_u8(base + 4)]
    }
}

fn gen_lava(x: u32, y: u32) -> [u8; 3] {
    let n1 = noise_i32(x / 2, y / 2, 89, 30);
    let n2 = noise_i32(x, y, 97, 18);
    let wave = (((x as f32 * 0.2).sin() + (y as f32 * 0.25).cos()) * 25.0) as i32;
    let heat = (160 + n1 + n2 + wave).clamp(50, 255);
    let r = clamp_u8(heat + 60);
    let g = clamp_u8((heat - 70).max(15));
    let b = clamp_u8((heat - 180).max(5));
    [r, g, b]
}

fn gen_moss_stone(x: u32, y: u32) -> [u8; 3] {
    let mut base = gen_stone_brick(x, y);
    let moss_noise = noise_i32(x / 2, y / 2, 131, 20) + (y as i32 / 3);
    if moss_noise > 18 || (hash2d(x / 3, y / 3, 149) % 10 < 3 && y > 24) {
        let m = noise_i32(x, y, 157, 14);
        base = [
            clamp_u8(46 + m),
            clamp_u8(84 + m + 8),
            clamp_u8(42 + m),
        ];
    }
    base
}

fn gen_blood_brick(x: u32, y: u32) -> [u8; 3] {
    let base = gen_stone_brick(x, y);
    let drip_col = hash2d(x / 2, 0, 211) % 48;
    let blood = y < drip_col + 14 && (hash2d(x / 4, y / 4, 223) % 7 < 4);
    if blood {
        let n = noise_i32(x, y, 227, 12);
        [clamp_u8(115 + n), clamp_u8(18 + n / 2), clamp_u8(18 + n / 2)]
    } else {
        [
            clamp_u8(base[0] as i32 - 8),
            clamp_u8(base[1] as i32 - 14),
            clamp_u8(base[2] as i32 - 14),
        ]
    }
}

fn gen_wood_planks(x: u32, y: u32) -> [u8; 3] {
    let plank = y / 16;
    let py = y % 16;
    let seam = py == 0 || py == 15;
    let frame = x < 3 || x >= 61 || y < 3 || y >= 61;
    let grain = (((x as f32 * 0.18 + (plank as f32 * 2.1)).sin()) * 10.0) as i32;
    let n = noise_i32(x, y, 307, 9);
    let nail = (x == 6 || x == 57) && (py == 4 || py == 11);

    if nail {
        return [42, 42, 44];
    }
    if seam {
        return [38, 25, 16];
    }
    let shade = if frame { -18 } else { 0 };
    [
        clamp_u8(118 + grain + n + shade),
        clamp_u8(82 + grain / 2 + n + shade),
        clamp_u8(48 + n + shade),
    ]
}

fn gen_gothic_rune(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 401, 10);
    let border = x < 4 || y < 4 || x >= 60 || y >= 60;
    let dx = (x as i32 - 32).abs();
    let dy = (y as i32 - 32).abs();
    let ring = ((dx * dx + dy * dy) as f32).sqrt();
    let rune = (ring > 16.0 && ring < 20.0)
        || (dx < 3 && dy < 22)
        || (dy < 3 && dx < 16)
        || ((dx - dy).abs() < 2 && dx < 14);

    if border {
        [clamp_u8(42 + n), clamp_u8(38 + n), clamp_u8(44 + n)]
    } else if rune {
        [clamp_u8(165 + n), clamp_u8(120 + n), clamp_u8(52 + n)]
    } else {
        [clamp_u8(58 + n), clamp_u8(54 + n), clamp_u8(62 + n)]
    }
}

fn gen_metal_grate(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 503, 8);
    let gx = x % 8;
    let gy = y % 8;
    let bar = gx < 2 || gy < 2 || x < 3 || y < 3 || x >= 61 || y >= 61;
    if bar {
        [clamp_u8(94 + n), clamp_u8(98 + n), clamp_u8(102 + n)]
    } else {
        [clamp_u8(20 + n / 2), clamp_u8(22 + n / 2), clamp_u8(25 + n / 2)]
    }
}

fn gen_toxic_slime(x: u32, y: u32) -> [u8; 3] {
    let n1 = noise_i32(x / 2, y / 2, 607, 24);
    let n2 = noise_i32(x, y, 613, 14);
    let wave = (((x as f32 * 0.22).cos() + (y as f32 * 0.22).sin()) * 24.0) as i32;
    let v = (135 + n1 + n2 + wave).clamp(40, 240);
    [clamp_u8(v / 3), clamp_u8(v + 35), clamp_u8(v / 5)]
}

fn gen_slipgate(x: u32, y: u32) -> [u8; 3] {
    let dx = x as f32 - 31.5;
    let dy = y as f32 - 31.5;
    let r = (dx * dx + dy * dy).sqrt();
    let angle = dy.atan2(dx);
    let vortex = (r * 0.42 - angle * 4.0).sin();
    let wave2 = (r * 0.24 + angle * 2.0).cos();
    let energy = (vortex * 0.65 + wave2 * 0.35 + 1.0) * 0.5;
    let n = noise_i32(x, y, 709, 12);

    // Outer rune ring + bright core + arcane purple/emerald-cyan spiral
    let outer_ring = ((r - 25.0).abs() < 2.2) as i32;
    let inner_ring = ((r - 12.5).abs() < 1.6) as i32;
    let core = (r < 5.5) as i32;
    let sparkle = ((hash2d(x / 2, y / 2, 719) % 19 == 0) && r < 24.0) as i32;

    if core != 0 || sparkle != 0 {
        [clamp_u8(215 + n), clamp_u8(245 + n), 255]
    } else if outer_ring != 0 || inner_ring != 0 {
        [clamp_u8(165 + n), clamp_u8(75 + n), clamp_u8(245 + n)]
    } else if r > 28.5 {
        [clamp_u8(22 + n / 2), clamp_u8(12 + n / 2), clamp_u8(38 + n / 2)]
    } else {
        let rr = (65.0 + (1.0 - energy) * 145.0) as i32 + n;
        let gg = (45.0 + energy * 185.0) as i32 + n;
        let bb = (165.0 + energy * 85.0) as i32 + n;
        [clamp_u8(rr), clamp_u8(gg), clamp_u8(bb)]
    }
}

fn gen_grunt_armor(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 809, 10);
    let camo = ((hash2d(x / 6, y / 5, 811) % 10) < 4) as i32;
    let strap = (x >= 26 && x <= 37) || (y >= 46 && y <= 52);
    if strap {
        [clamp_u8(52 + n), clamp_u8(46 + n), clamp_u8(36 + n)]
    } else if camo != 0 {
        [clamp_u8(98 + n), clamp_u8(84 + n), clamp_u8(54 + n)]
    } else {
        [clamp_u8(74 + n), clamp_u8(82 + n), clamp_u8(62 + n)]
    }
}

fn gen_fiend_hide(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 907, 14);
    let scale = (((x / 4 + y / 4) % 2) as i32) * 16;
    let vein = (hash2d(x / 3, y / 2, 911) % 16 == 0) as i32;
    if vein != 0 {
        [clamp_u8(155 + n), clamp_u8(36 + n), clamp_u8(36 + n)]
    } else {
        [
            clamp_u8(102 + n + scale),
            clamp_u8(58 + n + scale / 2),
            clamp_u8(44 + n + scale / 2),
        ]
    }
}

fn gen_cobblestone(x: u32, y: u32) -> [u8; 3] {
    let row = y / 12;
    let cx = (x + if row % 2 == 1 { 7 } else { 0 }) % 14;
    let cy = y % 12;
    let n = noise_i32(x, y, 1009, 14);
    let edge = cx == 0 || cy == 0 || (cx == 1 && cy == 1);
    if edge {
        [clamp_u8(38 + n), clamp_u8(37 + n), clamp_u8(35 + n)]
    } else {
        let tint = noise_i32(x / 14, row, 1013, 18);
        let b = 96 + n + tint;
        [clamp_u8(b + 5), clamp_u8(b + 2), clamp_u8(b - 4)]
    }
}

fn gen_carved_basalt(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1021, 10);
    let border = x < 4 || x >= 60 || y < 4 || y >= 60;
    let groove = ((x as i32 - 31).abs() == (y as i32 - 31).abs()) && (x > 10 && x < 54);
    let base = if groove { 30 } else if border { 88 } else { 62 };
    [clamp_u8(base + n), clamp_u8(base + 3 + n), clamp_u8(base + 10 + n)]
}

fn gen_sandstone(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1031, 12);
    let band = (((y as f32) * 0.35).sin() * 12.0) as i32;
    let mortar = y % 16 == 0 || ((x + (y / 16) * 16) % 32 == 0);
    let b = if mortar { 105 } else { 158 + band } + n;
    [clamp_u8(b + 18), clamp_u8(b - 4), clamp_u8(b - 44)]
}

fn gen_marble_vein(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1049, 8);
    let diag = ((x as f32 * 0.25 + y as f32 * 0.18 + (x as f32 * 0.12).sin() * 3.0).sin()).abs();
    let vein = if diag < 0.14 { -42 } else { 0 };
    let b = 212 + n + vein;
    [clamp_u8(b), clamp_u8(b), clamp_u8(b + 6)]
}

fn gen_obsidian(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1061, 10);
    let gleam = if (x + y * 2) % 19 == 0 { 26 } else { 0 };
    [clamp_u8(30 + n + gleam), clamp_u8(22 + n + gleam / 2), clamp_u8(46 + n + gleam)]
}

fn gen_crypt_slate(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1087, 10);
    let seam = x % 16 == 0 || y % 32 == 0;
    let b = if seam { 34 } else { 72 + noise_i32(x / 16, y / 32, 1091, 10) } + n;
    [clamp_u8(b - 4), clamp_u8(b + 2), clamp_u8(b + 8)]
}

fn gen_steel_plates(x: u32, y: u32) -> [u8; 3] {
    let px = x % 32;
    let py = y % 32;
    let n = noise_i32(x, y, 1103, 7);
    let seam = px == 0 || py == 0;
    let rivet = (px == 3 || px == 28) && (py == 3 || py == 28);
    let b = if seam { 45 } else if rivet { 175 } else { 118 } + n;
    [clamp_u8(b - 2), clamp_u8(b), clamp_u8(b + 6)]
}

fn gen_copper_pipe(x: u32, y: u32) -> [u8; 3] {
    let cy = (y % 16) as f32 - 7.5;
    let curve = (1.0 - (cy / 8.0).powi(2)).max(0.0);
    let n = noise_i32(x, y, 1117, 8);
    let b = (75.0 + curve * 105.0) as i32 + n;
    [clamp_u8(b + 24), clamp_u8(b - 22), clamp_u8(b - 52)]
}

fn gen_brass_trim(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1129, 8);
    let ridge = if y < 6 || y >= 58 || x % 16 == 0 { -28 } else { 16 };
    let b = 152 + n + ridge;
    [clamp_u8(b + 28), clamp_u8(b), clamp_u8(b - 68)]
}

fn gen_riveted_iron(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1151, 9);
    let dot = (x % 8 == 2) && (y % 8 == 2);
    let b = if dot { 145 } else { 78 } + n;
    [clamp_u8(b + 4), clamp_u8(b), clamp_u8(b - 4)]
}

fn gen_vent_louver(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1163, 6);
    let frame = x < 4 || x >= 60 || y < 4 || y >= 60;
    let slat = (y % 8) < 3;
    let b = if frame { 105 } else if slat { 86 } else { 24 } + n;
    [clamp_u8(b), clamp_u8(b + 2), clamp_u8(b + 5)]
}

fn gen_hex_mesh(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1171, 6);
    let hx = ((x as i32 + ((y / 8) % 2) as i32 * 5) % 10 - 5).abs();
    let hy = ((y % 8) as i32 - 4).abs();
    let wire = hx + hy <= 2;
    if wire {
        [clamp_u8(26 + n), clamp_u8(32 + n), clamp_u8(38 + n)]
    } else {
        [clamp_u8(94 + n), clamp_u8(102 + n), clamp_u8(110 + n)]
    }
}

fn gen_control_panel(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1187, 6);
    let in_screen = x >= 8 && x < 38 && y >= 8 && y < 32;
    let btn_red = x >= 44 && x < 54 && y >= 10 && y < 18;
    let btn_grn = x >= 44 && x < 54 && y >= 24 && y < 32;
    let slider = y >= 42 && y < 56 && x >= 10 && x < 54 && (x % 8 < 4);
    if in_screen {
        let scan = if y % 3 == 0 { 22 } else { 0 };
        [clamp_u8(20 + scan), clamp_u8(120 + scan), clamp_u8(95 + scan)]
    } else if btn_red {
        [220, 48, 42]
    } else if btn_grn {
        [52, 215, 78]
    } else if slider {
        [150, 155, 165]
    } else {
        [clamp_u8(54 + n), clamp_u8(58 + n), clamp_u8(64 + n)]
    }
}

fn gen_dark_oak(x: u32, y: u32) -> [u8; 3] {
    let plank = x / 16;
    let gap = x % 16 == 0 || y % 64 == 0;
    let n = noise_i32(x / 2, y, 1193, 9);
    if gap {
        [22, 14, 10]
    } else {
        let tint = noise_i32(plank, 0, 1201, 8);
        let b = 68 + n + tint;
        [clamp_u8(b + 12), clamp_u8(b - 16), clamp_u8(b - 34)]
    }
}

fn gen_bookshelf(x: u32, y: u32) -> [u8; 3] {
    let shelf = y % 21 < 3;
    let n = noise_i32(x, y, 1213, 8);
    if shelf || x < 3 || x >= 61 {
        [clamp_u8(88 + n), clamp_u8(56 + n), clamp_u8(32 + n)]
    } else {
        let book = hash2d(x / 5, y / 21, 1217) % 5;
        let band = y % 21 == 6 || y % 21 == 15;
        if band {
            [185, 155, 65]
        } else {
            match book {
                0 => [clamp_u8(128 + n), clamp_u8(32 + n), clamp_u8(28 + n)],
                1 => [clamp_u8(36 + n), clamp_u8(95 + n), clamp_u8(46 + n)],
                2 => [clamp_u8(42 + n), clamp_u8(64 + n), clamp_u8(122 + n)],
                3 => [clamp_u8(116 + n), clamp_u8(84 + n), clamp_u8(44 + n)],
                _ => [clamp_u8(96 + n), clamp_u8(42 + n), clamp_u8(96 + n)],
            }
        }
    }
}

fn gen_stained_glass(x: u32, y: u32) -> [u8; 3] {
    let lead = x < 3 || x >= 61 || y < 3 || y >= 61 || x.abs_diff(32) < 2 || y.abs_diff(32) < 2;
    let n = noise_i32(x, y, 1223, 8);
    if lead {
        [24, 24, 28]
    } else if x < 32 && y < 32 {
        [clamp_u8(170 + n), clamp_u8(42 + n), clamp_u8(45 + n)]
    } else if x >= 32 && y < 32 {
        [clamp_u8(55 + n), clamp_u8(120 + n), clamp_u8(205 + n)]
    } else if x < 32 {
        [clamp_u8(195 + n), clamp_u8(155 + n), clamp_u8(40 + n)]
    } else {
        [clamp_u8(135 + n), clamp_u8(55 + n), clamp_u8(175 + n)]
    }
}

fn gen_cathedral_arch(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1231, 10);
    let dx = (x as i32 - 31).abs();
    let arch = dx * dx / 22 + (63 - y as i32) < 42;
    if arch {
        [clamp_u8(36 + n / 2), clamp_u8(32 + n / 2), clamp_u8(40 + n / 2)]
    } else {
        let rim = ((dx * dx / 22 + (63 - y as i32)) - 42).abs() <= 3;
        let b = if rim { 126 } else { 88 } + n;
        [clamp_u8(b), clamp_u8(b - 3), clamp_u8(b - 8)]
    }
}

fn gen_bone_wall(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1249, 10);
    let skull = ((x % 16) as i32 - 8).pow(2) + ((y % 16) as i32 - 7).pow(2);
    let eye = (x % 16 == 5 || x % 16 == 11) && y % 16 == 7;
    if eye || skull > 40 {
        [clamp_u8(34 + n / 2), clamp_u8(26 + n / 2), clamp_u8(22 + n / 2)]
    } else {
        [clamp_u8(186 + n), clamp_u8(172 + n), clamp_u8(142 + n)]
    }
}

fn gen_flesh_wall(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1259, 14);
    let ridge = (((x as f32 * 0.25).sin() + (y as f32 * 0.2).cos()) * 24.0) as i32;
    let vein = (hash2d(x / 3, y / 2, 1277) % 14 == 0) as i32 * 40;
    [
        clamp_u8(122 + ridge + n),
        clamp_u8(42 + ridge / 2 + n - vein / 3),
        clamp_u8(44 + n + vein / 2),
    ]
}

fn gen_checker_tile(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1283, 6);
    let white = ((x / 16) + (y / 16)) % 2 == 0;
    let grout = x % 16 == 0 || y % 16 == 0;
    let b = if grout { 52 } else if white { 196 } else { 48 } + n;
    [clamp_u8(b), clamp_u8(b), clamp_u8(b + 4)]
}

fn gen_catwalk_grid(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1291, 6);
    let diag = ((x + y) % 8 < 2) || ((x + (64 - y)) % 8 < 2);
    let border = x < 3 || x >= 61 || y < 3 || y >= 61;
    let b = if border { 112 } else if diag { 88 } else { 22 } + n;
    [clamp_u8(b), clamp_u8(b + 4), clamp_u8(b + 8)]
}

fn gen_sand_grit(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1301, 16);
    let ripple = (((x as f32 * 0.2 + y as f32 * 0.35).sin()) * 10.0) as i32;
    let b = 176 + n + ripple;
    [clamp_u8(b + 20), clamp_u8(b + 4), clamp_u8(b - 48)]
}

fn gen_grass_turf(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1307, 18);
    let blade = (hash2d(x, y / 2, 1319) % 5 == 0) as i32 * 22;
    [clamp_u8(48 + n), clamp_u8(116 + n + blade), clamp_u8(42 + n)]
}

fn gen_dirt_path(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1327, 15);
    let pebble = (hash2d(x / 2, y / 2, 1361) % 18 == 0) as i32 * 28;
    [clamp_u8(102 + n + pebble), clamp_u8(74 + n + pebble), clamp_u8(48 + n + pebble)]
}

fn gen_ice_crystal(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1367, 10);
    let crack = ((x as i32 - y as i32 * 2).abs() % 23 < 2) as i32 * 38;
    [clamp_u8(145 + n + crack), clamp_u8(205 + n + crack), clamp_u8(238 + n)]
}

fn gen_caution_stripe(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1373, 7);
    let stripe = ((x + y) / 10) % 2 == 0;
    if stripe {
        [clamp_u8(225 + n), clamp_u8(182 + n), clamp_u8(28 + n)]
    } else {
        [clamp_u8(32 + n), clamp_u8(32 + n), clamp_u8(34 + n)]
    }
}

fn gen_plasma_core(x: u32, y: u32) -> [u8; 3] {
    let dx = x as f32 - 31.5;
    let dy = y as f32 - 31.5;
    let r = (dx * dx + dy * dy).sqrt();
    let glow = (1.0 - (r / 34.0)).clamp(0.0, 1.0);
    let n = noise_i32(x, y, 1381, 10);
    [
        clamp_u8((40.0 + glow * 155.0) as i32 + n),
        clamp_u8((130.0 + glow * 115.0) as i32 + n),
        clamp_u8(235 + n),
    ]
}

fn gen_magma_cracks(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1399, 12);
    let w = (((x as f32 * 0.23).sin() + (y as f32 * 0.19).cos())).abs();
    if w < 0.28 {
        [248, clamp_u8(135 + n), 24]
    } else {
        [clamp_u8(42 + n), clamp_u8(30 + n), clamp_u8(28 + n)]
    }
}

fn gen_neon_tech(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1409, 6);
    let line = x == 12 || x == 51 || y == 12 || y == 51 || (x == y && x > 12 && x < 51);
    if line {
        [55, 240, 255]
    } else {
        [clamp_u8(24 + n), clamp_u8(28 + n), clamp_u8(38 + n)]
    }
}

fn gen_gold_rune(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1423, 8);
    let glyph = ((x as i32 - 32).abs() == 16 && y >= 12 && y <= 51)
        || ((y as i32 - 32).abs() == 16 && x >= 12 && x <= 51)
        || ((x as i32 - 32).abs() + (y as i32 - 32).abs() == 14);
    if glyph {
        [255, 205, 55]
    } else {
        [clamp_u8(52 + n), clamp_u8(42 + n), clamp_u8(32 + n)]
    }
}

fn gen_crimson_portal(x: u32, y: u32) -> [u8; 3] {
    let dx = x as f32 - 31.5;
    let dy = y as f32 - 31.5;
    let r = (dx * dx + dy * dy).sqrt();
    let a = dy.atan2(dx);
    let swirl = ((r * 0.35 + a * 3.0).sin() * 48.0) as i32;
    [
        clamp_u8(215 + swirl / 2),
        clamp_u8(45 + swirl.abs() / 2),
        clamp_u8(65 + swirl / 3),
    ]
}

fn gen_medkit_cross(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1433, 5);
    let cross_v = x >= 25 && x < 39 && y >= 12 && y < 52;
    let cross_h = y >= 25 && y < 39 && x >= 12 && x < 52;
    let trim = x < 4 || x >= 60 || y < 4 || y >= 60;
    if cross_v || cross_h {
        [clamp_u8(218 + n), 34, 34]
    } else if trim {
        [clamp_u8(168 + n), clamp_u8(168 + n), clamp_u8(162 + n)]
    } else {
        [clamp_u8(232 + n), clamp_u8(228 + n), clamp_u8(218 + n)]
    }
}

fn gen_armor_shard(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1439, 8);
    let ridge = (x % 16 == 0 || y % 16 == 0) as i32 * -30;
    let gloss = if (x + y) % 24 < 4 { 26 } else { 0 };
    [
        clamp_u8(48 + n + ridge + gloss),
        clamp_u8(138 + n + ridge + gloss),
        clamp_u8(215 + n + ridge + gloss),
    ]
}

fn gen_ogre_hide(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1447, 12);
    let belt = y >= 42 && y <= 50;
    let rivet = belt && x % 10 == 5;
    if rivet {
        [210, 180, 95]
    } else if belt {
        [55, 38, 28]
    } else {
        [clamp_u8(122 + n), clamp_u8(98 + n), clamp_u8(62 + n)]
    }
}

fn gen_shambler_fur(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1451, 16);
    let tuft = (hash2d(x, y / 3, 1453) % 4 == 0) as i32 * 26;
    let scar = (x as i32 - y as i32).abs() < 2 && x > 14 && x < 48;
    if scar {
        [152, 36, 40]
    } else {
        [clamp_u8(168 + n + tuft), clamp_u8(162 + n + tuft), clamp_u8(152 + n + tuft)]
    }
}

fn gen_granite_ashlar(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1501, 14);
    let speck = if hash2d(x, y, 1507) % 11 == 0 { 22 } else { 0 };
    let seam = (y % 32 == 0) || ((x + (y / 32) * 16) % 32 == 0);
    let d = if seam { -28 } else { speck };
    [clamp_u8(116 + n + d), clamp_u8(112 + n + d), clamp_u8(118 + n + d)]
}

fn gen_hell_slate(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1511, 11);
    let crack = ((x * 3 + y * 5 + noise_i32(x / 4, y / 4, 1513, 3).abs() as u32) % 32) == 0;
    if crack {
        [150, 38, 22]
    } else {
        [clamp_u8(54 + n), clamp_u8(34 + n), clamp_u8(38 + n)]
    }
}

fn gen_temple_limestone(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1523, 9);
    let band = if y < 6 || y > 57 || (y > 29 && y < 34) { -18 } else { 0 };
    let glyph = (y > 12 && y < 24 || y > 40 && y < 52) && (x % 16 == 4 || x % 16 == 11);
    let g = if glyph { -24 } else { 0 };
    [clamp_u8(178 + n + band + g), clamp_u8(162 + n + band + g), clamp_u8(126 + n + band + g)]
}

fn gen_runed_obsidian(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1531, 6);
    let dx = x as i32 - 32;
    let dy = y as i32 - 32;
    let r = dx.abs() + dy.abs();
    let glow = r == 16 || r == 17 || (dx.abs() <= 2 && dy.abs() <= 14) || (dy.abs() <= 2 && dx.abs() <= 14);
    if glow {
        [75, 225, 240]
    } else {
        [clamp_u8(20 + n), clamp_u8(22 + n), clamp_u8(32 + n)]
    }
}

fn gen_button_console(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1543, 6);
    let border = x < 5 || x >= 59 || y < 5 || y >= 59;
    if border {
        let stripe = ((x + y) / 6) % 2 == 0;
        if stripe { [210, 155, 32] } else { [34, 36, 40] }
    } else {
        let bevel = x == 6 || x == 57 || y == 6 || y == 57;
        let b = if bevel { 22 } else { 0 };
        [clamp_u8(68 + n + b), clamp_u8(74 + n + b), clamp_u8(84 + n + b)]
    }
}

fn gen_gunmetal_brushed(x: u32, y: u32) -> [u8; 3] {
    let grain = noise_i32(x / 3, y, 1553, 8);
    let n = noise_i32(x, y, 1559, 4);
    let groove = if y % 16 == 0 { -16 } else { 0 };
    [
        clamp_u8(72 + grain + n + groove),
        clamp_u8(76 + grain + n + groove),
        clamp_u8(86 + grain + n + groove),
    ]
}

fn gen_gun_barrel_heat(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1567, 5);
    let hl = if (y as i32 - 32).abs() < 8 { 24 } else { 0 };
    let vent = (x % 8 < 2) && (y > 14 && y < 50);
    if vent {
        [24, 26, 30]
    } else {
        [clamp_u8(58 + n + hl), clamp_u8(62 + n + hl / 2), clamp_u8(78 + n + hl)]
    }
}

fn gen_titanium_ribs(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1571, 6);
    let rib = (x % 12 < 5) as i32 * 24;
    [clamp_u8(122 + n + rib), clamp_u8(130 + n + rib), clamp_u8(142 + n + rib)]
}

fn gen_pipe_conduit(x: u32, y: u32) -> [u8; 3] {
    let py = y % 21;
    let dist = (py as i32 - 10).abs();
    let shade = 26 - dist * 4;
    let collar = (x % 32) < 3;
    if dist > 8 {
        [28, 30, 34]
    } else if collar {
        [clamp_u8(165 + shade / 2), clamp_u8(125 + shade / 2), clamp_u8(60 + shade / 2)]
    } else {
        [clamp_u8(98 + shade), clamp_u8(108 + shade), clamp_u8(116 + shade)]
    }
}

fn gen_gun_wood_grip(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1579, 5);
    let wave = ((y as f32 * 0.28 + (x as f32 * 0.14).sin() * 2.0).sin() * 14.0) as i32;
    let checkering = ((x + y) % 4 == 0 && x % 4 == 0) as i32 * -12;
    [
        clamp_u8(108 + wave + n + checkering),
        clamp_u8(62 + wave / 2 + n + checkering),
        clamp_u8(34 + n + checkering),
    ]
}

fn gen_carved_mahogany(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1583, 6);
    let border = x < 6 || x >= 58 || y < 6 || y >= 58 || ((x as i32 - 32).abs() == 14 && (y as i32 - 32).abs() <= 14);
    let d = if border { -20 } else { 10 };
    [clamp_u8(115 + n + d), clamp_u8(46 + n + d / 2), clamp_u8(34 + n + d / 2)]
}

fn gen_iron_portcullis(x: u32, y: u32) -> [u8; 3] {
    let bar = x % 16 < 4 || y % 32 < 4;
    let n = noise_i32(x, y, 1597, 8);
    if bar {
        [clamp_u8(78 + n), clamp_u8(82 + n), clamp_u8(90 + n)]
    } else {
        [clamp_u8(20 + n / 2), clamp_u8(22 + n / 2), clamp_u8(26 + n / 2)]
    }
}

fn gen_diamond_plate(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1601, 6);
    let gx = (x % 12) as i32 - 6;
    let gy = (y % 12) as i32 - 6;
    let stud = if (x / 12 + y / 12) % 2 == 0 {
        gx.abs() < 2 && gy.abs() < 4
    } else {
        gy.abs() < 2 && gx.abs() < 4
    };
    let s = if stud { 28 } else { 0 };
    [clamp_u8(102 + n + s), clamp_u8(108 + n + s), clamp_u8(116 + n + s)]
}

fn gen_mosaic_floor(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1609, 8);
    let tx = (x / 16) % 2;
    let ty = (y / 16) % 2;
    let grout = x % 16 == 0 || y % 16 == 0;
    if grout {
        [45, 42, 38]
    } else if tx ^ ty == 0 {
        [clamp_u8(186 + n), clamp_u8(154 + n), clamp_u8(96 + n)]
    } else {
        [clamp_u8(54 + n), clamp_u8(96 + n), clamp_u8(104 + n)]
    }
}

fn gen_snowy_rock(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1613, 14);
    let snow = (y as i32 + noise_i32(x / 2, 0, 1619, 8)) < 34;
    if snow {
        [clamp_u8(226 + n / 2), clamp_u8(236 + n / 2), clamp_u8(248 + n / 2)]
    } else {
        [clamp_u8(96 + n), clamp_u8(100 + n), clamp_u8(112 + n)]
    }
}

fn gen_button_pad_green(x: u32, y: u32) -> [u8; 3] {
    let dx = (x as i32 - 32).abs();
    let dy = (y as i32 - 32).abs();
    let d = dx.max(dy);
    let arrow = (dy < 16 && dx <= (18 - dy) / 2 && y > 18 && y < 46) || (d == 22 || d == 23);
    if d > 27 {
        [34, 48, 40]
    } else if arrow {
        [185, 255, 195]
    } else {
        [36, 210, 95]
    }
}

fn gen_button_pad_amber(x: u32, y: u32) -> [u8; 3] {
    let dx = (x as i32 - 32).abs();
    let dy = (y as i32 - 32).abs();
    let d = dx.max(dy);
    let cross = (dx - dy).abs() <= 3 && d < 18;
    if d > 27 {
        [52, 36, 28]
    } else if cross || d == 22 {
        [255, 225, 130]
    } else {
        [225, 95, 25]
    }
}

fn gen_plasma_violet(x: u32, y: u32) -> [u8; 3] {
    let dx = x as f32 - 32.0;
    let dy = y as f32 - 32.0;
    let w = ((dx * 0.25).sin() + (dy * 0.25).cos()) * 25.0;
    let n = noise_i32(x, y, 1627, 14);
    [
        clamp_u8(165 + w as i32 + n),
        clamp_u8(55 + (w * 0.4) as i32 + n),
        clamp_u8(235 + w as i32 / 2 + n),
    ]
}

fn gen_cyborg_plating(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1637, 8);
    let seam = x % 24 == 0 || y % 20 == 0;
    let circuit = (y == 32 && x > 10 && x < 54) || (x == 32 && y > 16 && y < 48);
    if circuit {
        [65, 235, 255]
    } else if seam {
        [32, 38, 48]
    } else {
        [clamp_u8(105 + n), clamp_u8(118 + n), clamp_u8(136 + n)]
    }
}

fn gen_demon_chitin(x: u32, y: u32) -> [u8; 3] {
    let n = noise_i32(x, y, 1657, 10);
    let scale = ((x + (y / 8) * 6) % 12 == 0) || (y % 8 == 0);
    let rune_eye = (x as i32 - 32).abs() < 4 && (y as i32 - 32).abs() < 12;
    if rune_eye {
        [255, 195, 55]
    } else if scale {
        [48, 18, 32]
    } else {
        [clamp_u8(98 + n), clamp_u8(32 + n), clamp_u8(54 + n)]
    }
}

fn gen_water_surface(x: u32, y: u32) -> [u8; 3] {
    let xf = x as f32 * 0.22;
    let yf = y as f32 * 0.22;
    let wave = ((xf + yf * 0.6).sin() + (yf - xf * 0.5).cos()) * 18.0;
    let n = noise_i32(x, y, 1701, 8);
    let crest = if wave > 22.0 { 26 } else { 0 };
    [
        clamp_u8(28 + wave as i32 / 2 + crest + n),
        clamp_u8(105 + wave as i32 + crest + n),
        clamp_u8(178 + wave as i32 + crest + n),
    ]
}

fn gen_swamp_murk(x: u32, y: u32) -> [u8; 3] {
    let xf = x as f32 * 0.20;
    let yf = y as f32 * 0.20;
    let swirl = ((xf * 1.1).sin() * (yf * 0.9).cos()) * 22.0;
    let n = noise_i32(x, y, 1733, 10);
    [
        clamp_u8(34 + swirl as i32 / 2 + n),
        clamp_u8(84 + swirl as i32 + n),
        clamp_u8(46 + swirl as i32 / 2 + n),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seventy_built_in_textures_have_contiguous_indices() {
        assert_eq!(TextureKind::ALL.len(), 72);
        for (i, kind) in TextureKind::ALL.iter().enumerate() {
            assert_eq!(*kind as usize, i);
            assert!(!generate_texture(*kind).is_empty());
        }
    }

    #[cfg(feature = "client")]
    #[test]
    fn loads_wad2_and_zip_texture_packs_from_assets() {
        let entries = load_all_textures();
        assert!(
            entries.len() > 900,
            "expected >900 textures including apocrypha/fury/kdmtex/knave WAD packs, got {}",
            entries.len()
        );
        for pack in ["WAD: apocrypha", "WAD: fury", "WAD: kdmtex", "WAD: knave"] {
            assert!(
                entries.iter().any(|e| e.group == pack),
                "expected textures from pack '{pack}'"
            );
        }
        for e in &entries {
            assert_eq!(e.pixels.len(), (TEX_SIZE * TEX_SIZE * 4) as usize);
        }
    }
}
