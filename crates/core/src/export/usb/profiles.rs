use std::collections::BTreeMap;
use std::path::Path;

use overtone_library::Library;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::players::Player;

use super::manifest::refusal;

const SETTING: &str = "usb_export.profiles";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UsbLayout {
    #[default]
    Flat,
    VibeFolders,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct UsbProfile {
    pub name: String,
    pub folder: String,
    pub players: Vec<Player>,
    pub recursive: bool,
    pub layout: UsbLayout,
    pub playlist: bool,
    /// Write Pioneer/AlphaTheta `PIONEER/rekordbox/export.pdb` and per-track
    /// `PIONEER/USBANLZ/` `.DAT`/`.EXT` analysis files for CDJ/XDJ browsing.
    #[serde(default)]
    pub device_library: bool,
}

pub fn profiles(library: &Library) -> Result<Vec<UsbProfile>, CoreError> {
    let profiles: BTreeMap<String, UsbProfile> = library.setting(SETTING)?.unwrap_or_default();
    Ok(profiles.into_values().collect())
}

pub fn save_profile(library: &Library, mut profile: UsbProfile) -> Result<UsbProfile, CoreError> {
    profile.name = profile.name.trim().to_owned();
    if profile.name.is_empty() || profile.name.chars().any(char::is_control) {
        return Err(refusal("Enter a profile name."));
    }
    if !Path::new(&profile.folder).is_absolute() {
        return Err(refusal(
            "Choose an absolute destination folder for the profile.",
        ));
    }
    if profile.players.is_empty() {
        return Err(refusal("Choose at least one player."));
    }
    profile.players.sort_unstable_by_key(|player| player.id());
    profile.players.dedup();
    library.update_setting(SETTING, |profiles: &mut BTreeMap<_, _>| {
        profiles.insert(profile.name.to_lowercase(), profile.clone());
    })?;
    Ok(profile)
}

pub fn delete_profile(library: &Library, name: &str) -> Result<(), CoreError> {
    library.update_setting(SETTING, |profiles: &mut BTreeMap<String, UsbProfile>| {
        profiles.remove(&name.trim().to_lowercase());
    })?;
    Ok(())
}
