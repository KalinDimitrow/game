use crate::utils::system_config::{graphics_config_reader, ConfigReader};

pub const GRAPHICS_CONFIG_PATH: &str = "data/config/display.ron";

pub const CONFIG_READERS: &[(&str, ConfigReader)] =
    &[(GRAPHICS_CONFIG_PATH, graphics_config_reader)];

pub const ASSET_ROOT_PATH: &str = "data/assets";
pub const CONFIG_SOURCE_ID: &str = "config";
pub const CONFIG_SOURCE_PATH: &str = "data/config";
pub const BUTTON_CONFIG_ASSET_PATH: &str = "config://button_config.ron";
pub const TEST_WORLD_PATH: &str = "worlds/test_world.scn.ron";

pub const PHASE2_ASSETS_PATH: &str = "phase2.ron";
