//! Réglages gardés entre deux lancements (même fichier que la version précédente).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// dossier de musique où ranger les morceaux découpés
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// dernier dossier ouvert en mode Tags
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags_folder: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// format choisi pour la copie de CD
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cd_format: Option<String>,
    /// token personnel Discogs (il n'expire pas tant qu'il n'est pas régénéré sur Discogs)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discogs_token: Option<String>,
    /// dernier lecteur de CD utilisé
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cd_drive: Option<String>,
}

fn path() -> Option<PathBuf> {
    // permet aux essais de ne pas toucher aux réglages de l'utilisateur
    if let Some(dir) = std::env::var_os("SILLON_REGLAGES") {
        return Some(PathBuf::from(dir).join("reglages.json"));
    }
    dirs::config_dir().map(|d| d.join("sillon").join("reglages.json"))
}

impl Settings {
    pub fn load() -> Self {
        path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = path() else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}
